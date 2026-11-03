//! The sync API (docs/sync-design.md §4): the desktop app publishes books,
//! every device pushes its changes and pulls everyone else's.

use std::convert::Infallible;
use std::time::Duration;

use auris_proto::{Change, Changes, PublishBook, Push, ShelfEntry};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use serde::Deserialize;
use serde_json::Value;
use deadpool_postgres::GenericClient;
use tokio_stream::StreamExt as _;

use crate::auth::Device;
use crate::{ApiError, ApiResult, Cloud, S, db};

pub async fn shelf(State(c): S) -> ApiResult<Vec<ShelfEntry>> {
    let rows = c.client().await?.query("SELECT uid, rev, has_cover FROM books WHERE NOT removed", &[]).await?;
    Ok(Json(rows.iter().map(|r| ShelfEntry { uid: r.get(0), rev: r.get(1), has_cover: r.get(2) }).collect()))
}

/// Places found again by their sentence's text; left where they were if it is gone.
const MOVE: &str = "SET seq = COALESCE((SELECT s.seq FROM segments s WHERE s.uid = t.uid AND s.raw = t.anchor
                                        ORDER BY abs(s.seq - t.seq) LIMIT 1), t.seq), rev = $2";

/// Replaces a book's text with a new rev. Positions and notes made against
/// another rev move to the same sentence in this one.
pub async fn publish(State(c): S, Path(uid): Path<String>, Json(b): Json<PublishBook>) -> Result<StatusCode, ApiError> {
    if b.uid != uid || uid.is_empty() || b.rev.is_empty() {
        return Err(ApiError::unprocessable("uid or rev missing"));
    }
    let started = std::time::Instant::now();
    let _w = c.write.lock().await;
    let mut client = c.client().await?;
    let tx = client.transaction().await?;
    let version = db::next_version(&tx).await?;
    let total = b.segments.iter().map(|s| s.seq + 1).max().unwrap_or(0);
    tx.execute(
        "INSERT INTO books (uid, rev, title, meta, total, published_at, version) VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (uid) DO UPDATE SET rev = $2, title = $3, meta = $4, total = $5, published_at = $6, version = $7, removed = false",
        &[&uid, &b.rev, &b.meta.title, &serde_json::to_value(&b.meta)?, &total, &db::now(), &version],
    )
    .await?;
    tx.execute("DELETE FROM chapters WHERE uid = $1", &[&uid]).await?;
    tx.execute("DELETE FROM segments WHERE uid = $1", &[&uid]).await?;
    for ch in &b.chapters {
        tx.execute(
            "INSERT INTO chapters VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[&uid, &ch.idx, &ch.title, &ch.first_seq, &ch.count, &ch.level, &ch.view],
        )
        .await?;
    }
    let seg = &b.segments;
    let (seqs, chapters): (Vec<i64>, Vec<i64>) = seg.iter().map(|s| (s.seq, s.chapter)).unzip();
    let raws: Vec<&str> = seg.iter().map(|s| s.raw.as_str()).collect();
    let ttss: Vec<&str> = seg.iter().map(|s| s.tts.as_str()).collect();
    let langs: Vec<&str> = seg.iter().map(|s| s.lang.as_str()).collect();
    tx.execute(
        "INSERT INTO segments (uid, seq, chapter, raw, tts, lang)
         SELECT $1::text, * FROM UNNEST($2::bigint[], $3::bigint[], $4::text[], $5::text[], $6::text[])",
        &[&uid, &seqs, &chapters, &raws, &ttss, &langs],
    )
    .await?;
    let moved = tx
        .execute(&format!("UPDATE progress t {MOVE}, version = $3 WHERE uid = $1 AND rev <> $2"), &[&uid, &b.rev, &version])
        .await?;
    tx.execute(&format!("UPDATE notes t {MOVE}, version = $3 WHERE uid = $1 AND rev <> $2"), &[&uid, &b.rev, &version]).await?;
    tx.execute(&format!("UPDATE progress_by_device t {MOVE} WHERE uid = $1 AND rev <> $2"), &[&uid, &b.rev]).await?;
    tx.commit().await?;
    c.notify(version);
    tracing::info!(
        "published {} ({} sentences, rev {}, {moved} position moved) in {:?}",
        b.meta.title,
        seg.len(),
        b.rev,
        started.elapsed()
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Takes a book off the shelf; positions and notes are kept for if it comes back.
pub async fn unpublish(State(c): S, Path(uid): Path<String>) -> Result<StatusCode, ApiError> {
    let _w = c.write.lock().await;
    let mut client = c.client().await?;
    let tx = client.transaction().await?;
    let version = db::next_version(&tx).await?;
    let gone = tx.execute("UPDATE books SET removed = true, version = $2 WHERE uid = $1 AND NOT removed", &[&uid, &version]).await?;
    tx.commit().await?;
    if gone == 0 {
        return Err(ApiError::not_found("book not found"));
    }
    c.notify(version);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn put_cover(State(c): S, Path(uid): Path<String>, body: Bytes) -> Result<StatusCode, ApiError> {
    if body.is_empty() || body.len() > 10 << 20 {
        return Err(ApiError::unprocessable("cover must be a JPEG under 10 MB"));
    }
    let db = c.client().await?;
    let known: bool = db.query_one("SELECT EXISTS(SELECT 1 FROM books WHERE uid = $1)", &[&uid]).await?.get(0);
    if !known || !uid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(ApiError::not_found("book not found"));
    }
    let path = c.media.join("covers").join(format!("{uid}.jpg"));
    let tmp = path.with_extension("jpg.tmp");
    tokio::fs::write(&tmp, &body).await?;
    tokio::fs::rename(&tmp, &path).await?;
    db.execute("UPDATE books SET has_cover = true WHERE uid = $1", &[&uid]).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn push(State(c): S, Extension(d): Extension<Device>, Json(p): Json<Push>) -> Result<StatusCode, ApiError> {
    apply(&c, &d, p.changes).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The book's current rev, if it is on the shelf.
async fn rev_of(tx: &impl GenericClient, uid: &str) -> Result<Option<String>, ApiError> {
    Ok(tx.query_opt("SELECT rev FROM books WHERE uid = $1", &[&uid]).await?.map(|r| r.get(0)))
}

/// Where a place made against `rev` is in the book's current rev.
async fn seq_now(tx: &impl GenericClient, uid: &str, rev: &str, current: &str, seq: i64, anchor: &str) -> Result<i64, ApiError> {
    if rev == current || anchor.is_empty() {
        return Ok(seq);
    }
    let found = tx
        .query_opt("SELECT seq FROM segments WHERE uid = $1 AND raw = $2 ORDER BY abs(seq - $3) LIMIT 1", &[&uid, &anchor, &seq])
        .await?;
    Ok(found.map(|r| r.get(0)).unwrap_or(seq))
}

/// Writes changes from a device: each one replaces what is stored only if it
/// was made later (`at`). Changes to books not on the shelf are dropped.
pub async fn apply(c: &Cloud, d: &Device, changes: Vec<Change>) -> Result<(), ApiError> {
    if changes.is_empty() {
        return Ok(());
    }
    let _w = c.write.lock().await;
    let mut client = c.client().await?;
    let tx = client.transaction().await?;
    let mut last = 0;
    for change in changes {
        let version = db::next_version(&tx).await?;
        last = version;
        match change {
            Change::Progress { uid, rev, seq, anchor, at, .. } => {
                let Some(current) = rev_of(&tx, &uid).await? else { continue };
                let seq = seq_now(&tx, &uid, &rev, &current, seq, &anchor).await?;
                let at = db::clamp(&at);
                tx.execute(
                    "INSERT INTO progress_by_device VALUES ($1, $2, $3, $4, $5, $6)
                     ON CONFLICT (uid, device) DO UPDATE SET rev = $3, seq = $4, anchor = $5, at = $6
                     WHERE progress_by_device.at < EXCLUDED.at",
                    &[&uid, &d.id, &current, &seq, &anchor, &at],
                )
                .await?;
                tx.execute(
                    "INSERT INTO progress VALUES ($1, $2, $3, $4, $5, $6, $7)
                     ON CONFLICT (uid) DO UPDATE SET rev = $2, seq = $3, anchor = $4, device = $5, at = $6, version = $7
                     WHERE progress.at < EXCLUDED.at",
                    &[&uid, &current, &seq, &anchor, &d.id, &at, &version],
                )
                .await?;
            }
            Change::Note { id, uid, rev, seq, anchor, quote, note, created_at, at, deleted } => {
                let Some(current) = rev_of(&tx, &uid).await? else { continue };
                let seq = seq_now(&tx, &uid, &rev, &current, seq, &anchor).await?;
                tx.execute(
                    "INSERT INTO notes VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
                     ON CONFLICT (id) DO UPDATE SET rev = $3, seq = $4, anchor = $5, quote = $6, note = $7, at = $9,
                       deleted = $10, version = $11
                     WHERE notes.at < EXCLUDED.at",
                    &[&id, &uid, &current, &seq, &anchor, &quote, &note, &created_at, &db::clamp(&at), &deleted, &version],
                )
                .await?;
            }
            Change::Rate { uid, rate, at } => {
                if rev_of(&tx, &uid).await?.is_none() {
                    continue;
                }
                tx.execute(
                    "INSERT INTO rates VALUES ($1, $2, $3, $4)
                     ON CONFLICT (uid) DO UPDATE SET rate = $2, at = $3, version = $4 WHERE rates.at < EXCLUDED.at",
                    &[&uid, &rate, &db::clamp(&at), &version],
                )
                .await?;
            }
            Change::Setting { key, value, at } => {
                tx.execute(
                    "INSERT INTO settings VALUES ($1, $2, $3, $4)
                     ON CONFLICT (key) DO UPDATE SET value = $2, at = $3, version = $4 WHERE settings.at < EXCLUDED.at",
                    &[&key, &value, &db::clamp(&at), &version],
                )
                .await?;
            }
            // Books come in through `publish`.
            Change::Book { .. } => {}
        }
    }
    tx.commit().await?;
    c.notify(last);
    Ok(())
}

#[derive(Deserialize)]
pub struct Since {
    #[serde(default)]
    since: i64,
    limit: Option<i64>,
}

/// Everything written after `since`, in the order it was written.
pub async fn changes(State(c): S, Query(q): Query<Since>) -> ApiResult<Changes> {
    let limit = q.limit.unwrap_or(500).clamp(1, 2000);
    let db = c.client().await?;
    let page = |sql: &str| format!("{sql} WHERE version > $1 ORDER BY version LIMIT $2");
    let args: [&(dyn tokio_postgres::types::ToSql + Sync); 2] = [&q.since, &limit];
    let mut out: Vec<(i64, Change)> = Vec::new();
    for r in db.query(&page("SELECT version, uid, rev, seq, anchor, device, at FROM progress"), &args).await? {
        let change = Change::Progress {
            uid: r.get("uid"),
            rev: r.get("rev"),
            seq: r.get("seq"),
            anchor: r.get("anchor"),
            device: r.get("device"),
            at: r.get("at"),
        };
        out.push((r.get("version"), change));
    }
    for r in db.query(&page("SELECT version, id, uid, rev, seq, anchor, quote, note, created_at, at, deleted FROM notes"), &args).await? {
        let change = Change::Note {
            id: r.get("id"),
            uid: r.get("uid"),
            rev: r.get("rev"),
            seq: r.get("seq"),
            anchor: r.get("anchor"),
            quote: r.get("quote"),
            note: r.get("note"),
            created_at: r.get("created_at"),
            at: r.get("at"),
            deleted: r.get("deleted"),
        };
        out.push((r.get("version"), change));
    }
    for r in db.query(&page("SELECT version, uid, rate, at FROM rates"), &args).await? {
        out.push((r.get("version"), Change::Rate { uid: r.get("uid"), rate: r.get("rate"), at: r.get("at") }));
    }
    for r in db.query(&page("SELECT version, key, value, at FROM settings"), &args).await? {
        out.push((r.get("version"), Change::Setting { key: r.get("key"), value: r.get::<_, Value>("value"), at: r.get("at") }));
    }
    for r in db.query(&page("SELECT version, uid, rev, title, removed FROM books"), &args).await? {
        let change = Change::Book { uid: r.get("uid"), rev: r.get("rev"), title: r.get("title"), removed: r.get("removed") };
        out.push((r.get("version"), change));
    }
    // Each table gave at most `limit`, so the first `limit` of them all are the next ones.
    out.sort_by_key(|(v, _)| *v);
    let more = out.len() > limit as usize;
    out.truncate(limit as usize);
    let cursor = out.last().map(|(v, _)| *v).unwrap_or(q.since);
    Ok(Json(Changes { changes: out.into_iter().map(|(_, c)| c).collect(), cursor, more }))
}

/// Server-sent events: `changed` whenever something new is committed, so an
/// open client pulls right away instead of on its next round.
pub async fn events(State(c): S) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let stream = tokio_stream::wrappers::BroadcastStream::new(c.changed.subscribe())
        .map(|v| Ok(Event::default().event("changed").data(v.map(|v| v.to_string()).unwrap_or_default())));
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(25)))
}

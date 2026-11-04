//! The sync API (docs/sync-design.md §4): the desktop app publishes books,
//! every device pushes its changes and pulls everyone else's — always within
//! one user's own things.

use std::convert::Infallible;
use std::time::Duration;

use auris_proto::{Change, Changes, ClipKeys, PublishBook, Push, ShelfEntry};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use deadpool_postgres::GenericClient;
use serde::Deserialize;
use serde_json::Value;
use tokio_stream::StreamExt as _;

use crate::auth::Device;
use crate::books::{cover_path, narration_key, narration_path};
use crate::{ApiError, ApiResult, Cloud, S, db};

type Me = Extension<Device>;

/// A long sentence at 48 kbps is well under 1 MB.
const MAX_CLIP: usize = 16 << 20;
const MAX_CLIP_KEYS: usize = 5000;
/// Free space below which narrated clips are refused.
const MIN_FREE: u64 = 5 << 30;

pub async fn shelf(State(c): S, Extension(d): Me) -> ApiResult<Vec<ShelfEntry>> {
    let rows = c.client().await?.query("SELECT uid, rev, has_cover FROM books WHERE owner = $1 AND NOT removed", &[&d.owner]).await?;
    Ok(Json(rows.iter().map(|r| ShelfEntry { uid: r.get(0), rev: r.get(1), has_cover: r.get(2) }).collect()))
}

/// Places found again by their sentence's text; left where they were if it is gone.
const MOVE: &str = "SET seq = COALESCE((SELECT s.seq FROM segments s WHERE s.owner = t.owner AND s.uid = t.uid AND s.raw = t.anchor
                                        ORDER BY abs(s.seq - t.seq) LIMIT 1), t.seq), rev = $3";

/// Replaces a book's text with a new rev. Positions and notes made against
/// another rev move to the same sentence in this one.
pub async fn publish(State(c): S, Extension(d): Me, Path(uid): Path<String>, Json(b): Json<PublishBook>) -> Result<StatusCode, ApiError> {
    if b.uid != uid || uid.is_empty() || b.rev.is_empty() || !safe_uid(&uid) {
        return Err(ApiError::unprocessable("uid or rev missing"));
    }
    let started = std::time::Instant::now();
    let _w = c.write.lock().await;
    let mut client = c.client().await?;
    let tx = client.transaction().await?;
    let version = db::next_version(&tx).await?;
    let total = b.segments.iter().map(|s| s.seq + 1).max().unwrap_or(0);
    tx.execute(
        "INSERT INTO books (owner, uid, rev, title, meta, total, published_at, version) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (owner, uid) DO UPDATE SET rev = $3, title = $4, meta = $5, total = $6, published_at = $7, version = $8,
           removed = false",
        &[&d.owner, &uid, &b.rev, &b.meta.title, &serde_json::to_value(&b.meta)?, &total, &db::now(), &version],
    )
    .await?;
    tx.execute("DELETE FROM chapters WHERE owner = $1 AND uid = $2", &[&d.owner, &uid]).await?;
    tx.execute("DELETE FROM segments WHERE owner = $1 AND uid = $2", &[&d.owner, &uid]).await?;
    for ch in &b.chapters {
        tx.execute(
            "INSERT INTO chapters VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[&d.owner, &uid, &ch.idx, &ch.title, &ch.first_seq, &ch.count, &ch.level, &ch.view],
        )
        .await?;
    }
    let seg = &b.segments;
    let (seqs, chapters): (Vec<i64>, Vec<i64>) = seg.iter().map(|s| (s.seq, s.chapter)).unzip();
    let raws: Vec<&str> = seg.iter().map(|s| s.raw.as_str()).collect();
    let ttss: Vec<&str> = seg.iter().map(|s| s.tts.as_str()).collect();
    let langs: Vec<&str> = seg.iter().map(|s| s.lang.as_str()).collect();
    tx.execute(
        "INSERT INTO segments (owner, uid, seq, chapter, raw, tts, lang)
         SELECT $1::bigint, $2::text, * FROM UNNEST($3::bigint[], $4::bigint[], $5::text[], $6::text[], $7::text[])",
        &[&d.owner, &uid, &seqs, &chapters, &raws, &ttss, &langs],
    )
    .await?;
    let moved = tx
        .execute(&format!("UPDATE progress t {MOVE}, version = $4 WHERE owner = $1 AND uid = $2 AND rev <> $3"), &[&d.owner, &uid, &b.rev, &version])
        .await?;
    tx.execute(&format!("UPDATE notes t {MOVE}, version = $4 WHERE owner = $1 AND uid = $2 AND rev <> $3"), &[&d.owner, &uid, &b.rev, &version])
        .await?;
    tx.execute(&format!("UPDATE progress_by_device t {MOVE} WHERE owner = $1 AND uid = $2 AND rev <> $3"), &[&d.owner, &uid, &b.rev])
        .await?;
    tx.commit().await?;
    c.notify(d.owner, version);
    tracing::info!(
        "user {}: published {} ({} sentences, rev {}, {moved} position moved) in {:?}",
        d.owner,
        b.meta.title,
        seg.len(),
        b.rev,
        started.elapsed()
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Calibre's uuids; anything else could name a path.
fn safe_uid(uid: &str) -> bool {
    uid.len() <= 64 && uid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Takes a book off the shelf; positions and notes are kept for if it comes back.
pub async fn unpublish(State(c): S, Extension(d): Me, Path(uid): Path<String>) -> Result<StatusCode, ApiError> {
    let _w = c.write.lock().await;
    let mut client = c.client().await?;
    let tx = client.transaction().await?;
    let version = db::next_version(&tx).await?;
    let gone = tx
        .execute("UPDATE books SET removed = true, version = $3 WHERE owner = $1 AND uid = $2 AND NOT removed", &[&d.owner, &uid, &version])
        .await?;
    tx.commit().await?;
    if gone == 0 {
        return Err(ApiError::not_found("book not found"));
    }
    c.notify(d.owner, version);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn put_cover(State(c): S, Extension(d): Me, Path(uid): Path<String>, body: Bytes) -> Result<StatusCode, ApiError> {
    if body.is_empty() || body.len() > 10 << 20 {
        return Err(ApiError::unprocessable("cover must be a JPEG under 10 MB"));
    }
    let db = c.client().await?;
    let known: bool = db.query_one("SELECT EXISTS(SELECT 1 FROM books WHERE owner = $1 AND uid = $2)", &[&d.owner, &uid]).await?.get(0);
    if !known || !safe_uid(&uid) {
        return Err(ApiError::not_found("book not found"));
    }
    let path = c.media.join(cover_path(d.owner, &uid));
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let tmp = path.with_extension("jpg.tmp");
    tokio::fs::write(&tmp, &body).await?;
    tokio::fs::rename(&tmp, &path).await?;
    db.execute("UPDATE books SET has_cover = true WHERE owner = $1 AND uid = $2", &[&d.owner, &uid]).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Which of these narrated clips this user has not uploaded yet.
pub async fn missing_clips(State(c): S, Extension(d): Me, Json(b): Json<ClipKeys>) -> ApiResult<ClipKeys> {
    if b.keys.len() > MAX_CLIP_KEYS {
        return Err(ApiError::unprocessable("too many keys"));
    }
    let mut keys = Vec::new();
    for key in b.keys {
        let file = format!("{key}.mp3");
        if narration_key(&file).is_none() {
            return Err(ApiError::unprocessable("not a clip key"));
        }
        if !c.media.join(narration_path(d.owner, &key)).is_file() {
            keys.push(key);
        }
    }
    Ok(Json(ClipKeys { keys }))
}

/// Keeps a narrated clip. Refuses once the disk is nearly full, so the audio
/// cannot crowd out the database and the Edge clips.
pub async fn put_clip(State(c): S, Extension(d): Me, Path(file): Path<String>, body: Bytes) -> Result<StatusCode, ApiError> {
    let key = narration_key(&file).ok_or_else(|| ApiError::unprocessable("not a clip name"))?;
    if body.len() > MAX_CLIP || !is_mp3(&body) {
        return Err(ApiError::unprocessable("clip must be an MP3 under 16 MB"));
    }
    if fs2::available_space(&c.media)? < MIN_FREE {
        tracing::error!("media disk nearly full: refusing narrated clips");
        return Err(ApiError(StatusCode::INSUFFICIENT_STORAGE, "云端磁盘快满了，暂停接收精品朗读".into()));
    }
    let path = c.media.join(narration_path(d.owner, key));
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let tmp = path.with_extension("mp3.tmp");
    tokio::fs::write(&tmp, &body).await?;
    tokio::fs::rename(&tmp, &path).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// An ID3 tag or an MPEG frame sync.
fn is_mp3(b: &[u8]) -> bool {
    b.starts_with(b"ID3") || (b.len() > 1 && b[0] == 0xFF && b[1] & 0xE0 == 0xE0)
}

pub async fn push(State(c): S, Extension(d): Me, Json(p): Json<Push>) -> Result<StatusCode, ApiError> {
    apply(&c, &d, p.changes).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The book's current rev, if it is on the user's shelf.
async fn rev_of(tx: &impl GenericClient, owner: i64, uid: &str) -> Result<Option<String>, ApiError> {
    Ok(tx.query_opt("SELECT rev FROM books WHERE owner = $1 AND uid = $2", &[&owner, &uid]).await?.map(|r| r.get(0)))
}

/// Where a place made against `rev` is in the book's current rev.
async fn seq_now(tx: &impl GenericClient, owner: i64, uid: &str, rev: &str, current: &str, seq: i64, anchor: &str) -> Result<i64, ApiError> {
    if rev == current || anchor.is_empty() {
        return Ok(seq);
    }
    let found = tx
        .query_opt(
            "SELECT seq FROM segments WHERE owner = $1 AND uid = $2 AND raw = $3 ORDER BY abs(seq - $4) LIMIT 1",
            &[&owner, &uid, &anchor, &seq],
        )
        .await?;
    Ok(found.map(|r| r.get(0)).unwrap_or(seq))
}

/// Writes changes from a device: each one replaces what is stored only if it
/// was made later (`at`). Changes to books not on the shelf are dropped.
pub async fn apply(c: &Cloud, d: &Device, changes: Vec<Change>) -> Result<(), ApiError> {
    if changes.is_empty() {
        return Ok(());
    }
    let owner = d.owner;
    let _w = c.write.lock().await;
    let mut client = c.client().await?;
    let tx = client.transaction().await?;
    let mut last = 0;
    for change in changes {
        let version = db::next_version(&tx).await?;
        last = version;
        match change {
            Change::Progress { uid, rev, seq, anchor, at, .. } => {
                let Some(current) = rev_of(&tx, owner, &uid).await? else { continue };
                let seq = seq_now(&tx, owner, &uid, &rev, &current, seq, &anchor).await?;
                let at = db::clamp(&at);
                tx.execute(
                    "INSERT INTO progress_by_device VALUES ($1, $2, $3, $4, $5, $6, $7)
                     ON CONFLICT (owner, uid, device) DO UPDATE SET rev = $4, seq = $5, anchor = $6, at = $7
                     WHERE progress_by_device.at < EXCLUDED.at",
                    &[&owner, &uid, &d.id, &current, &seq, &anchor, &at],
                )
                .await?;
                tx.execute(
                    "INSERT INTO progress VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     ON CONFLICT (owner, uid) DO UPDATE SET rev = $3, seq = $4, anchor = $5, device = $6, at = $7, version = $8
                     WHERE progress.at < EXCLUDED.at",
                    &[&owner, &uid, &current, &seq, &anchor, &d.id, &at, &version],
                )
                .await?;
            }
            Change::Note { id, uid, rev, seq, anchor, quote, note, created_at, at, deleted } => {
                let Some(current) = rev_of(&tx, owner, &uid).await? else { continue };
                let seq = seq_now(&tx, owner, &uid, &rev, &current, seq, &anchor).await?;
                // A note id belongs to whoever wrote it first: another user's id is left alone.
                tx.execute(
                    "INSERT INTO notes VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
                     ON CONFLICT (id) DO UPDATE SET rev = $4, seq = $5, anchor = $6, quote = $7, note = $8, at = $10,
                       deleted = $11, version = $12
                     WHERE notes.owner = EXCLUDED.owner AND notes.at < EXCLUDED.at",
                    &[&id, &owner, &uid, &current, &seq, &anchor, &quote, &note, &created_at, &db::clamp(&at), &deleted, &version],
                )
                .await?;
            }
            Change::Rate { uid, rate, at } => {
                if rev_of(&tx, owner, &uid).await?.is_none() {
                    continue;
                }
                tx.execute(
                    "INSERT INTO rates VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (owner, uid) DO UPDATE SET rate = $3, at = $4, version = $5 WHERE rates.at < EXCLUDED.at",
                    &[&owner, &uid, &rate, &db::clamp(&at), &version],
                )
                .await?;
            }
            Change::Setting { key, value, at } => {
                tx.execute(
                    "INSERT INTO settings VALUES ($1, $2, $3, $4, $5)
                     ON CONFLICT (owner, key) DO UPDATE SET value = $3, at = $4, version = $5 WHERE settings.at < EXCLUDED.at",
                    &[&owner, &key, &value, &db::clamp(&at), &version],
                )
                .await?;
            }
            // Books come in through `publish`.
            Change::Book { .. } => {}
        }
    }
    tx.commit().await?;
    c.notify(owner, last);
    Ok(())
}

#[derive(Deserialize)]
pub struct Since {
    #[serde(default)]
    since: i64,
    limit: Option<i64>,
}

/// Everything of this user's written after `since`, in the order it was written.
pub async fn changes(State(c): S, Extension(d): Me, Query(q): Query<Since>) -> ApiResult<Changes> {
    let limit = q.limit.unwrap_or(500).clamp(1, 2000);
    let db = c.client().await?;
    let page = |sql: &str| format!("{sql} WHERE owner = $1 AND version > $2 ORDER BY version LIMIT $3");
    let args: [&(dyn tokio_postgres::types::ToSql + Sync); 3] = [&d.owner, &q.since, &limit];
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

/// Server-sent events: `changed` whenever something of this user's is
/// committed, so an open client pulls right away instead of on its next round.
pub async fn events(State(c): S, Extension(d): Me) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let owner = d.owner;
    let stream = tokio_stream::wrappers::BroadcastStream::new(c.changed.subscribe())
        .filter_map(move |v| match v {
            Ok((o, version)) if o == owner => Some(version.to_string()),
            Ok(_) => None,
            // Fell behind: tell the client to pull anyway.
            Err(_) => Some(String::new()),
        })
        .map(|data| Ok(Event::default().event("changed").data(data)));
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(25)))
}

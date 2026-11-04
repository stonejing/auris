//! What the web interface reads and writes, with the same routes and shapes as
//! the desktop app's API; every book is in the library `cloud`, numbered by the
//! cloud. Everything is the asking user's own. Writes go through
//! [`sync::apply`], like a push from this device.

use std::collections::HashMap;

use auris_core::clean::Lang;
use auris_core::store::Settings;
use auris_core::tts::{self, Voice};
use auris_proto::{Change, Narrator};
use axum::Json;
use axum::extract::{Extension, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::Row;

use crate::auth::{Device, random_hex};
use crate::{ApiError, ApiResult, Cloud, S, db, sync};

/// The only library the cloud has.
pub const LIB: &str = "cloud";

type KeyPath = Path<(String, i64)>;
type Me = Extension<Device>;

/// The book's uid and current rev, if it is on this user's shelf.
async fn book_of(c: &Cloud, d: &Device, (lib, id): (String, i64)) -> Result<(String, String), ApiError> {
    if lib != LIB {
        return Err(ApiError::not_found("book not found"));
    }
    let row = c
        .client()
        .await?
        .query_opt("SELECT uid, rev FROM books WHERE id = $1 AND owner = $2 AND NOT removed", &[&id, &d.owner])
        .await?
        .ok_or_else(|| ApiError::not_found("book not found"))?;
    Ok((row.get(0), row.get(1)))
}

fn key(id: i64) -> String {
    format!("{LIB}/{id}")
}

const BOOK_SQL: &str = "SELECT b.id, b.uid, b.title, b.meta, b.total, b.has_cover, p.seq, p.at, s.chapter
    FROM books b
    LEFT JOIN progress p ON p.owner = b.owner AND p.uid = b.uid
    LEFT JOIN segments s ON s.owner = b.owner AND s.uid = b.uid AND s.seq = p.seq
    WHERE b.owner = $1 AND NOT b.removed";

/// The fields of a desktop `BookView`, from a row of [`BOOK_SQL`].
fn book_view(r: &Row) -> Value {
    let id: i64 = r.get("id");
    let meta: Value = r.get("meta");
    let progress = r.get::<_, Option<i64>>("seq").map(|seq| {
        json!({
            "book": key(id),
            "seq": seq,
            "chapter": r.get::<_, Option<i64>>("chapter").unwrap_or(0),
            "total": r.get::<_, i64>("total"),
            "updated_at": r.get::<_, Option<String>>("at"),
        })
    });
    json!({
        "key": key(id),
        "lib": LIB,
        "id": id,
        "uid": r.get::<_, String>("uid"),
        "title": r.get::<_, String>("title"),
        "authors": meta["authors"],
        "languages": meta["languages"],
        "formats": ["EPUB"],
        "tags": meta["tags"],
        "series": meta["series"],
        "series_index": meta["series_index"],
        "has_cover": r.get::<_, bool>("has_cover"),
        "added": meta["added"],
        "importable": true,
        "progress": progress,
    })
}

async fn book_row(c: &Cloud, d: &Device, uid: &str) -> Result<Row, ApiError> {
    Ok(c.client().await?.query_one(&format!("{BOOK_SQL} AND b.uid = $2"), &[&d.owner, &uid]).await?)
}

pub async fn list(State(c): S, Extension(d): Me) -> ApiResult<Vec<Value>> {
    let rows = c.client().await?.query(&format!("{BOOK_SQL} ORDER BY COALESCE(p.at, b.published_at) DESC"), &[&d.owner]).await?;
    Ok(Json(rows.iter().map(book_view).collect()))
}

pub async fn detail(State(c): S, Extension(d): Me, Path(p): KeyPath) -> ApiResult<Value> {
    let (uid, _) = book_of(&c, &d, p).await?;
    let r = book_row(&c, &d, &uid).await?;
    let mut view = book_view(&r);
    let meta: Value = r.get("meta");
    let rate: Option<f64> = c
        .client()
        .await?
        .query_opt("SELECT rate FROM rates WHERE owner = $1 AND uid = $2", &[&d.owner, &uid])
        .await?
        .and_then(|r| r.get(0));
    view["description"] = meta["description"].clone();
    view["rate"] = json!(rate);
    Ok(Json(view))
}

/// A file from the media folder: through nginx when it is in front, else read here.
async fn media_file(c: &Cloud, rel: &str, mime: &str, cache: &str) -> Result<Response, ApiError> {
    let path = c.media.join(rel);
    if !path.is_file() {
        return Err(ApiError::not_found("no such file"));
    }
    if let Some(prefix) = &c.accel {
        let location = format!("{prefix}{rel}");
        let headers = [("x-accel-redirect", location.as_str()), (header::CONTENT_TYPE.as_str(), mime), (header::CACHE_CONTROL.as_str(), cache)];
        return Ok(headers.into_response());
    }
    let bytes = tokio::fs::read(path).await?;
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cache)], bytes).into_response())
}

/// Where a user's cover of a book is kept, under the media folder.
pub fn cover_path(owner: i64, uid: &str) -> String {
    format!("covers/{owner}/{uid}.jpg")
}

pub async fn cover(State(c): S, Extension(d): Me, Path(p): KeyPath) -> Result<Response, ApiError> {
    let (uid, _) = book_of(&c, &d, p).await?;
    media_file(&c, &cover_path(d.owner, &uid), "image/jpeg", "private, max-age=3600").await
}

/// Pictures stay in the EPUB on the desktop for now.
pub async fn image() -> ApiError {
    ApiError::not_found("图片还没有同步到云端")
}

pub async fn outline(State(c): S, Extension(d): Me, Path(p): KeyPath) -> ApiResult<Value> {
    let (uid, _) = book_of(&c, &d, p).await?;
    let rows = c
        .client()
        .await?
        .query("SELECT idx, title, first_seq, count, level FROM chapters WHERE owner = $1 AND uid = $2 ORDER BY idx", &[&d.owner, &uid])
        .await?;
    let chapters: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "idx": r.get::<_, i64>("idx"),
                "title": r.get::<_, String>("title"),
                "first_seq": r.get::<_, i64>("first_seq"),
                "count": r.get::<_, i64>("count"),
                "level": r.get::<_, i64>("level"),
            })
        })
        .collect();
    let total = chapters.last().map(|c| c["first_seq"].as_i64().unwrap_or(0) + c["count"].as_i64().unwrap_or(0)).unwrap_or(0);
    Ok(Json(json!({ "chapters": chapters, "total": total })))
}

pub async fn chapter(State(c): S, Extension(d): Me, Path((lib, id, idx)): Path<(String, i64, i64)>) -> ApiResult<Value> {
    let (uid, _) = book_of(&c, &d, (lib, id)).await?;
    let row = c
        .client()
        .await?
        .query_opt("SELECT view FROM chapters WHERE owner = $1 AND uid = $2 AND idx = $3", &[&d.owner, &uid, &idx])
        .await?
        .ok_or_else(|| ApiError::not_found("chapter not found"))?;
    Ok(Json(row.get(0)))
}

async fn settings(c: &Cloud, d: &Device) -> Result<Settings, ApiError> {
    let v: Option<Value> = c
        .client()
        .await?
        .query_opt("SELECT value FROM settings WHERE owner = $1 AND key = 'settings'", &[&d.owner])
        .await?
        .map(|r| r.get(0));
    Ok(v.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default())
}

/// The fast voice for a language: the chosen one if it is an Edge voice
/// (Lark only runs on the desktop), else Edge's default.
fn voice_for(c: &Cloud, lang: Lang, s: &Settings) -> String {
    let chosen = match lang {
        Lang::Zh => &s.voice_zh,
        Lang::En => &s.voice_en,
        Lang::Ja => &s.voice_ja,
    };
    chosen.clone().filter(|v| v.starts_with("edge:")).unwrap_or_else(|| c.tts.default_voice(lang))
}

/// Who narrates this user's books, once their desktop app has said.
async fn narrator(c: &Cloud, d: &Device) -> Result<Option<Narrator>, ApiError> {
    let v: Option<Value> = c
        .client()
        .await?
        .query_opt("SELECT value FROM settings WHERE owner = $1 AND key = 'narrator'", &[&d.owner])
        .await?
        .map(|r| r.get(0));
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

/// Where a user's narrated clip is, under the media folder. Kept apart from the
/// Edge clips and per user, because the cloud cannot check that an upload is
/// what its name says: a wrong one is only ever heard by whoever sent it. Not
/// a cache either: it took hours of GPU time and only the desktop can remake it.
pub fn narration_path(owner: i64, key: &str) -> String {
    format!("clips/premium/{owner}/{key}.mp3")
}

/// The key in the name of a narrated clip, `<key>.mp3`; anything else could name a path.
pub fn narration_key(file: &str) -> Option<&str> {
    let key = file.strip_suffix(".mp3")?;
    (key.len() == 32 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then_some(key)
}

#[derive(Serialize)]
struct ClipView {
    seq: i64,
    url: String,
    voice: String,
    narrated: bool,
    words: Vec<tts::WordSpan>,
}

pub async fn tts_clip(State(c): S, Extension(d): Me, Path((lib, id, seq)): Path<(String, i64, i64)>) -> Result<Response, ApiError> {
    let (uid, _) = book_of(&c, &d, (lib, id)).await?;
    let row = c
        .client()
        .await?
        .query_opt("SELECT raw, tts, lang FROM segments WHERE owner = $1 AND uid = $2 AND seq = $3", &[&d.owner, &uid, &seq])
        .await?
        .ok_or_else(|| ApiError::not_found("sentence not found"))?;
    let (raw, text, lang): (String, String, String) = (row.get(0), row.get(1), row.get(2));
    if text.is_empty() {
        return Err(ApiError::unprocessable("nothing to speak"));
    }
    let lang = Lang::from_code(&lang).unwrap_or(Lang::Zh);
    let settings = settings(&c, &d).await?;
    if settings.narrated
        && let Some(n) = narrator(&c, &d).await?
    {
        let key = tts::clip_key(&text, &n.voice, &n.engine, &n.style);
        if c.media.join(narration_path(d.owner, &key)).is_file() {
            let url = format!("/api/narration/{key}.mp3");
            return Ok(Json(ClipView { seq, url, voice: n.voice, narrated: true, words: Vec::new() }).into_response());
        }
    }
    let voice = voice_for(&c, lang, &settings);
    let clip = c.tts.clip(&text, &voice).await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("合成失败：{e:#}")))?;
    let words = c.tts.words(&clip).map(|w| tts::align_words(&raw, &w)).unwrap_or_default();
    let url = format!("/api/audio/{}.{}", clip.key, clip.ext);
    Ok(Json(ClipView { seq, url, voice, narrated: false, words }).into_response())
}

/// Clips are named by a hash of their voice and text, so they are shared by
/// everyone who reads the same sentence with the same voice.
pub async fn audio(State(c): S, Path(file): Path<String>) -> Result<Response, ApiError> {
    c.tts.audio_path(&file).ok_or_else(|| ApiError::not_found("no such clip"))?;
    let mime = if file.ends_with(".mp3") { "audio/mpeg" } else { "audio/wav" };
    media_file(&c, &format!("clips/{file}"), mime, "private, max-age=31536000, immutable").await
}

/// A narrated clip of this user's.
pub async fn narration(State(c): S, Extension(d): Me, Path(file): Path<String>) -> Result<Response, ApiError> {
    let key = narration_key(&file).ok_or_else(|| ApiError::not_found("no such clip"))?;
    media_file(&c, &narration_path(d.owner, key), "audio/mpeg", "private, max-age=31536000, immutable").await
}

pub async fn get_progress(State(c): S, Extension(d): Me, Path(p): KeyPath) -> ApiResult<Value> {
    let (uid, _) = book_of(&c, &d, p).await?;
    Ok(Json(book_view(&book_row(&c, &d, &uid).await?)["progress"].clone()))
}

#[derive(Deserialize)]
pub struct ProgressBody {
    seq: i64,
}

async fn anchor(c: &Cloud, d: &Device, uid: &str, seq: i64) -> Result<String, ApiError> {
    let row = c
        .client()
        .await?
        .query_opt("SELECT raw FROM segments WHERE owner = $1 AND uid = $2 AND seq = $3", &[&d.owner, &uid, &seq])
        .await?
        .ok_or_else(|| ApiError::not_found("sentence not found"))?;
    Ok(row.get(0))
}

pub async fn put_progress(State(c): S, Extension(d): Me, Path(p): KeyPath, Json(b): Json<ProgressBody>) -> Result<StatusCode, ApiError> {
    let (uid, rev) = book_of(&c, &d, p).await?;
    let anchor = anchor(&c, &d, &uid, b.seq).await?;
    let change = Change::Progress { uid, rev, seq: b.seq, anchor, device: d.id.clone(), at: db::now() };
    sync::apply(&c, &d, vec![change]).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct RateBody {
    rate: Option<f64>,
}

pub async fn put_rate(State(c): S, Extension(d): Me, Path(p): KeyPath, Json(b): Json<RateBody>) -> Result<StatusCode, ApiError> {
    if b.rate.is_some_and(|r| !(0.25..=4.0).contains(&r)) {
        return Err(ApiError::unprocessable("rate must be between 0.25 and 4"));
    }
    let (uid, _) = book_of(&c, &d, p).await?;
    sync::apply(&c, &d, vec![Change::Rate { uid, rate: b.rate, at: db::now() }]).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_notes(State(c): S, Extension(d): Me, Path(p): KeyPath) -> ApiResult<Vec<Value>> {
    let id = p.1;
    let (uid, _) = book_of(&c, &d, p).await?;
    let rows = c
        .client()
        .await?
        .query(
            "SELECT id, seq, quote, note, created_at FROM notes WHERE owner = $1 AND uid = $2 AND NOT deleted ORDER BY seq, created_at",
            &[&d.owner, &uid],
        )
        .await?;
    let notes = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, String>("id"),
                "book": key(id),
                "seq": r.get::<_, i64>("seq"),
                "quote": r.get::<_, String>("quote"),
                "note": r.get::<_, String>("note"),
                "created_at": r.get::<_, String>("created_at"),
            })
        })
        .collect();
    Ok(Json(notes))
}

#[derive(Deserialize)]
pub struct NewNote {
    seq: i64,
    quote: String,
    #[serde(default)]
    note: String,
}

pub async fn add_note(State(c): S, Extension(d): Me, Path(p): KeyPath, Json(b): Json<NewNote>) -> ApiResult<Value> {
    let book_id = p.1;
    let (uid, rev) = book_of(&c, &d, p).await?;
    let quote = b.quote.trim().to_string();
    if quote.is_empty() {
        return Err(ApiError::unprocessable("quote is empty"));
    }
    let anchor = anchor(&c, &d, &uid, b.seq).await?;
    let id = random_hex(16)?;
    let now = db::now();
    let note = b.note.trim().to_string();
    let change = Change::Note {
        id: id.clone(),
        uid,
        rev,
        seq: b.seq,
        anchor,
        quote: quote.clone(),
        note: note.clone(),
        created_at: now.clone(),
        at: now.clone(),
        deleted: false,
    };
    sync::apply(&c, &d, vec![change]).await?;
    Ok(Json(json!({ "id": id, "book": key(book_id), "seq": b.seq, "quote": quote, "note": note, "created_at": now })))
}

/// One of this user's notes as stored, to change and send back through [`sync::apply`].
async fn stored_note(c: &Cloud, d: &Device, id: &str) -> Result<Change, ApiError> {
    let r = c
        .client()
        .await?
        .query_opt(
            "SELECT id, uid, rev, seq, anchor, quote, note, created_at FROM notes WHERE id = $1 AND owner = $2 AND NOT deleted",
            &[&id, &d.owner],
        )
        .await?
        .ok_or_else(|| ApiError::not_found("note not found"))?;
    Ok(Change::Note {
        id: r.get("id"),
        uid: r.get("uid"),
        rev: r.get("rev"),
        seq: r.get("seq"),
        anchor: r.get("anchor"),
        quote: r.get("quote"),
        note: r.get("note"),
        created_at: r.get("created_at"),
        at: db::now(),
        deleted: false,
    })
}

#[derive(Deserialize)]
pub struct NoteEdit {
    note: String,
}

pub async fn update_note(State(c): S, Extension(d): Me, Path(id): Path<String>, Json(b): Json<NoteEdit>) -> Result<StatusCode, ApiError> {
    let mut change = stored_note(&c, &d, &id).await?;
    if let Change::Note { note, .. } = &mut change {
        *note = b.note.trim().to_string();
    }
    sync::apply(&c, &d, vec![change]).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_note(State(c): S, Extension(d): Me, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let mut change = stored_note(&c, &d, &id).await?;
    if let Change::Note { deleted, .. } = &mut change {
        *deleted = true;
    }
    sync::apply(&c, &d, vec![change]).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct SettingsView {
    settings: Settings,
    voices: Vec<Voice>,
    defaults: HashMap<Lang, String>,
    translate: bool,
}

pub async fn get_settings(State(c): S, Extension(d): Me) -> ApiResult<SettingsView> {
    let settings = settings(&c, &d).await?;
    let voices = c.tts.voices().await.into_iter().filter(|v| v.id.starts_with("edge:")).collect();
    let defaults = [Lang::Zh, Lang::En, Lang::Ja].into_iter().map(|l| (l, c.tts.default_voice(l))).collect();
    Ok(Json(SettingsView { settings, voices, defaults, translate: false }))
}

pub async fn put_settings(State(c): S, Extension(d): Me, Json(s): Json<Settings>) -> Result<StatusCode, ApiError> {
    if !(0.25..=4.0).contains(&s.rate) {
        return Err(ApiError::unprocessable("rate must be between 0.25 and 4"));
    }
    let change = Change::Setting { key: "settings".into(), value: serde_json::to_value(&s)?, at: db::now() };
    sync::apply(&c, &d, vec![change]).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct PreviewBody {
    voice: String,
    lang: Lang,
}

/// A short sample of an Edge voice, for the settings page.
pub async fn preview_voice(State(c): S, Json(b): Json<PreviewBody>) -> ApiResult<Value> {
    if !b.voice.starts_with("edge:") {
        return Err(ApiError::unprocessable("云端只有 Edge 语音"));
    }
    let text = match b.lang {
        Lang::Zh => "你好，这是试听。今天，我们一起读一本好书。",
        Lang::En => "Hello, this is a voice preview. Let's read a good book together.",
        Lang::Ja => "こんにちは、これは試聴です。一緒に本を読みましょう。",
    };
    let clip = c.tts.clip(text, &b.voice).await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("合成失败：{e:#}")))?;
    Ok(Json(json!({ "url": format!("/api/audio/{}.{}", clip.key, clip.ext) })))
}

/// Happy Path is reached from the desktop app only, for now.
pub async fn hp_status() -> Json<Value> {
    Json(json!({ "configured": false, "pending": 0 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clip_names_reach_the_disk() {
        let key = "0123456789abcdef0123456789abcdef";
        assert_eq!(narration_key(&format!("{key}.mp3")), Some(key));
        assert_eq!(narration_path(7, key), format!("clips/premium/7/{key}.mp3"));
        for bad in [
            key.to_string(),
            format!("{key}.wav"),
            format!("{}.mp3", key.to_uppercase()),
            format!("{}.mp3", &key[1..]),
            format!("../{}.mp3", &key[3..]),
            format!("..\\{}.mp3", &key[3..]),
            ".mp3".to_string(),
        ] {
            assert_eq!(narration_key(&bad), None, "{bad}");
        }
    }
}

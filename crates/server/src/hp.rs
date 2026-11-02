//! Happy Path proxy. The browser never sees the key: it names a sentence by
//! (book, seq), and the server sends Happy Path only the word and that one
//! sentence, as the integration contract asks.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use auris_core::calibre::BookKey;
use auris_core::clean::Lang;
use auris_core::epub::BlockKind;
use auris_core::happypath::{self, HappyPath, LookupRequest};
use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiError, ApiResult, AppState, S};

pub(crate) fn client(s: &AppState) -> Result<Arc<HappyPath>, ApiError> {
    s.happypath
        .read()
        .unwrap()
        .clone()
        .ok_or_else(|| ApiError::unprocessable("还没有连接 Happy Path（在设置里填写地址和密钥）"))
}

/// Happy Path only knows English and Japanese books here.
fn hp_language(lang: Lang) -> Option<&'static str> {
    match lang {
        Lang::En => Some("en"),
        Lang::Ja => Some("ja"),
        Lang::Zh => None,
    }
}

pub(crate) fn hp_error(e: anyhow::Error) -> ApiError {
    let status = match e.downcast_ref::<happypath::HpError>() {
        Some(hp) if hp.status == 401 || hp.status == 403 => StatusCode::UNAUTHORIZED,
        Some(hp) if hp.status == 429 => StatusCode::TOO_MANY_REQUESTS,
        Some(hp) if hp.status == 400 => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::BAD_GATEWAY,
    };
    ApiError(status, format!("{e:#}"))
}

#[derive(Serialize)]
pub struct StatusView {
    configured: bool,
    pending: i64,
}

pub async fn status(State(s): S) -> ApiResult<StatusView> {
    let configured = s.happypath.read().unwrap().is_some();
    let pending = s.store.lock().unwrap().hp_pending_count()?;
    Ok(Json(StatusView { configured, pending }))
}

#[derive(Deserialize)]
pub struct LookupBody {
    book: BookKey,
    seq: i64,
    term: String,
    /// `false` looks the word up without recording it or queuing it for review.
    #[serde(default = "yes")]
    record: bool,
}

fn yes() -> bool {
    true
}

/// Looks a word up in Happy Path, recording it with its sentence. If Happy Path
/// cannot be reached the lookup is kept locally and resent later, so the word
/// is not lost; the reply then says `pending: true`.
pub async fn lookup(State(s): S, Json(b): Json<LookupBody>) -> ApiResult<Value> {
    let hp = client(&s)?;
    let term = b.term.trim();
    if term.is_empty() || term.chars().count() > 100 {
        return Err(ApiError::unprocessable("要查的词为空或太长"));
    }
    let (seg, lang) = {
        let store = s.store.lock().unwrap();
        let seg = store.segment(&b.book, b.seq)?.ok_or_else(|| ApiError::not_found("sentence not found"))?;
        // A kanji-only line of a Japanese book is tagged Chinese; its words are Japanese.
        let lang = if seg.lang == Lang::Zh && crate::japanese_chapter(&store.chapter(&b.book, seg.chapter)?) { Lang::Ja } else { seg.lang };
        (seg, lang)
    };
    let language = hp_language(lang).ok_or_else(|| ApiError::unprocessable("Happy Path 目前只接英文和日文"))?;
    let book = s.book(&b.book)?;
    let reference = happypath::sentence_ref(&b.book, seg.chapter, b.seq);
    let context = if lang == Lang::Ja { auris_core::furigana::strip_readings(&seg.raw) } else { seg.raw.clone() };
    let req = LookupRequest {
        language,
        term,
        context: &context,
        title: &book.title,
        reference: &reference,
        topics: &[],
        record: b.record,
    };
    match hp.lookup(&req).await {
        Ok(v) => Ok(Json(v)),
        Err(e) if b.record && happypath::is_transient(&e) => {
            tracing::warn!("happy path lookup queued: {e:#}");
            s.store.lock().unwrap().add_hp_pending(&req.signal().to_string())?;
            Ok(Json(json!({ "term": term, "language": language, "found": false, "pending": true, "error": format!("{e:#}") })))
        }
        Err(e) => Err(hp_error(e)),
    }
}

#[derive(Deserialize)]
pub struct KnownBody {
    book: BookKey,
    seq: i64,
    term: String,
    known: bool,
}

/// Tells Happy Path the user knows a word (or takes that back), with the
/// sentence it was in. Not queued when Happy Path is unreachable: it is a
/// choice made on the spot, and applying it later would be confusing.
pub async fn known(State(s): S, Json(b): Json<KnownBody>) -> ApiResult<Value> {
    let hp = client(&s)?;
    let term = b.term.trim();
    if term.is_empty() || term.chars().count() > 100 {
        return Err(ApiError::unprocessable("单词为空或太长"));
    }
    let seg = s.store.lock().unwrap().segment(&b.book, b.seq)?.ok_or_else(|| ApiError::not_found("sentence not found"))?;
    let language = hp_language(seg.lang).ok_or_else(|| ApiError::unprocessable("Happy Path 目前只接英文和日文"))?;
    let book = s.book(&b.book)?;
    let reference = happypath::sentence_ref(&b.book, seg.chapter, b.seq);
    let result = known_any(&hp, language, term, &seg.raw, &book.title, &reference, b.known).await?;
    let result = result.ok_or_else(|| ApiError::unprocessable("Happy Path 词库里没有这个词"))?;
    // The word may be marked in any chapter of the book.
    s.hp_marks.lock().unwrap().retain(|(book, _), _| *book != b.book);
    Ok(Json(result))
}

/// Marks `term` known (or takes that back). Happy Path may not know the word
/// as written ("devising") but know its base form ("devise"), which is what
/// made it underlined; those are tried next. `None` when it knows none of them.
pub(crate) async fn known_any(
    hp: &HappyPath,
    language: &str,
    term: &str,
    context: &str,
    title: &str,
    reference: &str,
    known: bool,
) -> Result<Option<Value>, ApiError> {
    let mut candidates = vec![term.to_string()];
    if language == "en" {
        candidates.extend(happypath::base_forms(&term.to_lowercase()));
    }
    for candidate in &candidates {
        let req = LookupRequest { language, term: candidate, context, title, reference, topics: &[], record: false };
        match hp.mark_known(&req, known).await {
            Ok(v) => return Ok(Some(v)),
            Err(e) if e.downcast_ref::<happypath::HpError>().is_some_and(|hp| hp.status == 404) => continue,
            Err(e) => return Err(hp_error(e)),
        }
    }
    Ok(None)
}

#[derive(Deserialize)]
pub struct MarksBody {
    book: BookKey,
    chapter: i64,
}

#[derive(Serialize)]
pub struct MarksView {
    /// Lowercase word → status, only for words worth marking (unseen, new, learning);
    /// see [`happypath::mark_for`].
    marks: serde_json::Map<String, Value>,
}

const MARKS_TTL: Duration = Duration::from_secs(600);

/// Which words of an English chapter the user has not learned yet. Happy Path
/// records nothing for this call.
pub async fn marks(State(s): S, Json(b): Json<MarksBody>) -> ApiResult<MarksView> {
    let hp = client(&s)?;
    let cache_key = (b.book.clone(), b.chapter);
    if let Some((at, v)) = s.hp_marks.lock().unwrap().get(&cache_key) {
        if at.elapsed() < MARKS_TTL {
            return Ok(Json(MarksView { marks: v.as_object().cloned().unwrap_or_default() }));
        }
    }
    let segments = s.store.lock().unwrap().chapter(&b.book, b.chapter)?;
    let terms = happypath::english_terms(segments.iter().filter(|g| g.lang == Lang::En && g.kind != BlockKind::Image).map(|g| g.raw.as_str()));
    let marks = marks_for_terms(&hp, terms).await?;
    s.hp_marks.lock().unwrap().insert(cache_key, (Instant::now(), Value::Object(marks.clone())));
    Ok(Json(MarksView { marks }))
}

/// Lowercase word → mark (unseen, new, learning), for those of `terms` worth
/// marking; see [`happypath::mark_for`]. Records nothing in Happy Path.
pub(crate) async fn marks_for_terms(hp: &HappyPath, terms: Vec<String>) -> Result<serde_json::Map<String, Value>, ApiError> {
    // Each word together with its likely base forms, asked about all at once.
    let forms: Vec<(String, Vec<String>)> = terms.into_iter().map(|t| {
        let base = happypath::base_forms(&t);
        (t, base)
    }).collect();
    let mut asked: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for (t, base) in &forms {
        for w in std::iter::once(t).chain(base) {
            if seen.insert(w.clone()) {
                asked.push(w.clone());
            }
        }
    }
    let mut statuses: HashMap<String, (String, bool)> = HashMap::new();
    for batch in asked.chunks(happypath::STATUS_BATCH) {
        let resp = hp.lexicon_status("en", batch).await.map_err(hp_error)?;
        for item in resp["terms"].as_array().into_iter().flatten() {
            let (Some(term), Some(status)) = (item["term"].as_str(), item["status"].as_str()) else { continue };
            // Happy Path judges unseen and new words against the user's level.
            let likely_known = item["likelyKnown"].as_bool().unwrap_or(false);
            statuses.insert(term.to_lowercase(), (status.to_string(), likely_known));
        }
    }
    let mut marks = serde_json::Map::new();
    for (t, base) in &forms {
        let known: Vec<happypath::FormStatus> = std::iter::once(t)
            .chain(base)
            .filter_map(|w| statuses.get(w))
            .map(|(status, likely_known)| happypath::FormStatus { status: status.as_str(), likely_known: *likely_known })
            .collect();
        if let Some(mark) = happypath::mark_for(&known) {
            marks.insert(t.clone(), json!(mark));
        }
    }
    Ok(marks)
}

#[derive(Deserialize)]
pub struct ReviewQuery {
    book: BookKey,
    chapter: i64,
}

/// The words the user looked up in this chapter, newest first, with their sentences.
pub async fn review(State(s): S, Query(q): Query<ReviewQuery>) -> ApiResult<Value> {
    let hp = client(&s)?;
    let prefix = happypath::chapter_ref_prefix(&q.book, q.chapter);
    let lang = s.store.lock().unwrap().chapter(&q.book, q.chapter)?.iter().find_map(|g| hp_language(g.lang)).unwrap_or("en");
    Ok(Json(hp.source_words(lang, &prefix).await.map_err(hp_error)?))
}

const RESEND_EVERY: Duration = Duration::from_secs(60);
const SIGNAL_BATCH: usize = 50;

/// Resends lookups that could not be delivered, in batches of 50, once a minute.
pub async fn resend_pending(s: Arc<AppState>) {
    loop {
        tokio::time::sleep(RESEND_EVERY).await;
        let Some(hp) = s.happypath.read().unwrap().clone() else { continue };
        let Ok(batch) = s.store.lock().unwrap().hp_pending(SIGNAL_BATCH) else { continue };
        if batch.is_empty() {
            continue;
        }
        let ids: Vec<i64> = batch.iter().map(|(id, _)| *id).collect();
        let signals: Vec<Value> = batch.iter().filter_map(|(_, j)| serde_json::from_str(j).ok()).collect();
        match hp.signals(&signals).await {
            Ok(_) => {
                tracing::info!("resent {} lookups to happy path", ids.len());
                let _ = s.store.lock().unwrap().remove_hp_pending(&ids);
            }
            // Happy Path rejected the batch as invalid; retrying would fail forever.
            Err(e) if !happypath::is_transient(&e) => {
                tracing::error!("happy path rejected {} queued lookups, dropping them: {e:#}", ids.len());
                let _ = s.store.lock().unwrap().remove_hp_pending(&ids);
            }
            Err(e) => tracing::warn!("happy path still unreachable: {e:#}"),
        }
    }
}

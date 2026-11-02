//! Papers: the PDFs in Zotero, read in the browser with pdf.js. The server
//! lists them, serves the files, keeps notes and the page last read, asks
//! Happy Path which words to mark, and writes each paper's notes into Obsidian.

use std::sync::Arc;
use std::time::{Duration, Instant};

use auris_core::happypath::{self, LookupRequest};
use auris_core::obsidian;
use auris_core::store::{PaperNote, PaperWord};
use auris_core::zotero::Paper;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::hp::{client, hp_error, known_any, marks_for_terms};
use crate::{ApiError, ApiResult, AppState, S};

const PAPERS_TTL: Duration = Duration::from_secs(30);
const MARKS_TTL: Duration = Duration::from_secs(600);
/// A paper's text sent for marking; far more than any paper has.
const MARKS_MAX_CHARS: usize = 2_000_000;
const SENTENCE_MAX_CHARS: usize = 1000;

impl AppState {
    /// The papers in Zotero, refreshed at most every 30 seconds.
    fn papers(&self) -> Result<Arc<Vec<Paper>>, ApiError> {
        let zotero = self.zotero.read().unwrap().clone().ok_or_else(|| ApiError::unprocessable("没有找到 Zotero 的数据目录（在设置里填写）"))?;
        let mut cache = self.papers.lock().unwrap();
        if let Some((at, papers)) = cache.as_ref() {
            if at.elapsed() < PAPERS_TTL {
                return Ok(papers.clone());
            }
        }
        let papers = Arc::new(zotero.papers()?);
        *cache = Some((Instant::now(), papers.clone()));
        Ok(papers)
    }

    fn paper(&self, key: &str) -> Result<Paper, ApiError> {
        self.papers()?.iter().find(|p| p.key == key).cloned().ok_or_else(|| ApiError::not_found("paper not found"))
    }

    /// Rewrites the paper's file in Obsidian, if a folder is set. Returns its path.
    fn export_paper(&self, paper: &Paper) -> Result<Option<std::path::PathBuf>, ApiError> {
        let Some(dir) = self.obsidian.read().unwrap().clone() else { return Ok(None) };
        let (notes, words) = {
            let store = self.store.lock().unwrap();
            (store.paper_notes(&paper.key)?, store.paper_words(&paper.key)?)
        };
        Ok(Some(obsidian::write(&dir, paper, &notes, &words)?))
    }

    /// After a change: keep Obsidian in step, without failing the change itself.
    fn sync_obsidian(&self, key: &str) {
        let result = self.paper(key).and_then(|p| self.export_paper(&p));
        if let Err(ApiError(_, msg)) = result {
            tracing::warn!("obsidian export of {key}: {msg}");
        }
    }
}

#[derive(Serialize)]
pub struct PaperView {
    #[serde(flatten)]
    paper: Paper,
    /// The page last read (1-based), if the paper was opened before.
    page: Option<i64>,
    read_at: Option<String>,
}

pub async fn list(State(s): S) -> ApiResult<Vec<PaperView>> {
    let papers = s.papers()?;
    let progress = s.store.lock().unwrap().paper_progress()?;
    Ok(Json(
        papers
            .iter()
            .map(|p| {
                let pr = progress.get(&p.key);
                PaperView { paper: p.clone(), page: pr.map(|x| x.0), read_at: pr.map(|x| x.1.clone()) }
            })
            .collect(),
    ))
}

#[derive(Serialize)]
pub struct PaperDetail {
    #[serde(flatten)]
    view: PaperView,
    /// Where its notes go in Obsidian, when a folder is set.
    obsidian_file: Option<String>,
}

pub async fn detail(State(s): S, Path(key): Path<String>) -> ApiResult<PaperDetail> {
    let paper = s.paper(&key)?;
    let pr = s.store.lock().unwrap().paper_progress()?.remove(&key);
    let obsidian_file = s.obsidian.read().unwrap().as_ref().map(|d| obsidian::file_for(d, &paper).display().to_string());
    Ok(Json(PaperDetail { view: PaperView { paper, page: pr.as_ref().map(|x| x.0), read_at: pr.map(|x| x.1) }, obsidian_file }))
}

pub async fn pdf(State(s): S, Path(key): Path<String>) -> Result<Response, ApiError> {
    let paper = s.paper(&key)?;
    let bytes = tokio::fs::read(&paper.path).await.map_err(|e| ApiError::unprocessable(format!("读不了 PDF（{e}）")))?;
    Ok(([(header::CONTENT_TYPE, "application/pdf"), (header::CACHE_CONTROL, "private, max-age=300")], bytes).into_response())
}

#[derive(Deserialize)]
pub struct PageBody {
    page: i64,
}

pub async fn put_progress(State(s): S, Path(key): Path<String>, Json(b): Json<PageBody>) -> Result<StatusCode, ApiError> {
    if b.page < 1 {
        return Err(ApiError::unprocessable("page starts at 1"));
    }
    s.store.lock().unwrap().set_paper_progress(&key, b.page)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn notes(State(s): S, Path(key): Path<String>) -> ApiResult<Vec<PaperNote>> {
    Ok(Json(s.store.lock().unwrap().paper_notes(&key)?))
}

#[derive(Deserialize)]
pub struct NewNote {
    page: i64,
    quote: String,
    #[serde(default)]
    note: String,
}

pub async fn add_note(State(s): S, Path(key): Path<String>, Json(b): Json<NewNote>) -> ApiResult<PaperNote> {
    let quote = b.quote.trim();
    if quote.is_empty() {
        return Err(ApiError::unprocessable("quote is empty"));
    }
    s.paper(&key)?;
    let note = s.store.lock().unwrap().add_paper_note(&key, b.page, quote, b.note.trim())?;
    s.sync_obsidian(&key);
    Ok(Json(note))
}

#[derive(Deserialize)]
pub struct NoteEdit {
    note: String,
}

pub async fn update_note(State(s): S, Path(id): Path<i64>, Json(b): Json<NoteEdit>) -> Result<StatusCode, ApiError> {
    let paper = {
        let store = s.store.lock().unwrap();
        let paper = store.paper_of_note(id)?.ok_or_else(|| ApiError::not_found("note not found"))?;
        store.update_paper_note(id, b.note.trim())?;
        paper
    };
    s.sync_obsidian(&paper);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_note(State(s): S, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let paper = {
        let store = s.store.lock().unwrap();
        let paper = store.paper_of_note(id)?.ok_or_else(|| ApiError::not_found("note not found"))?;
        store.delete_paper_note(id)?;
        paper
    };
    s.sync_obsidian(&paper);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn words(State(s): S, Path(key): Path<String>) -> ApiResult<Vec<PaperWord>> {
    Ok(Json(s.store.lock().unwrap().paper_words(&key)?))
}

pub async fn delete_word(State(s): S, Path((key, term)): Path<(String, String)>) -> Result<StatusCode, ApiError> {
    if !s.store.lock().unwrap().delete_paper_word(&key, &term)? {
        return Err(ApiError::not_found("word not found"));
    }
    s.sync_obsidian(&key);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn export(State(s): S, Path(key): Path<String>) -> ApiResult<Value> {
    let paper = s.paper(&key)?;
    let path = s.export_paper(&paper)?.ok_or_else(|| ApiError::unprocessable("还没有设置 Obsidian 文件夹（在设置里填写）"))?;
    Ok(Json(json!({ "path": path.display().to_string() })))
}

#[derive(Deserialize)]
pub struct MarksBody {
    /// The paper's text, as pdf.js extracts it.
    text: String,
}

#[derive(Serialize)]
pub struct MarksView {
    marks: serde_json::Map<String, Value>,
}

/// Which words of the paper the user has not learned yet; Happy Path records nothing.
pub async fn marks(State(s): S, Path(key): Path<String>, Json(b): Json<MarksBody>) -> ApiResult<MarksView> {
    let hp = client(&s)?;
    if let Some((at, v)) = s.paper_marks.lock().unwrap().get(&key) {
        if at.elapsed() < MARKS_TTL {
            return Ok(Json(MarksView { marks: v.as_object().cloned().unwrap_or_default() }));
        }
    }
    if b.text.len() > MARKS_MAX_CHARS {
        return Err(ApiError::unprocessable("text too long"));
    }
    let terms = happypath::english_terms([b.text.as_str()]);
    let marks = marks_for_terms(&hp, terms).await?;
    s.paper_marks.lock().unwrap().insert(key, (Instant::now(), Value::Object(marks.clone())));
    Ok(Json(MarksView { marks }))
}

#[derive(Deserialize)]
pub struct WordBody {
    page: i64,
    term: String,
    /// The sentence the word is in, as shown on the page.
    sentence: String,
    #[serde(default)]
    known: bool,
}

fn checked(b: &WordBody) -> Result<(&str, String), ApiError> {
    let term = b.term.trim();
    if term.is_empty() || term.chars().count() > 100 {
        return Err(ApiError::unprocessable("要查的词为空或太长"));
    }
    Ok((term, b.sentence.trim().chars().take(SENTENCE_MAX_CHARS).collect()))
}

/// `zotero:<attachment key>/p<page>`: how Happy Path points back at a page.
fn page_ref(key: &str, page: i64) -> String {
    format!("zotero:{key}/p{page}")
}

/// Looks a word up in Happy Path, which queues it for review; a word found is
/// also kept with the paper for its Obsidian note.
pub async fn lookup(State(s): S, Path(key): Path<String>, Json(b): Json<WordBody>) -> ApiResult<Value> {
    let hp = client(&s)?;
    let (term, sentence) = checked(&b)?;
    let paper = s.paper(&key)?;
    let reference = page_ref(&key, b.page);
    let req = LookupRequest {
        language: "en",
        term,
        context: &sentence,
        title: &paper.title,
        reference: &reference,
        topics: &[],
        record: true,
    };
    let result = match hp.lookup(&req).await {
        Ok(v) => v,
        Err(e) if happypath::is_transient(&e) => {
            tracing::warn!("happy path lookup queued: {e:#}");
            s.store.lock().unwrap().add_hp_pending(&req.signal().to_string())?;
            return Ok(Json(json!({ "term": term, "language": "en", "found": false, "pending": true, "error": format!("{e:#}") })));
        }
        Err(e) => return Err(hp_error(e)),
    };
    if result["found"].as_bool() == Some(true) {
        let word = result["lemma"].as_str().filter(|l| !l.is_empty()).unwrap_or(term);
        let meaning = result["meaning"].as_str().unwrap_or_default().lines().next().unwrap_or_default();
        s.store.lock().unwrap().save_paper_word(&key, word, b.page, &sentence, meaning)?;
        s.sync_obsidian(&key);
    }
    Ok(Json(result))
}

/// Tells Happy Path the user knows a word, or takes that back.
pub async fn known(State(s): S, Path(key): Path<String>, Json(b): Json<WordBody>) -> ApiResult<Value> {
    let hp = client(&s)?;
    let (term, sentence) = checked(&b)?;
    let paper = s.paper(&key)?;
    let reference = page_ref(&key, b.page);
    let result = known_any(&hp, "en", term, &sentence, &paper.title, &reference, b.known)
        .await?
        .ok_or_else(|| ApiError::unprocessable("Happy Path 词库里没有这个词"))?;
    s.paper_marks.lock().unwrap().remove(&key);
    Ok(Json(result))
}

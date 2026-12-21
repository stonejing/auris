//! Auris HTTP API. Everything (desktop window, phone browser, retroword, the
//! MCP server) goes through this one surface.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use auris_core::calibre::{Book, BookKey, Library};
use auris_core::clean::Lang;
use auris_core::config::{Config, LibraryConfig};
use auris_core::epub::BlockKind;
use auris_core::store::{ChapterInfo, Note, Progress, PronunciationOverride, Settings, Store, VocabEntry};
use auris_core::translate::{self, Gemini, OpenAiTranslator, Translation, Translator};
use auris_core::tts::{Tts, Voice};
use auris_core::import;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;

mod hp;
mod narration;
mod papers;
mod pregen;
mod settings;
mod sync;
mod web;

pub struct AppState {
    cfg: Config,
    /// The libraries that could be opened. Replaced when they are edited in
    /// settings, so a new library shows up without a restart.
    libs: std::sync::RwLock<Arc<Vec<Library>>>,
    store: Mutex<Store>,
    tts: Tts,
    /// Replaced when translation settings are saved, so they apply without a restart.
    translator: std::sync::RwLock<Option<Arc<Translator>>>,
    import_lock: tokio::sync::Mutex<()>,
    books: Mutex<Option<(Instant, Arc<Vec<Book>>)>>,
    narrator: Mutex<pregen::NarratorStatus>,
    /// Nudges the narrator when the queue changes.
    pregen_wake: tokio::sync::Notify,
    /// Replaced when Happy Path settings are saved.
    happypath: std::sync::RwLock<Option<Arc<auris_core::happypath::HappyPath>>>,
    /// Word statuses per (book, chapter), briefly, to stay under Happy Path's rate limit.
    hp_marks: Mutex<HashMap<(BookKey, i64), (Instant, serde_json::Value)>>,
    /// Zotero, where papers come from; replaced when its folder is changed in settings.
    zotero: std::sync::RwLock<Option<Arc<auris_core::zotero::Zotero>>>,
    papers: Mutex<Option<(Instant, Arc<Vec<auris_core::zotero::Paper>>)>>,
    /// Word statuses per paper, like `hp_marks`.
    paper_marks: Mutex<HashMap<String, (Instant, serde_json::Value)>>,
    /// The Obsidian folder paper notes are written to.
    obsidian: std::sync::RwLock<Option<std::path::PathBuf>>,
    /// Auris Cloud; replaced when logging in or out in settings.
    cloud: std::sync::RwLock<Option<auris_core::config::CloudConfig>>,
    sync_status: Mutex<sync::SyncStatus>,
    clip_status: Mutex<narration::ClipStatus>,
    /// Nudges the sync loop after a change here.
    sync_wake: tokio::sync::Notify,
}

type S = State<Arc<AppState>>;

impl AppState {
    pub fn new(cfg: Config) -> anyhow::Result<Arc<Self>> {
        let libs = std::sync::RwLock::new(Arc::new(open_libraries(&cfg.libraries, &cfg.data_dir)));
        let store = Store::open(&cfg.data_dir.join("auris.db"))?;
        let tts = Tts::new(cfg.cache_dir.join("audio"), cfg.lark.clone())?;
        tts.set_openai(cfg.openai_tts.clone());
        let translator = std::sync::RwLock::new(translator_from(&cfg));
        let happypath = cfg.happypath.clone().map(|c| Arc::new(auris_core::happypath::HappyPath::new(c)));
        let zotero = cfg.zotero.clone().map(|dir| Arc::new(auris_core::zotero::Zotero::new(dir, &cfg.cache_dir)));
        let obsidian = std::sync::RwLock::new(cfg.obsidian.clone());
        let cloud = std::sync::RwLock::new(cfg.cloud.clone());
        Ok(Arc::new(Self {
            cloud,
            sync_status: Mutex::default(),
            clip_status: Mutex::default(),
            sync_wake: tokio::sync::Notify::new(),
            cfg,
            libs,
            store: Mutex::new(store),
            tts,
            translator,
            import_lock: tokio::sync::Mutex::new(()),
            books: Mutex::new(None),
            narrator: Mutex::default(),
            pregen_wake: tokio::sync::Notify::new(),
            happypath: std::sync::RwLock::new(happypath),
            hp_marks: Mutex::default(),
            zotero: std::sync::RwLock::new(zotero),
            papers: Mutex::new(None),
            paper_marks: Mutex::default(),
            obsidian,
        }))
    }

    fn libraries(&self) -> Arc<Vec<Library>> {
        self.libs.read().unwrap().clone()
    }

    fn library(&self, id: &str) -> Result<Library, ApiError> {
        self.libraries().iter().find(|l| l.id() == id).cloned().ok_or_else(|| ApiError::not_found("library not found"))
    }

    /// Reopens the libraries after they were edited.
    fn set_libraries(&self, cfgs: &[LibraryConfig]) {
        *self.libs.write().unwrap() = Arc::new(open_libraries(cfgs, &self.cfg.data_dir));
        *self.books.lock().unwrap() = None;
    }

    /// The books of every library. A library that cannot be read (a drive that
    /// is not plugged in) is left out rather than hiding the others.
    fn books(&self) -> anyhow::Result<Arc<Vec<Book>>> {
        let mut cache = self.books.lock().unwrap();
        if let Some((at, books)) = cache.as_ref() {
            if at.elapsed() < Duration::from_secs(30) {
                return Ok(books.clone());
            }
        }
        let libs = self.libraries();
        let mut all = Vec::new();
        let mut last_err = None;
        for lib in libs.iter() {
            match lib.books() {
                Ok(books) => all.extend(books),
                Err(e) => {
                    tracing::warn!("library {}: {e:#}", lib.id());
                    last_err = Some(e);
                }
            }
        }
        if let Some(e) = last_err.filter(|_| all.is_empty()) {
            return Err(e);
        }
        let books = Arc::new(all);
        *cache = Some((Instant::now(), books.clone()));
        Ok(books)
    }

    fn book(&self, key: &BookKey) -> Result<Book, ApiError> {
        self.books()?
            .iter()
            .find(|b| b.lib == key.lib && b.id == key.id)
            .cloned()
            .ok_or_else(|| ApiError::not_found("book not found"))
    }

    /// Imports the book on first use (or when the file or cleaner changed).
    async fn ensure_imported(self: &Arc<Self>, key: &BookKey) -> Result<(), ApiError> {
        let book = self.book(key)?;
        let lib = self.library(&key.lib)?;
        if !import::can_import(&book) {
            return Err(ApiError::unprocessable(format!("只读 EPUB，请先在 Calibre 里转换（现有：{}）", book.formats.join(", "))));
        }
        let _guard = self.import_lock.lock().await;
        let st = self.clone();
        let started = Instant::now();
        let did = tokio::task::spawn_blocking(move || import::ensure(&st.store, &lib, &book))
            .await?
            .map_err(ApiError::unprocessable)?;
        if did {
            tracing::info!("imported book {key} in {:?}", started.elapsed());
        }
        Ok(())
    }

    fn voice_for(&self, lang: Lang, settings: &Settings) -> String {
        let chosen = match lang {
            Lang::Zh => &settings.voice_zh,
            Lang::En => &settings.voice_en,
            Lang::Ja => &settings.voice_ja,
        };
        // Older versions also had Windows (`win:`) and Azure (`azure:`) voices; those are gone.
        chosen
            .clone()
            .filter(|v| v.starts_with("edge:") || v.starts_with("lark:") || v.starts_with("openai:"))
            .unwrap_or_else(|| self.tts.default_voice(lang))
    }
}

pub(crate) fn translator_from(cfg: &Config) -> Option<Arc<Translator>> {
    match cfg.translate_provider.as_deref() {
        Some("openai") => cfg
            .openai_translate
            .clone()
            .map(|c| Arc::new(Translator::OpenAi(OpenAiTranslator::new(c))))
            .or_else(|| cfg.gemini.clone().map(|g| Arc::new(Translator::Gemini(Gemini::new(g))))),
        Some("gemini") => cfg
            .gemini
            .clone()
            .map(|g| Arc::new(Translator::Gemini(Gemini::new(g))))
            .or_else(|| cfg.openai_translate.clone().map(|c| Arc::new(Translator::OpenAi(OpenAiTranslator::new(c))))),
        _ => cfg
            .gemini
            .clone()
            .map(|g| Arc::new(Translator::Gemini(Gemini::new(g))))
            .or_else(|| cfg.openai_translate.clone().map(|c| Arc::new(Translator::OpenAi(OpenAiTranslator::new(c))))),
    }
}

/// The managed local folder where directly uploaded/dropped EPUBs are stored.
pub(crate) fn local_books_dir(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("books")
}

fn open_libraries(cfgs: &[LibraryConfig], data_dir: &std::path::Path) -> Vec<Library> {
    let mut out: Vec<Library> = cfgs
        .iter()
        .filter_map(|c| match Library::open(&c.id, &c.path) {
            Ok(lib) => Some(lib),
            Err(e) => {
                tracing::warn!("library {} ({}): {e:#}", c.name, c.path.display());
                None
            }
        })
        .collect();
    let local_dir = local_books_dir(data_dir);
    let same_dir = |a: &std::path::Path, b: &std::path::Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    let has_local = out.iter().any(|l| l.id() == "local" || same_dir(l.root(), &local_dir));
    if !has_local && local_dir.is_dir() {
        if let Ok(lib) = Library::open("local", &local_dir) {
            if lib.books().is_ok_and(|b| !b.is_empty()) {
                out.push(lib);
            }
        }
    }
    out
}

pub fn router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .route("/books", get(list_books))
        .route("/books/upload", post(upload_epub).layer(DefaultBodyLimit::max(128 * 1024 * 1024)))
        .route("/books/{lib}/{id}", get(book_detail))
        .route("/books/{lib}/{id}/cover", get(cover))
        .route("/books/{lib}/{id}/image", get(image))
        .route("/books/{lib}/{id}/outline", get(outline))
        .route("/books/{lib}/{id}/chapters/{idx}", get(chapter))
        .route("/books/{lib}/{id}/tts/{seq}", get(tts_clip))
        .route("/books/{lib}/{id}/progress", get(get_progress).put(put_progress))
        .route("/books/{lib}/{id}/rate", put(put_book_rate))
        .route("/books/{lib}/{id}/listened", post(add_listened))
        .route("/listening", get(listening))
        .route("/listening/goal", put(put_listening_goal))
        .route("/books/{lib}/{id}/notes", get(list_notes).post(add_note))
        .route("/books/{lib}/{id}/notes/export", get(export_book_notes))
        .route("/vocab", get(list_vocab).post(add_vocab))
        .route("/vocab/export", get(export_vocab))
        .route("/vocab/{id}", delete(delete_vocab))
        .route("/overrides", get(list_overrides).post(add_override))
        .route("/overrides/{id}", delete(delete_override))
        .route("/books/{lib}/{id}/pregen", get(get_pregen).put(put_pregen).delete(delete_pregen))
        .route("/pregen", get(pregen_queue))
        .route("/notes/{id}", patch(update_note).delete(delete_note))
        .route("/audio/{file}", get(audio))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/translate", post(translate_text))
        .route("/config", get(settings::get_config).put(settings::put_config))
        .route("/config/test/{what}", post(settings::test_service))
        .route("/config/lark/engines", get(settings::lark_engines))
        .route("/tts/preview", post(settings::preview_voice))
        .route("/cache/audio", delete(settings::clear_audio))
        .route("/libraries", get(settings::list_libraries).post(settings::add_library))
        .route("/libraries/{lib}", patch(settings::edit_library).delete(settings::remove_library))
        .route("/library/rescan", post(settings::rescan))
        .route("/hp/status", get(hp::status))
        .route("/hp/lookup", post(hp::lookup))
        .route("/hp/marks", post(hp::marks))
        .route("/hp/known", post(hp::known))
        .route("/hp/review", get(hp::review))
        .route("/papers", get(papers::list))
        .route("/papers/{key}", get(papers::detail))
        .route("/papers/{key}/pdf", get(papers::pdf))
        .route("/papers/{key}/progress", put(papers::put_progress))
        .route("/papers/{key}/notes", get(papers::notes).post(papers::add_note))
        .route("/papers/{key}/words", get(papers::words))
        .route("/papers/{key}/words/{term}", delete(papers::delete_word))
        .route("/papers/{key}/marks", post(papers::marks))
        .route("/papers/{key}/lookup", post(papers::lookup))
        .route("/papers/{key}/known", post(papers::known))
        .route("/papers/{key}/export", post(papers::export))
        .route("/paper-notes/{id}", patch(papers::update_note).delete(papers::delete_note))
        .route("/capabilities", get(capabilities))
        .route("/books/{lib}/{id}/cloud", put(sync::put_wanted))
        .route("/sync", get(sync::status).delete(sync::logout))
        .route("/sync/login", post(sync::login))
        .route("/sync/now", post(sync::now))
        .with_state(state);
    Router::new()
        .nest("/api", api)
        .fallback(web::serve)
        .layer(CorsLayer::permissive())
}

/// Binds and serves until the process exits.
pub async fn serve(state: Arc<AppState>, listener: tokio::net::TcpListener) -> anyhow::Result<()> {
    tokio::spawn(pregen::run(state.clone()));
    tokio::spawn(hp::resend_pending(state.clone()));
    tokio::spawn(sync::run(state.clone()));
    tokio::spawn(narration::run(state.clone()));
    axum::serve(listener, router(state)).await.context("server stopped")
}

pub struct ApiError(StatusCode, String);

impl ApiError {
    fn not_found(msg: &str) -> Self {
        Self(StatusCode::NOT_FOUND, msg.into())
    }
    fn unprocessable(msg: impl ToString) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, msg.to_string())
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, format!("{:#}", e.into()))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.0.is_server_error() {
            tracing::error!("{}", self.1);
        }
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

async fn capabilities() -> Json<auris_proto::Capabilities> {
    Json(auris_proto::Capabilities { kind: "desktop".into(), desktop: true, login: false })
}

/// `/books/{lib}/{id}`.
type KeyPath = Path<(String, i64)>;

fn key((lib, id): (String, i64)) -> BookKey {
    BookKey::new(lib, id)
}

#[derive(Serialize)]
struct BookView {
    /// `<library>/<id>`, what the client names the book by.
    key: BookKey,
    #[serde(flatten)]
    book: Book,
    importable: bool,
    progress: Option<Progress>,
}

impl BookView {
    fn new(book: Book, progress: Option<Progress>) -> Self {
        Self { key: book.key(), importable: import::can_import(&book), progress, book }
    }
}

async fn list_books(State(s): S) -> ApiResult<Vec<BookView>> {
    let books = s.books()?;
    let mut progress: HashMap<BookKey, Progress> =
        s.store.lock().unwrap().all_progress()?.into_iter().map(|p| (p.book.clone(), p)).collect();
    Ok(Json(books.iter().map(|b| BookView::new(b.clone(), progress.remove(&b.key()))).collect()))
}

#[derive(Serialize)]
struct BookDetail {
    #[serde(flatten)]
    view: BookView,
    description: Vec<String>,
    /// The book's own speaking rate; null follows the settings.
    rate: Option<f64>,
    /// While logged in to the cloud: whether the book was put on its shelf by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    cloud_wanted: Option<bool>,
}

async fn book_detail(State(s): S, Path(p): KeyPath) -> ApiResult<BookDetail> {
    let key = key(p);
    let book = s.book(&key)?;
    let description = s.library(&key.lib)?.description(key.id)?;
    let synced = s.cloud.read().unwrap().is_some();
    let (progress, rate, cloud_wanted) = {
        let store = s.store.lock().unwrap();
        let wanted = match synced {
            true => Some(store.sync_books()?.iter().any(|(k, _, w)| *k == key && *w)),
            false => None,
        };
        (store.progress(&key)?, store.book_rate(&key)?, wanted)
    };
    Ok(Json(BookDetail { view: BookView::new(book, progress), description, rate, cloud_wanted }))
}

async fn cover(State(s): S, Path(p): KeyPath) -> Result<Response, ApiError> {
    let key = key(p);
    let book = s.book(&key)?;
    let lib = s.library(&key.lib)?;
    let (bytes, mime) = tokio::task::spawn_blocking(move || lib.cover_bytes(&book))
        .await
        .context("read cover")?
        .ok_or_else(|| ApiError::not_found("no cover"))?;
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "max-age=3600")], bytes).into_response())
}

#[derive(Deserialize)]
struct ImageQuery {
    /// The path inside the EPUB that an image block names.
    path: String,
}

/// A picture from the book, read out of the EPUB the book was imported from.
async fn image(State(s): S, Path(p): KeyPath, axum::extract::Query(q): axum::extract::Query<ImageQuery>) -> Result<Response, ApiError> {
    let key = key(p);
    let source = s.store.lock().unwrap().imported_source(&key)?.ok_or_else(|| ApiError::not_found("book not imported"))?;
    let name = q.path.clone();
    let bytes = tokio::task::spawn_blocking(move || auris_core::epub::resource(std::path::Path::new(&source.path), &name))
        .await
        .context("read image")?
        .map_err(|_| ApiError::not_found("image not in book"))?;
    let ext = q.path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        _ => "image/jpeg",
    };
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "max-age=86400")], bytes).into_response())
}

#[derive(Serialize)]
struct Outline {
    chapters: Vec<ChapterInfo>,
    total: i64,
}

async fn outline(State(s): S, Path(p): KeyPath) -> ApiResult<Outline> {
    let key = key(p);
    s.ensure_imported(&key).await?;
    let chapters = s.store.lock().unwrap().outline(&key)?;
    let total = chapters.last().map(|c| c.first_seq + c.count).unwrap_or(0);
    Ok(Json(Outline { chapters, total }))
}

#[derive(Serialize)]
struct SentenceView {
    seq: i64,
    text: String,
    speak: bool,
    lang: Lang,
    br: bool,
    /// Japanese text split into `[text, reading]` parts, with a kana reading
    /// over kanji (empty elsewhere).
    #[serde(skip_serializing_if = "Option::is_none")]
    ruby: Option<Vec<auris_core::furigana::Part>>,
    /// Japanese words that can be tapped to look up, with their dictionary forms.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    words: Vec<auris_core::furigana::Word>,
}

#[derive(Serialize)]
struct ParaView {
    kind: BlockKind,
    sentences: Vec<SentenceView>,
}

#[derive(Serialize)]
struct ChapterView {
    idx: i64,
    paras: Vec<ParaView>,
}

async fn chapter(State(s): S, Path((lib, id, idx)): Path<(String, i64, i64)>) -> ApiResult<ChapterView> {
    let segments = s.store.lock().unwrap().chapter(&BookKey::new(lib, id), idx)?;
    if segments.is_empty() {
        return Err(ApiError::not_found("chapter not found"));
    }
    Ok(Json(chapter_view(idx, segments)))
}

/// A chapter as the player shows it; also what is published to the cloud.
fn chapter_view(idx: i64, segments: Vec<auris_core::store::Segment>) -> ChapterView {
    let japanese = japanese_chapter(&segments);
    let mut paras: Vec<ParaView> = Vec::new();
    let mut last_para = -1;
    for seg in segments {
        if seg.para != last_para {
            paras.push(ParaView { kind: seg.kind, sentences: Vec::new() });
            last_para = seg.para;
        }
        let is_ja = seg.lang == Lang::Ja || (seg.lang == Lang::Zh && japanese);
        paras.last_mut().unwrap().sentences.push(SentenceView {
            seq: seg.seq,
            speak: !seg.tts.is_empty(),
            ruby: if is_ja { auris_core::furigana::annotate(&seg.raw) } else { None },
            words: if is_ja { auris_core::furigana::words(&seg.raw) } else { Vec::new() },
            text: seg.raw,
            lang: seg.lang,
            br: seg.line_end,
        });
    }
    ChapterView { idx, paras }
}

/// A line of only kanji reads as Chinese on its own; in a mostly Japanese
/// chapter it is Japanese too.
pub(crate) fn japanese_chapter(segments: &[auris_core::store::Segment]) -> bool {
    let ja = segments.iter().filter(|g| g.lang == Lang::Ja).count();
    ja > 0 && ja * 2 >= segments.iter().filter(|g| matches!(g.lang, Lang::Ja | Lang::Zh)).count()
}

#[derive(Serialize)]
struct ClipView {
    seq: i64,
    url: String,
    voice: String,
    /// The narrator's pre-generated audio rather than the fast voice.
    narrated: bool,
    /// When each word is spoken, placed in the sentence's text; empty when the
    /// voice does not report it (the player then estimates).
    words: Vec<auris_core::tts::WordSpan>,
}

async fn tts_clip(State(s): S, Path((lib, id, seq)): Path<(String, i64, i64)>) -> ApiResult<ClipView> {
    let (seg, lang, settings, spoken) = {
        let store = s.store.lock().unwrap();
        let book = BookKey::new(lib, id);
        let seg = store.segment(&book, seq)?.ok_or_else(|| ApiError::not_found("sentence not found"))?;
        // A kanji-heavy line of a Japanese book (清浄な蒲団。) is tagged Chinese; it is read in Japanese.
        let lang = if seg.lang == Lang::Zh && japanese_chapter(&store.chapter(&book, seg.chapter)?) { Lang::Ja } else { seg.lang };
        let spoken = store.apply_overrides(&seg.tts)?;
        (seg, lang, store.settings()?, spoken)
    };
    if spoken.trim().is_empty() {
        return Err(ApiError::unprocessable("nothing to speak"));
    }
    let url = |c: &auris_core::tts::Clip| format!("/api/audio/{}.{}", c.key, c.ext);
    if settings.narrated {
        let narrator = s.tts.narrator();
        if let Some(clip) = s.tts.cached(&spoken, &narrator) {
            return Ok(Json(ClipView { seq, url: url(&clip), voice: narrator, narrated: true, words: Vec::new() }));
        }
    }
    let voice = s.voice_for(lang, &settings);
    let clip = s.tts.clip(&spoken, &voice).await?;
    let words = s.tts.words(&clip).map(|w| auris_core::tts::align_words(&seg.raw, &w)).unwrap_or_default();
    Ok(Json(ClipView { seq, url: url(&clip), voice, narrated: false, words }))
}

async fn audio(State(s): S, Path(file): Path<String>) -> Result<Response, ApiError> {
    let path = s.tts.audio_path(&file).ok_or_else(|| ApiError::not_found("no such clip"))?;
    let mime = if file.ends_with(".mp3") { "audio/mpeg" } else { "audio/wav" };
    let bytes = tokio::fs::read(path).await?;
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], bytes)
        .into_response())
}

async fn get_progress(State(s): S, Path(p): KeyPath) -> ApiResult<Option<Progress>> {
    Ok(Json(s.store.lock().unwrap().progress(&key(p))?))
}

#[derive(Deserialize)]
struct ProgressBody {
    seq: i64,
}

async fn put_progress(State(s): S, Path(p): KeyPath, Json(body): Json<ProgressBody>) -> Result<StatusCode, ApiError> {
    s.store.lock().unwrap().set_progress(&key(p), body.seq)?;
    s.sync_wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ListenedBody {
    /// The listener's calendar day, `YYYY-MM-DD`: the browser knows its time zone.
    day: String,
    seconds: i64,
}

async fn add_listened(State(s): S, Path(p): KeyPath, Json(body): Json<ListenedBody>) -> Result<StatusCode, ApiError> {
    let day_ok = body.day.len() == 10
        && body.day.char_indices().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() });
    if !day_ok {
        return Err(ApiError::unprocessable("day must be YYYY-MM-DD"));
    }
    if !(1..=3600).contains(&body.seconds) {
        return Err(ApiError::unprocessable("seconds must be between 1 and 3600"));
    }
    s.store.lock().unwrap().add_listening(&body.day, &key(p), body.seconds)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct ListeningView {
    days: Vec<auris_core::store::ListenDay>,
    goal_minutes: i64,
    /// Books listened to the last sentence.
    finished: usize,
}

async fn listening(State(s): S) -> ApiResult<ListeningView> {
    let store = s.store.lock().unwrap();
    let finished = store.all_progress()?.iter().filter(|p| p.total > 0 && p.seq + 1 >= p.total).count();
    Ok(Json(ListeningView { days: store.listening_days()?, goal_minutes: store.listening_goal()?, finished }))
}

#[derive(Deserialize)]
struct GoalBody {
    minutes: i64,
}

async fn put_listening_goal(State(s): S, Json(body): Json<GoalBody>) -> Result<StatusCode, ApiError> {
    if !(5..=600).contains(&body.minutes) {
        return Err(ApiError::unprocessable("minutes must be between 5 and 600"));
    }
    s.store.lock().unwrap().set_listening_goal(body.minutes)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RateBody {
    /// null goes back to the rate in the settings.
    rate: Option<f64>,
}

async fn put_book_rate(State(s): S, Path(p): KeyPath, Json(body): Json<RateBody>) -> Result<StatusCode, ApiError> {
    if body.rate.is_some_and(|r| !(0.25..=4.0).contains(&r)) {
        return Err(ApiError::unprocessable("rate must be between 0.25 and 4"));
    }
    s.store.lock().unwrap().set_book_rate(&key(p), body.rate)?;
    s.sync_wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct PregenView {
    /// In the narrator's queue.
    queued: bool,
    done_at: Option<String>,
    /// Sentences narrated so far, of `total`.
    done: usize,
    total: usize,
    /// This book is the one being narrated right now.
    active: bool,
    online: Option<bool>,
    error: Option<String>,
    /// Rough time left for this book at the current pace.
    eta_secs: Option<f64>,
    voice: String,
    /// The Lark engine; empty for Lark's default.
    engine: String,
    style: String,
}

async fn pregen_view(s: &Arc<AppState>, key: &BookKey) -> Result<PregenView, ApiError> {
    let st = s.clone();
    let k = key.clone();
    let (entry, done, total) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let (entry, sentences) = {
            let store = st.store.lock().unwrap();
            (store.pregen(&k)?, store.speakable(&k)?)
        };
        let voice = st.tts.narrator();
        let done = sentences.iter().filter(|(_, t)| st.tts.cached(t, &voice).is_some()).count();
        Ok((entry, done, sentences.len()))
    })
    .await??;
    let status = s.narrator.lock().unwrap().clone();
    let eta_secs = status.secs_per_sentence.filter(|_| entry.is_some()).map(|per| per * (total - done) as f64);
    Ok(PregenView {
        queued: entry.is_some(),
        done_at: entry.and_then(|e| e.done_at),
        done,
        total,
        active: status.book.as_ref() == Some(key),
        online: status.online,
        error: status.error,
        eta_secs,
        voice: s.tts.narrator(),
        engine: s.tts.narrator_engine().to_string(),
        style: s.tts.narrator_style().to_string(),
    })
}

/// A book in the narrator's queue.
#[derive(Serialize)]
struct QueuedBook {
    key: BookKey,
    title: String,
    authors: Vec<String>,
    has_cover: bool,
    /// Sentences narrated so far, of `total`.
    done: usize,
    total: usize,
    done_at: Option<String>,
    active: bool,
}

#[derive(Serialize)]
struct PregenQueue {
    /// In the order the narrator takes them, finished books last.
    books: Vec<QueuedBook>,
    online: Option<bool>,
    error: Option<String>,
    /// Rough time left for the whole queue at the current pace.
    eta_secs: Option<f64>,
    voice: String,
    engine: String,
}

/// The whole queue, for its page.
async fn pregen_queue(State(s): S) -> ApiResult<PregenQueue> {
    let status = s.narrator.lock().unwrap().clone();
    let st = s.clone();
    let active = status.book.clone();
    let mut books = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<QueuedBook>> {
        let voice = st.tts.narrator();
        let library = st.books()?;
        let queue = st.store.lock().unwrap().pregen_queue()?;
        let mut out = Vec::with_capacity(queue.len());
        for p in queue {
            let sentences = st.store.lock().unwrap().speakable(&p.book)?;
            let done = sentences.iter().filter(|(_, t)| st.tts.cached(t, &voice).is_some()).count();
            let book = library.iter().find(|b| b.key() == p.book);
            out.push(QueuedBook {
                title: book.map_or_else(|| p.book.to_string(), |b| b.title.clone()),
                authors: book.map(|b| b.authors.clone()).unwrap_or_default(),
                has_cover: book.is_some_and(|b| b.has_cover),
                done,
                total: sentences.len(),
                done_at: p.done_at,
                active: active.as_ref() == Some(&p.book),
                key: p.book,
            });
        }
        Ok(out)
    })
    .await??;
    books.sort_by_key(|b| b.done_at.is_some());
    let left: usize = books.iter().filter(|b| b.done_at.is_none()).map(|b| b.total - b.done).sum();
    Ok(Json(PregenQueue {
        books,
        online: status.online,
        error: status.error,
        eta_secs: status.secs_per_sentence.map(|per| per * left as f64),
        voice: s.tts.narrator(),
        engine: s.tts.narrator_engine().to_string(),
    }))
}

async fn get_pregen(State(s): S, Path(p): KeyPath) -> ApiResult<PregenView> {
    Ok(Json(pregen_view(&s, &key(p)).await?))
}

/// Queues the whole book for the narrator (importing it first if need be).
async fn put_pregen(State(s): S, Path(p): KeyPath) -> ApiResult<PregenView> {
    let key = key(p);
    s.ensure_imported(&key).await?;
    {
        let store = s.store.lock().unwrap();
        store.add_pregen(&key)?;
        // Asking again re-checks a finished book, e.g. after the text changed.
        store.set_pregen_done(&key, false)?;
    }
    s.pregen_wake.notify_one();
    Ok(Json(pregen_view(&s, &key).await?))
}

/// Stops narrating the book; what was generated stays in the cache.
async fn delete_pregen(State(s): S, Path(p): KeyPath) -> ApiResult<PregenView> {
    let key = key(p);
    s.store.lock().unwrap().remove_pregen(&key)?;
    s.pregen_wake.notify_one();
    Ok(Json(pregen_view(&s, &key).await?))
}

#[derive(Serialize)]
struct SettingsView {
    settings: Settings,
    voices: Vec<Voice>,
    defaults: HashMap<Lang, String>,
    /// Whether a translation engine is configured.
    translate: bool,
}

async fn get_settings(State(s): S) -> ApiResult<SettingsView> {
    let settings = s.store.lock().unwrap().settings()?;
    let defaults = [Lang::Zh, Lang::En, Lang::Ja].into_iter().map(|l| (l, s.tts.default_voice(l))).collect();
    Ok(Json(SettingsView { settings, voices: s.tts.voices().await, defaults, translate: s.translator.read().unwrap().is_some() }))
}

async fn put_settings(State(s): S, Json(settings): Json<Settings>) -> Result<StatusCode, ApiError> {
    if !(0.25..=4.0).contains(&settings.rate) {
        return Err(ApiError::unprocessable("rate must be between 0.25 and 4"));
    }
    s.store.lock().unwrap().set_settings(&settings)?;
    s.sync_wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

async fn list_notes(State(s): S, Path(p): KeyPath) -> ApiResult<Vec<Note>> {
    Ok(Json(s.store.lock().unwrap().notes(&key(p))?))
}

#[derive(Deserialize)]
struct NewNote {
    seq: i64,
    quote: String,
    #[serde(default)]
    note: String,
}

async fn add_note(State(s): S, Path(p): KeyPath, Json(body): Json<NewNote>) -> ApiResult<Note> {
    let key = key(p);
    let quote = body.quote.trim();
    if quote.is_empty() {
        return Err(ApiError::unprocessable("quote is empty"));
    }
    let store = s.store.lock().unwrap();
    if store.segment(&key, body.seq)?.is_none() {
        return Err(ApiError::not_found("sentence not found"));
    }
    let note = store.add_note(&key, body.seq, quote, body.note.trim())?;
    s.sync_wake.notify_one();
    Ok(Json(note))
}

#[derive(Deserialize)]
struct NoteEdit {
    note: String,
}

async fn update_note(State(s): S, Path(id): Path<i64>, Json(body): Json<NoteEdit>) -> Result<StatusCode, ApiError> {
    if s.store.lock().unwrap().update_note(id, body.note.trim())? {
        s.sync_wake.notify_one();
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("note not found"))
    }
}

async fn delete_note(State(s): S, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    if s.store.lock().unwrap().delete_note(id)? {
        s.sync_wake.notify_one();
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("note not found"))
    }
}

#[derive(Deserialize)]
struct TranslateBody {
    text: String,
    /// The surrounding passage, used only to pick the right sense.
    #[serde(default)]
    context: String,
    book: Option<BookKey>,
    seq: Option<i64>,
}

#[derive(Serialize)]
struct TranslateView {
    #[serde(flatten)]
    result: Translation,
    source: Lang,
    target: Lang,
    cached: bool,
}

const TRANSLATE_MAX_CHARS: usize = 2000;

async fn translate_text(State(s): S, Json(body): Json<TranslateBody>) -> ApiResult<TranslateView> {
    let translator = s
        .translator
        .read()
        .unwrap()
        .clone()
        .ok_or_else(|| ApiError::unprocessable("未配置翻译引擎（在设置里填写 Gemini 或 OpenAI 兼容 API）"))?;
    let text = body.text.trim();
    if text.is_empty() {
        return Err(ApiError::unprocessable("没有要翻译的文字"));
    }
    if text.chars().count() > TRANSLATE_MAX_CHARS {
        return Err(ApiError::unprocessable("选中的文字太长了"));
    }
    let context: String = body.context.chars().take(TRANSLATE_MAX_CHARS).collect();
    let source = auris_core::clean::detect_lang(text).unwrap_or(Lang::Zh);
    let target = translate::target_for(source);
    let key = translate::cache_key(translator.model(), text, &context, target);

    if let Some(json) = s.store.lock().unwrap().translation(&key)? {
        if let Ok(result) = serde_json::from_str::<Translation>(&json) {
            return Ok(Json(TranslateView { result, source, target, cached: true }));
        }
    }
    let result = translator.translate(text, &context, source, target).await.map_err(|e| {
        tracing::warn!("translate failed: {e:#}");
        ApiError(StatusCode::BAD_GATEWAY, format!("翻译失败：{e:#}"))
    })?;
    s.store.lock().unwrap().save_translation(&key, body.book.as_ref(), body.seq, text, &serde_json::to_string(&result)?)?;
    Ok(Json(TranslateView { result, source, target, cached: false }))
}

#[derive(Deserialize)]
struct UploadQuery {
    #[serde(default)]
    name: String,
}

/// Uploads an EPUB file directly into `%APPDATA%/auris/books/` (no Calibre required).
async fn upload_epub(State(s): S, Query(q): Query<UploadQuery>, bytes: Bytes) -> ApiResult<BookView> {
    if bytes.is_empty() {
        return Err(ApiError::unprocessable("文件内容为空"));
    }
    let raw_name = q.name.trim();
    let stem = std::path::Path::new(raw_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("book")
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
        .collect::<String>();
    let stem = stem.trim().trim_matches('.');
    let stem = if stem.is_empty() { "book" } else { stem };

    let books_dir = local_books_dir(&s.cfg.data_dir);
    tokio::fs::create_dir_all(&books_dir).await?;

    let tmp_path = books_dir.join(format!(".upload-{}.epub.tmp", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()));
    tokio::fs::write(&tmp_path, &bytes).await?;

    let check_path = tmp_path.clone();
    let meta = tokio::task::spawn_blocking(move || auris_core::epub::read_metadata(&check_path)).await?;
    if let Err(e) = meta {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(ApiError::unprocessable(format!("不是有效的 EPUB 文件：{e:#}")));
    }

    let mut dest = books_dir.join(format!("{stem}.epub"));
    if dest.exists() {
        for n in 2..1000 {
            let candidate = books_dir.join(format!("{stem}-{n}.epub"));
            if !candidate.exists() {
                dest = candidate;
                break;
            }
        }
    }
    tokio::fs::rename(&tmp_path, &dest).await?;

    let file_name = dest.file_name().unwrap().to_string_lossy().into_owned();
    let cfgs = Config::from_env()?.libraries;
    s.set_libraries(&cfgs);
    let books = s.books()?;
    let book = books
        .iter()
        .find(|b| b.lib == "local" && b.path == file_name)
        .cloned()
        .ok_or_else(|| ApiError::not_found("uploaded book not found"))?;
    Ok(Json(BookView::new(book, None)))
}

async fn export_book_notes(State(s): S, Path(p): KeyPath) -> Result<Response, ApiError> {
    let key = key(p);
    let book = s.book(&key)?;
    let notes = s.store.lock().unwrap().notes(&key)?;
    let mut md = String::new();
    md.push_str("---\n");
    md.push_str(&format!("title: \"{}\"\n", book.title.replace('"', "\\\"")));
    if !book.authors.is_empty() {
        md.push_str(&format!("author: \"{}\"\n", book.authors.join(", ").replace('"', "\\\"")));
    }
    md.push_str("source: Auris\n---\n\n");
    md.push_str(&format!("# {}\n\n", book.title));
    if !book.authors.is_empty() {
        md.push_str(&format!("*{}*\n\n", book.authors.join(" · ")));
    }
    for n in notes {
        md.push_str(&format!("> {}\n\n", n.quote.replace('\n', "\n> ")));
        if !n.note.trim().is_empty() {
            md.push_str(&format!("{}\n\n", n.note.trim()));
        }
        md.push_str(&format!("*— {}*\n\n---\n\n", n.created_at.chars().take(10).collect::<String>()));
    }
    Ok(([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], md).into_response())
}

async fn list_vocab(State(s): S) -> ApiResult<Vec<VocabEntry>> {
    Ok(Json(s.store.lock().unwrap().list_vocab()?))
}

#[derive(Deserialize)]
struct NewVocab {
    term: String,
    #[serde(default)]
    lemma: String,
    #[serde(default = "default_en")]
    language: String,
    #[serde(default)]
    reading: String,
    #[serde(default)]
    meaning: String,
    #[serde(default)]
    context: String,
    book: Option<BookKey>,
    #[serde(default)]
    book_title: String,
    #[serde(default)]
    seq: i64,
}

fn default_en() -> String {
    "en".into()
}

async fn add_vocab(State(s): S, Json(b): Json<NewVocab>) -> ApiResult<VocabEntry> {
    let term = b.term.trim();
    if term.is_empty() {
        return Err(ApiError::unprocessable("词条不能为空"));
    }
    let book_title = if !b.book_title.trim().is_empty() {
        b.book_title.trim().to_string()
    } else if let Some(ref bk) = b.book {
        s.book(bk).map(|bk| bk.title).unwrap_or_default()
    } else {
        String::new()
    };
    let entry = s.store.lock().unwrap().upsert_vocab(
        term,
        b.lemma.trim(),
        b.language.trim(),
        b.reading.trim(),
        b.meaning.trim(),
        b.context.trim(),
        b.book.as_ref(),
        &book_title,
        b.seq,
    )?;
    Ok(Json(entry))
}

async fn delete_vocab(State(s): S, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    if s.store.lock().unwrap().delete_vocab(id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("vocab entry not found"))
    }
}

#[derive(Deserialize)]
struct VocabExportQuery {
    #[serde(default = "default_anki")]
    format: String,
}

fn default_anki() -> String {
    "anki".into()
}

/// Exports the local vocabulary book as Anki-ready TSV, CSV, or Markdown.
async fn export_vocab(State(s): S, Query(q): Query<VocabExportQuery>) -> Result<Response, ApiError> {
    let entries = s.store.lock().unwrap().list_vocab()?;
    let clean_tsv = |v: &str| v.replace('\t', " ").replace('\r', "").replace('\n', "<br>");
    let clean_csv = |v: &str| format!("\"{}\"", v.replace('"', "\"\""));
    match q.format.as_str() {
        "md" | "markdown" => {
            let mut out = String::from("# Auris 生词本\n\n| 单词 | 音标/读音 | 释义 | 原句 | 来源 |\n|---|---|---|---|---|\n");
            for e in entries {
                let esc = |v: &str| v.replace('|', "\\|").replace('\n', " ");
                out.push_str(&format!(
                    "| **{}** | {} | {} | {} | {} |\n",
                    esc(&e.term),
                    esc(&e.reading),
                    esc(&e.meaning),
                    esc(&e.context),
                    esc(&e.book_title)
                ));
            }
            Ok(([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], out).into_response())
        }
        "csv" => {
            let mut out = String::from("term,lemma,language,reading,meaning,context,book_title\n");
            for e in entries {
                out.push_str(&format!(
                    "{},{},{},{},{},{},{}\n",
                    clean_csv(&e.term),
                    clean_csv(&e.lemma),
                    clean_csv(&e.language),
                    clean_csv(&e.reading),
                    clean_csv(&e.meaning),
                    clean_csv(&e.context),
                    clean_csv(&e.book_title)
                ));
            }
            Ok(([(header::CONTENT_TYPE, "text/csv; charset=utf-8")], out).into_response())
        }
        _ => {
            // Anki tab-separated format: Front (Word + Reading), Back (Meaning + Context + Source)
            let mut out = String::from("#separator:tab\n#html:true\n#columns:Front\tBack\tTags\n");
            for e in entries {
                let front = if e.reading.is_empty() {
                    clean_tsv(&e.term)
                } else {
                    format!("{} <small>{}</small>", clean_tsv(&e.term), clean_tsv(&e.reading))
                };
                let mut back = clean_tsv(&e.meaning);
                if !e.context.is_empty() {
                    back.push_str(&format!("<br><br><i>{}</i>", clean_tsv(&e.context)));
                }
                if !e.book_title.is_empty() {
                    back.push_str(&format!("<br><small>— {}</small>", clean_tsv(&e.book_title)));
                }
                let tag = format!("auris {}", e.language);
                out.push_str(&format!("{front}\t{back}\t{tag}\n"));
            }
            Ok(([(header::CONTENT_TYPE, "text/tab-separated-values; charset=utf-8")], out).into_response())
        }
    }
}

async fn list_overrides(State(s): S) -> ApiResult<Vec<PronunciationOverride>> {
    Ok(Json(s.store.lock().unwrap().list_overrides()?))
}

#[derive(Deserialize)]
struct NewOverride {
    pattern: String,
    replacement: String,
}

async fn add_override(State(s): S, Json(b): Json<NewOverride>) -> ApiResult<PronunciationOverride> {
    let pattern = b.pattern.trim();
    let replacement = b.replacement.trim();
    if pattern.is_empty() || replacement.is_empty() {
        return Err(ApiError::unprocessable("原文和读音替换都不能为空"));
    }
    Ok(Json(s.store.lock().unwrap().upsert_override(pattern, replacement)?))
}

async fn delete_override(State(s): S, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    if s.store.lock().unwrap().delete_override(id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("override not found"))
    }
}

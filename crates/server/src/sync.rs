//! Syncing with Auris Cloud (docs/sync-design.md): this device publishes the
//! books on the cloud shelf, pushes what changed here and pulls what changed
//! elsewhere. It runs in the background while the cloud is set up, every half
//! minute and soon after a change here; being offline only delays it.

use std::collections::HashMap;
use std::io::Write as _;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use auris_core::calibre::{Book, BookKey};
use auris_core::config::{self, CloudConfig};
use auris_core::store::{Dirty, DirtyMark, RemoteNote, Settings, Store, text_rev, timestamp};
use auris_proto::{BookMeta, Change, Changes, Login, LoginReply, PublishBook, PublishChapter, PublishSegment, Push, ShelfEntry};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::{ApiError, ApiResult, AppState, KeyPath, S, key};

const PERIOD: Duration = Duration::from_secs(30);
/// After a change here, wait this long for more before pushing: the player
/// saves the position at every sentence.
const SETTLE: Duration = Duration::from_secs(5);
const PULL_PAGE: usize = 500;

#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncStatus {
    /// When the last full round (publish, push, pull) succeeded.
    pub last_ok: Option<String>,
    pub error: Option<String>,
    /// Books on the cloud shelf, as of the last round.
    pub books: usize,
}

pub async fn run(s: Arc<AppState>) {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build().expect("http client");
    loop {
        let cloud = s.cloud.read().unwrap().clone();
        if let Some(cloud) = cloud {
            let result = Round { s: &s, http: &http, cloud: &cloud }.run().await;
            let mut status = s.sync_status.lock().unwrap();
            match result {
                Ok(books) => {
                    *status = SyncStatus { last_ok: Some(timestamp()), error: None, books };
                }
                Err(e) => {
                    tracing::warn!("sync: {e:#}");
                    status.error = Some(format!("{e:#}"));
                }
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(PERIOD) => {}
            _ = s.sync_wake.notified() => tokio::time::sleep(SETTLE).await,
        }
    }
}

pub(crate) struct Round<'a> {
    pub(crate) s: &'a Arc<AppState>,
    pub(crate) http: &'a reqwest::Client,
    pub(crate) cloud: &'a CloudConfig,
}

/// The books on this device that the cloud knows about, by uid and by key.
pub(crate) struct Books {
    by_uid: HashMap<String, Book>,
    pub(crate) uid_of: HashMap<BookKey, String>,
}

impl Books {
    pub(crate) fn new(books: &[Book]) -> Self {
        let mut by_uid = HashMap::new();
        let mut uid_of = HashMap::new();
        for b in books.iter().filter(|b| !b.uuid.is_empty()) {
            by_uid.insert(b.uuid.clone(), b.clone());
            uid_of.insert(b.key(), b.uuid.clone());
        }
        Self { by_uid, uid_of }
    }
}

impl Round<'_> {
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}/api{path}", self.cloud.url.trim_end_matches('/'))
    }

    pub(crate) async fn send(&self, req: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let res = req.bearer_auth(&self.cloud.token).send().await.context("Auris Cloud 连不上")?;
        if res.status() == reqwest::StatusCode::UNAUTHORIZED {
            bail!("Auris Cloud 不认这台设备了（可能已被注销），请在设置里重新登录");
        }
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            bail!("Auris Cloud: {status} {body}");
        }
        Ok(res)
    }

    /// One round; returns how many books are on the cloud shelf.
    async fn run(&self) -> Result<usize> {
        let books = Books::new(&self.s.books()?);
        let shelf = self.publish(&books).await?;
        self.push(&books).await?;
        self.pull(&books).await?;
        Ok(shelf)
    }

    /// Publishes the books that belong on the cloud shelf and changed since:
    /// those put there by hand, those with a reading position and those queued
    /// for the narrator.
    async fn publish(&self, books: &Books) -> Result<usize> {
        let shelf: Vec<ShelfEntry> = self.send(self.http.get(self.url("/sync/books"))).await?.json().await?;
        let shelf: HashMap<String, ShelfEntry> = shelf.into_iter().map(|e| (e.uid.clone(), e)).collect();
        let wanted: Vec<BookKey> = {
            let store = self.s.store.lock().unwrap();
            let mut keys: Vec<BookKey> = store.sync_books()?.into_iter().filter(|(_, _, w)| *w).map(|(k, _, _)| k).collect();
            keys.extend(store.all_progress()?.into_iter().map(|p| p.book));
            keys.extend(store.pregen_queue()?.into_iter().map(|p| p.book));
            keys.sort_by(|a, b| (&a.lib, a.id).cmp(&(&b.lib, b.id)));
            keys.dedup();
            keys
        };
        let mut count = shelf.len();
        for key in wanted {
            let Some(uid) = books.uid_of.get(&key) else { continue };
            if let Err(e) = self.s.ensure_imported(&key).await {
                tracing::debug!("sync: {key} not published: {}", e.1);
                continue;
            }
            let book = &books.by_uid[uid];
            let (book_json, rev) = {
                let st = self.s.clone();
                let (k, b) = (key.clone(), book.clone());
                tokio::task::spawn_blocking(move || publish_body(&st, &k, &b)).await??
            };
            let there = shelf.get(uid);
            if there.is_none_or(|e| e.rev != rev) {
                let started = std::time::Instant::now();
                self.send(
                    self.http
                        .put(self.url(&format!("/sync/books/{uid}")))
                        .header(reqwest::header::CONTENT_TYPE, "application/json")
                        .header(reqwest::header::CONTENT_ENCODING, "gzip")
                        .body(book_json),
                )
                .await?;
                tracing::info!("sync: published {} ({key}) in {:?}", book.title, started.elapsed());
                if there.is_none() {
                    count += 1;
                }
            }
            if there.is_none_or(|e| !e.has_cover) {
                let cover = self.s.library(&key.lib).ok().and_then(|l| l.cover_path(book));
                if let Some(path) = cover {
                    let bytes = tokio::fs::read(path).await?;
                    self.send(self.http.put(self.url(&format!("/sync/books/{uid}/cover"))).body(bytes)).await?;
                }
            }
            self.s.store.lock().unwrap().set_published_rev(&key, &rev)?;
        }
        Ok(count)
    }

    /// Sends the current state of everything marked changed here.
    async fn push(&self, books: &Books) -> Result<()> {
        let (marks, changes) = {
            let store = self.s.store.lock().unwrap();
            let marks = store.dirty()?;
            let mut changes = Vec::new();
            let mut sent = Vec::new();
            for m in marks {
                match change_for(&store, books, &m)? {
                    Outgoing::Send(c) => {
                        changes.push(c);
                        sent.push(m);
                    }
                    Outgoing::Drop => store.clear_dirty(&m)?,
                    Outgoing::Wait => {}
                }
            }
            (sent, changes)
        };
        if changes.is_empty() {
            return Ok(());
        }
        self.send(self.http.post(self.url("/sync/push")).json(&Push { changes })).await?;
        let store = self.s.store.lock().unwrap();
        for m in &marks {
            store.clear_dirty(m)?;
        }
        Ok(())
    }

    /// Applies what changed elsewhere since the last pull.
    async fn pull(&self, books: &Books) -> Result<()> {
        let mut cursor: i64 = self.s.store.lock().unwrap().sync_value("cursor")?.and_then(|c| c.parse().ok()).unwrap_or(0);
        loop {
            let page: Changes = self
                .send(self.http.get(self.url("/sync/changes")).query(&[("since", cursor.to_string()), ("limit", PULL_PAGE.to_string())]))
                .await?
                .json()
                .await?;
            {
                let store = self.s.store.lock().unwrap();
                for change in &page.changes {
                    apply(&store, books, change)?;
                }
                store.set_sync_value("cursor", &page.cursor.to_string())?;
            }
            cursor = page.cursor;
            if !page.more {
                return Ok(());
            }
        }
    }
}

/// The book as published (gzipped JSON) and its rev.
fn publish_body(s: &AppState, key: &BookKey, book: &Book) -> Result<(Vec<u8>, String)> {
    let (segments, outline) = {
        let store = s.store.lock().unwrap();
        (store.segments(key)?, store.outline(key)?)
    };
    let rev = text_rev(&segments);
    let description = s.library(&key.lib).ok().and_then(|l| l.description(key.id).ok()).unwrap_or_default();
    let mut chapters = Vec::with_capacity(outline.len());
    let mut published = Vec::with_capacity(segments.len());
    let mut by_chapter: HashMap<i64, Vec<auris_core::store::Segment>> = HashMap::new();
    for seg in &segments {
        by_chapter.entry(seg.chapter).or_default().push(seg.clone());
    }
    for ch in &outline {
        let segs = by_chapter.remove(&ch.idx).unwrap_or_default();
        let japanese = crate::japanese_chapter(&segs);
        for seg in &segs {
            let lang = if seg.lang == auris_core::clean::Lang::Zh && japanese { auris_core::clean::Lang::Ja } else { seg.lang };
            published.push(PublishSegment {
                seq: seg.seq,
                chapter: seg.chapter,
                raw: seg.raw.clone(),
                tts: seg.tts.clone(),
                lang: lang.code().into(),
            });
        }
        chapters.push(PublishChapter {
            idx: ch.idx,
            title: ch.title.clone(),
            first_seq: ch.first_seq,
            count: ch.count,
            level: ch.level,
            view: serde_json::to_value(crate::chapter_view(ch.idx, segs))?,
        });
    }
    let body = PublishBook {
        uid: book.uuid.clone(),
        rev: rev.clone(),
        meta: BookMeta {
            title: book.title.clone(),
            authors: book.authors.clone(),
            languages: book.languages.clone(),
            tags: book.tags.clone(),
            series: book.series.clone(),
            series_index: book.series_index,
            added: book.added.clone(),
            description,
        },
        chapters,
        segments: published,
    };
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    serde_json::to_writer(&mut gz, &body)?;
    gz.flush()?;
    Ok((gz.finish()?, rev))
}

/// What becomes of a mark when pushing.
enum Outgoing {
    Send(Change),
    /// Nothing the cloud can use (a book without a uid, a position since removed).
    Drop,
    /// The book is not on the cloud shelf yet: keep the mark for a later round.
    Wait,
}

fn change_for(store: &Store, books: &Books, m: &DirtyMark) -> Result<Outgoing> {
    if m.kind == Dirty::Settings {
        let value = serde_json::to_value(store.settings()?)?;
        return Ok(Outgoing::Send(Change::Setting { key: "settings".into(), value, at: m.at.clone() }));
    }
    let Some(uid) = books.uid_of.get(&m.book) else { return Ok(Outgoing::Drop) };
    let rev = published_rev(store, &m.book)?;
    if rev.is_empty() {
        return Ok(Outgoing::Wait);
    }
    Ok(Outgoing::Send(match m.kind {
        Dirty::Progress => {
            let Some((seq, at)) = store.raw_progress(&m.book)? else { return Ok(Outgoing::Drop) };
            let anchor = store.segment(&m.book, seq)?.map(|s| s.raw).unwrap_or_default();
            Change::Progress { uid: uid.clone(), rev, seq, anchor, device: String::new(), at }
        }
        Dirty::Rate => Change::Rate { uid: uid.clone(), rate: store.book_rate(&m.book)?, at: m.at.clone() },
        Dirty::Note => match store.note_by_uid(&m.reference)? {
            Some(n) => Change::Note {
                id: m.reference.clone(),
                uid: uid.clone(),
                rev,
                seq: n.seq,
                anchor: store.segment(&m.book, n.seq)?.map(|s| s.raw).unwrap_or_default(),
                quote: n.quote,
                note: n.note,
                created_at: n.created_at,
                at: m.at.clone(),
                deleted: false,
            },
            None => Change::Note {
                id: m.reference.clone(),
                uid: uid.clone(),
                rev,
                seq: 0,
                anchor: String::new(),
                quote: String::new(),
                note: String::new(),
                created_at: m.at.clone(),
                at: m.at.clone(),
                deleted: true,
            },
        },
        Dirty::Settings => unreachable!("handled above"),
    }))
}

fn published_rev(store: &Store, book: &BookKey) -> Result<String> {
    Ok(store.sync_books()?.into_iter().find(|(k, _, _)| k == book).map(|(_, r, _)| r).unwrap_or_default())
}

/// The sentence a place from another rev of the book is at here.
fn seq_here(store: &Store, book: &BookKey, rev: &str, seq: i64, anchor: &str) -> Result<i64> {
    if rev == published_rev(store, book)? || anchor.is_empty() {
        return Ok(seq);
    }
    Ok(store.find_sentence(book, anchor, seq)?.unwrap_or(seq))
}

fn apply(store: &Store, books: &Books, change: &Change) -> Result<()> {
    let local = |uid: &str| books.by_uid.get(uid).map(Book::key);
    match change {
        Change::Progress { uid, rev, seq, anchor, at, .. } => {
            if let Some(key) = local(uid) {
                let seq = seq_here(store, &key, rev, *seq, anchor)?;
                store.apply_progress(&key, seq, at)?;
            }
        }
        Change::Note { id, uid, rev, seq, anchor, quote, note, created_at, at, deleted } => {
            if let Some(key) = local(uid) {
                let seq = seq_here(store, &key, rev, *seq, anchor)?;
                let remote = RemoteNote {
                    seq,
                    quote: quote.clone(),
                    note: note.clone(),
                    created_at: created_at.clone(),
                    at: at.clone(),
                    deleted: *deleted,
                };
                store.apply_note(&key, id, &remote)?;
            }
        }
        Change::Rate { uid, rate, at } => {
            if let Some(key) = local(uid) {
                store.apply_book_rate(&key, *rate, at)?;
            }
        }
        Change::Setting { key, value, at } if key == "settings" => {
            if let Ok(settings) = serde_json::from_value::<Settings>(value.clone()) {
                store.apply_settings(&settings, at)?;
            }
        }
        Change::Setting { .. } | Change::Book { .. } => {}
    }
    Ok(())
}

// --- The settings page's API ---

#[derive(Serialize)]
pub struct StatusView {
    /// The cloud's address, when logged in.
    url: Option<String>,
    /// Who this device is logged in as.
    user: Option<String>,
    /// Where the cloud is unless changed, for the login form.
    default_url: &'static str,
    #[serde(flatten)]
    status: SyncStatus,
    /// Changes here not yet pushed.
    pending: usize,
    /// The narrator's audio on its way up.
    clips: crate::narration::ClipStatus,
}

pub async fn status(State(s): S) -> ApiResult<StatusView> {
    let (url, user) = match s.cloud.read().unwrap().as_ref() {
        Some(c) => (Some(c.url.clone()), Some(c.user.clone())),
        None => (None, None),
    };
    let pending = s.store.lock().unwrap().dirty()?.len();
    let clips = s.clip_status.lock().unwrap().clone();
    Ok(Json(StatusView { url, user, default_url: DEFAULT_URL, status: s.sync_status.lock().unwrap().clone(), pending, clips }))
}

/// Where Auris Cloud's API is unless the settings say otherwise.
pub const DEFAULT_URL: &str = "https://auris-api.forgotway.com";

#[derive(Deserialize)]
pub struct LoginBody {
    #[serde(default)]
    url: String,
    username: String,
    password: String,
    #[serde(default)]
    device: String,
}

/// Logs this device in to the cloud and keeps its token in `config.json`.
pub async fn login(State(s): S, Json(b): Json<LoginBody>) -> ApiResult<StatusView> {
    let url = match b.url.trim().trim_end_matches('/') {
        "" => DEFAULT_URL.to_string(),
        u => u.to_string(),
    };
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(ApiError::unprocessable("地址要以 https:// 开头"));
    }
    let device = match b.device.trim() {
        "" => "桌面版".to_string(),
        d => d.to_string(),
    };
    let res = reqwest::Client::new()
        .post(format!("{url}/api/auth/login"))
        .timeout(Duration::from_secs(20))
        .json(&Login { username: b.username.trim().to_string(), password: b.password, device })
        .send()
        .await
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("连不上 {url}：{e}")))?;
    if res.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(ApiError::unprocessable("用户名或密码不对"));
    }
    if !res.status().is_success() {
        return Err(ApiError(StatusCode::BAD_GATEWAY, format!("Auris Cloud 返回 {}", res.status())));
    }
    let reply: LoginReply = res.json().await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("不是 Auris Cloud：{e}")))?;
    let cloud = CloudConfig { url, token: reply.token, user: b.username.trim().to_string() };
    save_cloud(&s, Some(&cloud))?;
    {
        // A new cloud (or account) starts from the beginning of its history,
        // and is told everything this device has.
        let store = s.store.lock().unwrap();
        store.set_sync_value("cursor", "0")?;
        store.mark_all_dirty()?;
    }
    *s.cloud.write().unwrap() = Some(cloud);
    *s.sync_status.lock().unwrap() = SyncStatus::default();
    s.sync_wake.notify_one();
    status(State(s)).await
}

pub async fn logout(State(s): S) -> Result<StatusCode, ApiError> {
    save_cloud(&s, None)?;
    *s.cloud.write().unwrap() = None;
    *s.sync_status.lock().unwrap() = SyncStatus::default();
    Ok(StatusCode::NO_CONTENT)
}

pub async fn now(State(s): S) -> Result<StatusCode, ApiError> {
    s.sync_wake.notify_one();
    Ok(StatusCode::ACCEPTED)
}

fn save_cloud(s: &AppState, cloud: Option<&CloudConfig>) -> Result<(), ApiError> {
    let mut json = config::read_file(&s.cfg.data_dir)?;
    match cloud {
        Some(c) => json.insert("cloud".into(), serde_json::to_value(c)?),
        None => json.remove("cloud"),
    };
    config::write_file(&s.cfg.data_dir, &json)?;
    Ok(())
}

#[derive(Deserialize)]
pub struct WantedBody {
    wanted: bool,
}

/// Puts a book on the cloud shelf by hand (or stops doing so; a book with a
/// reading position stays there anyway).
pub async fn put_wanted(State(s): S, Path(p): KeyPath, Json(b): Json<WantedBody>) -> Result<StatusCode, ApiError> {
    let key = key(p);
    s.book(&key)?;
    s.store.lock().unwrap().set_cloud_wanted(&key, b.wanted)?;
    s.sync_wake.notify_one();
    Ok(StatusCode::NO_CONTENT)
}

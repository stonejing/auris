//! The settings page: `config.json`, connection checks, caches.
//!
//! Libraries and translation settings apply immediately; everything the
//! server is built around at startup (voices, network) applies after a
//! restart, and the page says so.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use auris_core::clean::Lang;
use auris_core::config::{self, Config, LibraryConfig};
use auris_core::happypath::HappyPath;
use auris_core::translate::{Gemini, OpenAiTranslator};
use auris_core::tts;
use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{ApiError, ApiResult, AppState, S};

#[derive(Serialize)]
pub struct Secret {
    configured: bool,
    /// The last characters of the key, to tell keys apart without showing them.
    hint: Option<String>,
}

fn secret(key: Option<&str>) -> Secret {
    let hint = key.filter(|k| k.chars().count() >= 8).map(|k| {
        let tail: String = k.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        format!("…{tail}")
    });
    Secret { configured: key.is_some_and(|k| !k.is_empty()), hint }
}

#[derive(Serialize)]
pub struct DirStats {
    files: usize,
    bytes: u64,
}

fn dir_stats(dir: &Path, exts: &[&str]) -> DirStats {
    let mut s = DirStats { files: 0, bytes: 0 };
    let Ok(entries) = std::fs::read_dir(dir) else { return s };
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()).is_some_and(|x| exts.contains(&x)) {
            s.files += 1;
            s.bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    s
}

#[derive(Serialize)]
pub struct LibraryView {
    id: String,
    name: String,
    path: String,
    /// `"calibre"` (has `metadata.db`) or `"folder"` (plain EPUB directory).
    kind: &'static str,
    /// Folder exists and is readable.
    ok: bool,
    books: usize,
    importable: usize,
}

#[derive(Serialize)]
pub struct ConfigView {
    libraries: Vec<LibraryView>,
    gemini: Secret,
    gemini_model: String,
    openai_translate_url: String,
    openai_translate_key: Secret,
    openai_translate_model: String,
    translate_provider: String,
    tts_api_url: String,
    tts_api_key: Secret,
    tts_api_model: String,
    tts_api_voices: String,
    tts_api_instructions: String,
    lark_url: String,
    narrator_voice: String,
    /// The Lark engine for narration; empty for Lark's default.
    narrator_engine: String,
    narrator_style: String,
    happypath: Secret,
    happypath_url: String,
    /// Lookups waiting to be resent to Happy Path.
    happypath_pending: i64,
    /// Zotero's data directory; empty when none was found.
    zotero_dir: String,
    /// `zotero.sqlite` is there.
    zotero_ok: bool,
    /// The Obsidian folder paper notes go to; empty when not set.
    obsidian_dir: String,
    lan: bool,
    port: u16,
    /// Addresses a phone on the same network can open (when `lan` is on and applied).
    lan_urls: Vec<String>,
    config_path: String,
    data_dir: String,
    cache_dir: String,
    audio: DirStats,
    translations: i64,
    /// Saved settings that only take effect after Auris restarts.
    restart_needed: bool,
    version: &'static str,
}

/// Whether anything the server was started with differs from `config.json` now.
fn differs_from_running(running: &Config, saved: &Config) -> bool {
    let lark = |c: &Config| (c.lark.url.clone(), c.lark.voice.clone(), c.lark.engine.clone(), c.lark.style.clone());
    lark(running) != lark(saved)
        || running.bind != saved.bind
        || running.port != saved.port
}

/// This machine's address on the local network (no packet is sent).
fn lan_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((Ipv4Addr::new(10, 255, 255, 255), 1)).ok()?;
    sock.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

/// The libraries as Auris runs them, with how many books each has.
fn library_views(s: &AppState, cfgs: &[LibraryConfig]) -> Vec<LibraryView> {
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    let books = s.books().unwrap_or_default();
    for b in books.iter() {
        let c = counts.entry(b.lib.as_str()).or_default();
        c.0 += 1;
        c.1 += usize::from(auris_core::import::can_import(b));
    }
    cfgs.iter()
        .map(|c| {
            let (books, importable) = counts.get(c.id.as_str()).copied().unwrap_or_default();
            let is_calibre = c.path.join("metadata.db").is_file();
            LibraryView {
                id: c.id.clone(),
                name: c.name.clone(),
                path: c.path.display().to_string(),
                kind: if is_calibre { "calibre" } else { "folder" },
                ok: is_calibre || c.path.is_dir(),
                books,
                importable,
            }
        })
        .collect()
}

fn view(s: &AppState) -> Result<ConfigView, ApiError> {
    let saved = Config::from_env()?;
    let lan = !saved.bind.is_loopback();
    let lan_urls = if !s.cfg.bind.is_loopback() {
        lan_ip().map(|ip| vec![format!("http://{ip}:{}/", s.cfg.port)]).unwrap_or_default()
    } else {
        Vec::new()
    };
    let (translations, happypath_pending) = {
        let store = s.store.lock().unwrap();
        (store.translation_count()?, store.hp_pending_count()?)
    };
    let tts_api = saved.openai_tts.as_ref();
    let openai_tr = saved.openai_translate.as_ref();
    let translate_provider = saved
        .translate_provider
        .clone()
        .unwrap_or_else(|| if saved.gemini.is_none() && openai_tr.is_some() { "openai".into() } else { "gemini".into() });
    Ok(ConfigView {
        libraries: library_views(s, &saved.libraries),
        gemini: secret(saved.gemini.as_ref().map(|g| g.key.as_str())),
        gemini_model: saved.gemini.as_ref().map(|g| g.model.clone()).unwrap_or_else(|| "gemini-3.1-flash-lite".into()),
        openai_translate_url: openai_tr.map(|c| c.url.clone()).unwrap_or_default(),
        openai_translate_key: secret(openai_tr.map(|c| c.key.as_str())),
        openai_translate_model: openai_tr.map(|c| c.model.clone()).unwrap_or_else(|| "gpt-4o-mini".into()),
        translate_provider,
        tts_api_url: tts_api.map(|c| c.url.clone()).unwrap_or_default(),
        tts_api_key: secret(tts_api.map(|c| c.key.as_str())),
        tts_api_model: tts_api.map(|c| c.model.clone()).unwrap_or_else(|| "tts-1".into()),
        tts_api_voices: tts_api
            .map(|c| c.effective_voices().join(", "))
            .unwrap_or_else(|| "alloy, nova, shimmer, echo, onyx, fable".into()),
        tts_api_instructions: tts_api.map(|c| c.instructions.clone()).unwrap_or_default(),
        lark_url: saved.lark.url.clone(),
        narrator_voice: saved.lark.voice.clone(),
        narrator_engine: saved.lark.engine.clone(),
        narrator_style: saved.lark.style.clone(),
        happypath: secret(saved.happypath.as_ref().map(|h| h.key.as_str())),
        happypath_url: saved.happypath.as_ref().map(|h| h.url.clone()).unwrap_or_default(),
        happypath_pending,
        zotero_dir: saved.zotero.as_ref().map(|d| d.display().to_string()).unwrap_or_default(),
        zotero_ok: saved.zotero.as_ref().is_some_and(|d| d.join("zotero.sqlite").is_file()),
        obsidian_dir: saved.obsidian.as_ref().map(|d| d.display().to_string()).unwrap_or_default(),
        lan,
        port: saved.port,
        lan_urls,
        config_path: config::config_path(&saved.data_dir).display().to_string(),
        data_dir: saved.data_dir.display().to_string(),
        cache_dir: saved.cache_dir.display().to_string(),
        audio: dir_stats(&saved.cache_dir.join("audio"), &["mp3", "wav"]),
        translations,
        restart_needed: differs_from_running(&s.cfg, &saved),
        version: env!("CARGO_PKG_VERSION"),
    })
}

pub async fn get_config(State(s): S) -> ApiResult<ConfigView> {
    Ok(Json(view(&s)?))
}

/// A key: a new value replaces the old one, `""` removes the whole section, absent keeps it.
#[derive(Deserialize)]
pub struct ConfigPatch {
    gemini_key: Option<String>,
    gemini_model: Option<String>,
    openai_translate_url: Option<String>,
    openai_translate_key: Option<String>,
    openai_translate_model: Option<String>,
    translate_provider: Option<String>,
    tts_api_url: Option<String>,
    tts_api_key: Option<String>,
    tts_api_model: Option<String>,
    tts_api_voices: Option<String>,
    tts_api_instructions: Option<String>,
    lark_url: Option<String>,
    narrator_voice: Option<String>,
    /// `""` goes back to Lark's default engine.
    narrator_engine: Option<String>,
    narrator_style: Option<String>,
    happypath_key: Option<String>,
    happypath_url: Option<String>,
    /// `""` goes back to the folder Zotero itself uses.
    zotero_dir: Option<String>,
    /// `""` stops writing notes to Obsidian.
    obsidian_dir: Option<String>,
    lan: Option<bool>,
    port: Option<u16>,
}

fn section<'a>(json: &'a mut Map<String, Value>, name: &str) -> &'a mut Map<String, Value> {
    let entry = json.entry(name).or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    entry.as_object_mut().unwrap()
}

/// A section that needs a key (gemini, happypath): `""` as the key drops the section.
fn set_secret_section(json: &mut Map<String, Value>, name: &str, key: Option<&str>, fields: &[(&str, Option<&String>)]) {
    if key.is_some_and(|k| k.trim().is_empty()) {
        json.remove(name);
        return;
    }
    let has_key = key.is_some() || json.get(name).and_then(|v| v.get("key")).is_some();
    if !has_key {
        return;
    }
    let sec = section(json, name);
    if let Some(k) = key {
        sec.insert("key".into(), Value::String(k.trim().into()));
    }
    for (field, value) in fields {
        if let Some(v) = value {
            sec.insert((*field).into(), Value::String(v.trim().into()));
        }
    }
}

pub async fn put_config(State(s): S, Json(p): Json<ConfigPatch>) -> ApiResult<ConfigView> {
    let data_dir = s.cfg.data_dir.clone();
    let mut json = config::read_file(&data_dir)?;

    set_secret_section(&mut json, "gemini", p.gemini_key.as_deref(), &[("model", p.gemini_model.as_ref())]);
    if let Some(provider) = p.translate_provider.as_deref() {
        if matches!(provider, "gemini" | "openai") {
            json.insert("translate_provider".into(), json!(provider));
        }
    }
    if p.openai_translate_url.is_some() || p.openai_translate_key.is_some() || p.openai_translate_model.is_some() {
        if p.openai_translate_url.as_deref().is_some_and(|u| u.trim().is_empty()) {
            json.remove("openai_translate");
        } else {
            if let Some(url) = p.openai_translate_url.as_deref().map(str::trim) {
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(ApiError::unprocessable("翻译 API 地址要以 http:// 或 https:// 开头"));
                }
            }
            let sec = section(&mut json, "openai_translate");
            if let Some(url) = &p.openai_translate_url {
                sec.insert("url".into(), Value::String(url.trim().into()));
            }
            if let Some(key) = &p.openai_translate_key {
                sec.insert("key".into(), Value::String(key.trim().into()));
            }
            if let Some(model) = &p.openai_translate_model {
                sec.insert("model".into(), Value::String(model.trim().into()));
            }
        }
    }
    if p.tts_api_url.is_some()
        || p.tts_api_key.is_some()
        || p.tts_api_model.is_some()
        || p.tts_api_voices.is_some()
        || p.tts_api_instructions.is_some()
    {
        if p.tts_api_url.as_deref().is_some_and(|u| u.trim().is_empty()) {
            json.remove("openai_tts");
        } else {
            if let Some(url) = p.tts_api_url.as_deref().map(str::trim) {
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(ApiError::unprocessable("TTS API 地址要以 http:// 或 https:// 开头"));
                }
            }
            let sec = section(&mut json, "openai_tts");
            if let Some(url) = &p.tts_api_url {
                sec.insert("url".into(), Value::String(url.trim().into()));
            }
            if let Some(key) = &p.tts_api_key {
                sec.insert("key".into(), Value::String(key.trim().into()));
            }
            if let Some(model) = &p.tts_api_model {
                sec.insert("model".into(), Value::String(model.trim().into()));
            }
            if let Some(voices) = &p.tts_api_voices {
                let parsed = tts::parse_voice_list(voices);
                sec.insert("voices".into(), serde_json::to_value(parsed)?);
            }
            if let Some(instructions) = &p.tts_api_instructions {
                sec.insert("instructions".into(), Value::String(instructions.trim().into()));
            }
        }
    }
    if let Some(url) = &p.happypath_url {
        let has_key = p.happypath_key.as_deref().is_some_and(|k| !k.trim().is_empty());
        if has_key && !(url.trim().starts_with("http://") || url.trim().starts_with("https://")) {
            return Err(ApiError::unprocessable("Happy Path 地址要以 http:// 或 https:// 开头"));
        }
    }
    if p.happypath_key.as_deref().is_some_and(|k| !k.trim().is_empty())
        && p.happypath_url.as_deref().is_none_or(|u| u.trim().is_empty())
        && json.get("happypath").and_then(|v| v.get("url")).is_none()
    {
        return Err(ApiError::unprocessable("请同时填写 Happy Path 的地址"));
    }
    set_secret_section(&mut json, "happypath", p.happypath_key.as_deref(), &[("url", p.happypath_url.as_ref())]);
    if let Some(url) = p.lark_url.as_deref().map(str::trim) {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(ApiError::unprocessable("Lark 地址要以 http:// 或 https:// 开头，默认是 http://127.0.0.1:9233"));
        }
    }
    if p.lark_url.is_some() || p.narrator_voice.is_some() || p.narrator_engine.is_some() || p.narrator_style.is_some() {
        // Older versions called this section `cosyvoice`.
        if !json.contains_key("lark") {
            if let Some(old) = json.remove("cosyvoice") {
                json.insert("lark".into(), old);
            }
        }
        let sec = section(&mut json, "lark");
        let fields = [("url", &p.lark_url), ("voice", &p.narrator_voice), ("engine", &p.narrator_engine), ("style", &p.narrator_style)];
        for (field, value) in fields {
            if let Some(v) = value {
                // The style may legitimately be empty (the voice clip's own manner), and so may the engine (Lark's default).
                sec.insert(field.into(), Value::String(v.trim().into()));
            }
        }
    }
    if let Some(lan) = p.lan {
        if lan {
            json.insert("bind".into(), json!("0.0.0.0"));
        } else {
            json.remove("bind");
        }
    }
    for (name, value) in [("zotero", &p.zotero_dir), ("obsidian", &p.obsidian_dir)] {
        match value.as_deref().map(str::trim) {
            Some("") => {
                json.remove(name);
            }
            Some(dir) => {
                json.insert(name.into(), json!(dir));
            }
            None => {}
        }
    }
    if let Some(dir) = p.zotero_dir.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        if !std::path::Path::new(dir).join("zotero.sqlite").is_file() {
            return Err(ApiError::unprocessable("这个文件夹里没有 zotero.sqlite（Zotero 的数据目录在 Zotero 的 设置 → 高级 → 文件和文件夹 里）"));
        }
    }
    if let Some(port) = p.port {
        if port < 1024 {
            return Err(ApiError::unprocessable("端口要在 1024–65535 之间"));
        }
        json.insert("port".into(), json!(port));
    }

    // Check the result parses before replacing the file.
    let previous = config::read_file(&data_dir)?;
    config::write_file(&data_dir, &json)?;
    let saved = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            config::write_file(&data_dir, &previous)?;
            return Err(ApiError::unprocessable(format!("设置无效：{e:#}")));
        }
    };
    // Translation and OpenAI-compatible TTS apply immediately.
    *s.translator.write().unwrap() = crate::translator_from(&saved);
    s.tts.set_openai(saved.openai_tts);
    // So does Happy Path.
    *s.happypath.write().unwrap() = saved.happypath.map(|h| Arc::new(HappyPath::new(h)));
    s.hp_marks.lock().unwrap().clear();
    s.paper_marks.lock().unwrap().clear();
    // Papers and their notes follow the new folders at once.
    *s.zotero.write().unwrap() = saved.zotero.map(|d| Arc::new(auris_core::zotero::Zotero::new(d, &saved.cache_dir)));
    *s.papers.lock().unwrap() = None;
    *s.obsidian.write().unwrap() = saved.obsidian;
    Ok(Json(view(&s)?))
}

#[derive(Serialize)]
pub struct TestResult {
    ok: bool,
    message: String,
}

/// The engines Lark can narrate with, at the *saved* address.
pub async fn lark_engines() -> ApiResult<Vec<tts::LarkEngine>> {
    let cfg = Config::from_env()?;
    tts::lark_engines(&cfg.lark).await.map(Json).map_err(|e| ApiError::unprocessable(format!("{e:#}")))
}

/// Checks the *saved* settings, so a new key can be tried before restarting.
pub async fn test_service(UrlPath(what): UrlPath<String>) -> ApiResult<TestResult> {
    let cfg = Config::from_env()?;
    let result: anyhow::Result<String> = match what.as_str() {
        "gemini" => match cfg.gemini {
            None => Err(anyhow::anyhow!("还没有填写 Gemini API Key")),
            Some(g) => {
                let model = g.model.clone();
                Gemini::new(g)
                    .translate("good morning", "", Lang::En, Lang::Zh)
                    .await
                    .map(|t| format!("{model} 可用：good morning → {}", t.translation))
            }
        },
        "openai_translate" => match cfg.openai_translate {
            None => Err(anyhow::anyhow!("还没有填写 OpenAI 兼容翻译 API 地址")),
            Some(c) => {
                let model = c.model.clone();
                OpenAiTranslator::new(c)
                    .translate("good morning", "", Lang::En, Lang::Zh)
                    .await
                    .map(|t| format!("{model} 可用：good morning → {}", t.translation))
            }
        },
        "tts_api" => match cfg.openai_tts {
            None => Err(anyhow::anyhow!("还没有填写 TTS API 地址")),
            Some(c) => tts::test_openai_tts(&c).await,
        },
        "happypath" => match cfg.happypath {
            None => Err(anyhow::anyhow!("还没有填写 Happy Path 地址和密钥")),
            Some(h) => {
                let hp = HappyPath::new(h);
                match hp.health().await {
                    Err(e) => Err(e),
                    // An authenticated call that records nothing checks the key too.
                    Ok(()) => hp.lexicon_status("en", &["hello".to_string()]).await.map(|r| {
                        let level = &r["level"];
                        match level["label"].as_str() {
                            // Until the placement test or some reviews, the level is Happy Path's default guess.
                            Some(label) if level["observations"].as_i64().unwrap_or(0) > 0 => {
                                format!("Happy Path 在线，密钥有效。英语水平：{label}")
                            }
                            Some(label) => format!("Happy Path 在线，密钥有效。英语水平暂按{label}估计，做过分级测试或复习后会更准"),
                            None => "Happy Path 在线，密钥有效".to_string(),
                        }
                    }),
                }
            }
        },
        "lark" => tts::test_lark(&cfg.lark)
            .await
            .map(|voices| {
                let engine = if cfg.lark.engine.is_empty() { "Lark 默认模型" } else { cfg.lark.engine.as_str() };
                format!("Lark 在线，精品朗读用{engine}，可用声音：{}", voices.join("、"))
            }),
        _ => return Err(ApiError::not_found("unknown service")),
    };
    Ok(Json(match result {
        Ok(message) => TestResult { ok: true, message },
        Err(e) => TestResult { ok: false, message: format!("{e:#}") },
    }))
}

#[derive(Deserialize)]
pub struct PreviewBody {
    voice: String,
    lang: Lang,
}

#[derive(Serialize)]
pub struct PreviewView {
    url: String,
}

pub async fn preview_voice(State(s): S, Json(b): Json<PreviewBody>) -> ApiResult<PreviewView> {
    let text = match b.lang {
        Lang::Zh => "你好，这是试听。今天，我们一起读一本好书。",
        Lang::En => "Hello, this is a voice preview. Let's read a good book together.",
        Lang::Ja => "こんにちは、これは試聴です。一緒に本を読みましょう。",
    };
    let clip = s.tts.clip(text, &b.voice).await?;
    Ok(Json(PreviewView { url: format!("/api/audio/{}.{}", clip.key, clip.ext) }))
}

#[derive(Serialize)]
pub struct Cleared {
    files: usize,
    bytes: u64,
    kept: usize,
}

/// Deletes cached fast-voice audio. Narration of queued books is kept: it took
/// hours of GPU time and cannot be regenerated quickly.
pub async fn clear_audio(State(s): S) -> ApiResult<Cleared> {
    let st = s.clone();
    let out = tokio::task::spawn_blocking(move || -> anyhow::Result<Cleared> {
        let keep = narration_keys(&st)?;
        let dir = st.cfg.cache_dir.join("audio");
        let mut c = Cleared { files: 0, bytes: 0, kept: 0 };
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = e.path();
            let (Some(stem), Some(ext)) = (path.file_stem().and_then(|x| x.to_str()), path.extension().and_then(|x| x.to_str()))
            else {
                continue;
            };
            if !matches!(ext, "mp3" | "wav" | "part" | "json") {
                continue;
            }
            // `<key>.words.json` holds a clip's word timings and goes with it.
            if keep.contains(stem.trim_end_matches(".words")) {
                c.kept += 1;
                continue;
            }
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            if std::fs::remove_file(&path).is_ok() {
                c.files += 1;
                c.bytes += len;
            }
        }
        Ok(c)
    })
    .await??;
    Ok(Json(out))
}

fn narration_keys(s: &AppState) -> anyhow::Result<HashSet<String>> {
    let store = s.store.lock().unwrap();
    let narrator = s.tts.narrator();
    let mut keys = HashSet::new();
    for p in store.pregen_queue()? {
        for text in store.spoken_texts(&p.book)? {
            keys.insert(s.tts.key(&text, &narrator));
        }
    }
    Ok(keys)
}

/// Re-reads the Calibre library now instead of within 30 seconds.
pub async fn rescan(State(s): S) -> Result<StatusCode, ApiError> {
    *s.books.lock().unwrap() = None;
    s.books()?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct LibrariesView {
    libraries: Vec<LibraryView>,
    /// `AURIS_LIBRARY` is set, so the saved list is not the one in use.
    overridden: bool,
}

pub async fn list_libraries(State(s): S) -> ApiResult<LibrariesView> {
    Ok(Json(libraries_view(&s)?))
}

fn libraries_view(s: &AppState) -> Result<LibrariesView, ApiError> {
    let running = Config::from_env()?.libraries;
    Ok(LibrariesView { libraries: library_views(s, &running), overridden: std::env::var_os("AURIS_LIBRARY").is_some() })
}

/// A Calibre library folder or a plain EPUB directory, checked.
fn library_path(path: &str) -> Result<PathBuf, ApiError> {
    let path = PathBuf::from(path.trim().trim_matches('"'));
    if !path.is_dir() {
        return Err(ApiError::unprocessable("这个文件夹不存在，请检查路径是否正确"));
    }
    Ok(path)
}

fn same_folder(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Libraries taken out of Auris, kept in `config.json` so that adding the same
/// folder back reuses its id, and with it its progress and notes.
const REMOVED: &str = "removed_libraries";

fn removed_libraries(json: &Map<String, Value>) -> Vec<LibraryConfig> {
    json.get(REMOVED).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// Writes the libraries to `config.json` (dropping the legacy single
/// `library`) and reopens them, so the change shows at once.
fn save_libraries(s: &AppState, libs: &[LibraryConfig], removed: Option<LibraryConfig>) -> Result<LibrariesView, ApiError> {
    let mut json = config::read_file(&s.cfg.data_dir)?;
    json.remove("library");
    json.insert("libraries".into(), serde_json::to_value(libs)?);
    let mut gone = removed_libraries(&json);
    gone.extend(removed);
    gone.retain(|g| !libs.iter().any(|l| l.id == g.id || same_folder(&l.path, &g.path)));
    if gone.is_empty() {
        json.remove(REMOVED);
    } else {
        json.insert(REMOVED.into(), serde_json::to_value(gone)?);
    }
    config::write_file(&s.cfg.data_dir, &json)?;
    s.set_libraries(&Config::from_env()?.libraries);
    libraries_view(s)
}

#[derive(Deserialize)]
pub struct NewLibrary {
    path: String,
    #[serde(default)]
    name: String,
}

pub async fn add_library(State(s): S, Json(b): Json<NewLibrary>) -> ApiResult<LibrariesView> {
    let path = library_path(&b.path)?;
    let mut libs = config::saved_libraries(&s.cfg.data_dir)?;
    if let Some(dup) = libs.iter().find(|l| same_folder(&l.path, &path)) {
        return Err(ApiError::unprocessable(format!("这个书库已经添加过了（{}）", dup.name)));
    }
    let name = match b.name.trim() {
        "" => config::folder_name(&path),
        n => n.to_string(),
    };
    let earlier = removed_libraries(&config::read_file(&s.cfg.data_dir)?)
        .into_iter()
        .find(|g| same_folder(&g.path, &path) && !libs.iter().any(|l| l.id == g.id));
    let id = match earlier {
        Some(g) => g.id,
        None => config::new_library_id(&name, &libs),
    };
    libs.push(LibraryConfig { id, name, path });
    Ok(Json(save_libraries(&s, &libs, None)?))
}

#[derive(Deserialize)]
pub struct LibraryEdit {
    name: Option<String>,
    path: Option<String>,
}

/// Renames a library or points it at a moved folder; its books keep their
/// progress and notes as long as Calibre's ids stay the same.
pub async fn edit_library(State(s): S, UrlPath(id): UrlPath<String>, Json(b): Json<LibraryEdit>) -> ApiResult<LibrariesView> {
    let mut libs = config::saved_libraries(&s.cfg.data_dir)?;
    let path = b.path.as_deref().map(library_path).transpose()?;
    if let Some(p) = &path {
        if let Some(dup) = libs.iter().find(|l| l.id != id && same_folder(&l.path, p)) {
            return Err(ApiError::unprocessable(format!("这个文件夹已经是另一个书库了（{}）", dup.name)));
        }
    }
    let lib = libs.iter_mut().find(|l| l.id == id).ok_or_else(|| ApiError::not_found("library not found"))?;
    if let Some(name) = b.name.as_deref().map(str::trim) {
        if name.is_empty() {
            return Err(ApiError::unprocessable("书库名称不能为空"));
        }
        lib.name = name.to_string();
    }
    if let Some(p) = path {
        lib.path = p;
    }
    Ok(Json(save_libraries(&s, &libs, None)?))
}

/// Takes a library out of Auris. Its progress and notes stay in the database,
/// and come back if the same folder is added again.
pub async fn remove_library(State(s): S, UrlPath(id): UrlPath<String>) -> ApiResult<LibrariesView> {
    let mut libs = config::saved_libraries(&s.cfg.data_dir)?;
    let idx = libs.iter().position(|l| l.id == id).ok_or_else(|| ApiError::not_found("library not found"))?;
    let removed = libs.remove(idx);
    Ok(Json(save_libraries(&s, &libs, Some(removed))?))
}

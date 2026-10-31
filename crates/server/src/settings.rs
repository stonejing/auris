//! The settings page: `config.json`, connection checks, caches.
//!
//! Translation settings apply immediately; everything the server is built
//! around at startup (library, voices, network) applies after a restart, and
//! the page says so.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::Path;
use std::sync::Arc;

use auris_core::clean::Lang;
use auris_core::config::{self, Config};
use auris_core::translate::Gemini;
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
pub struct ConfigView {
    library: String,
    library_ok: bool,
    books: usize,
    importable: usize,
    calibre_dir: Option<String>,
    gemini: Secret,
    gemini_model: String,
    azure: Secret,
    azure_region: String,
    cosy_url: String,
    cosy_voice: String,
    cosy_style: String,
    lan: bool,
    port: u16,
    /// Addresses a phone on the same network can open (when `lan` is on and applied).
    lan_urls: Vec<String>,
    config_path: String,
    data_dir: String,
    cache_dir: String,
    audio: DirStats,
    converted: DirStats,
    translations: i64,
    /// Saved settings that only take effect after Auris restarts.
    restart_needed: bool,
    version: &'static str,
}

/// Whether anything the server was started with differs from `config.json` now.
fn differs_from_running(running: &Config, saved: &Config) -> bool {
    let azure = |c: &Config| c.azure.as_ref().map(|a| (a.key.clone(), a.region.clone()));
    let cosy = |c: &Config| (c.cosyvoice.url.clone(), c.cosyvoice.voice.clone(), c.cosyvoice.style.clone());
    running.library != saved.library
        || running.calibre_dir != saved.calibre_dir
        || azure(running) != azure(saved)
        || cosy(running) != cosy(saved)
        || running.bind != saved.bind
        || running.port != saved.port
}

/// This machine's address on the local network (no packet is sent).
fn lan_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((Ipv4Addr::new(10, 255, 255, 255), 1)).ok()?;
    sock.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

fn view(s: &AppState) -> Result<ConfigView, ApiError> {
    let saved = Config::from_env()?;
    let library_ok = saved.library.join("metadata.db").is_file();
    let (books, importable) = match s.books() {
        Ok(b) => (b.len(), b.iter().filter(|b| auris_core::import::can_import(b)).count()),
        Err(_) => (0, 0),
    };
    let lan = !saved.bind.is_loopback();
    let lan_urls = if !s.cfg.bind.is_loopback() {
        lan_ip().map(|ip| vec![format!("http://{ip}:{}/", s.cfg.port)]).unwrap_or_default()
    } else {
        Vec::new()
    };
    let translations = s.store.lock().unwrap().translation_count()?;
    Ok(ConfigView {
        library: saved.library.display().to_string(),
        library_ok,
        books,
        importable,
        calibre_dir: saved.calibre_dir.as_ref().map(|p| p.display().to_string()),
        gemini: secret(saved.gemini.as_ref().map(|g| g.key.as_str())),
        gemini_model: saved.gemini.as_ref().map(|g| g.model.clone()).unwrap_or_else(|| "gemini-3.1-flash-lite".into()),
        azure: secret(saved.azure.as_ref().map(|a| a.key.as_str())),
        azure_region: saved.azure.as_ref().map(|a| a.region.clone()).unwrap_or_default(),
        cosy_url: saved.cosyvoice.url.clone(),
        cosy_voice: saved.cosyvoice.voice.clone(),
        cosy_style: saved.cosyvoice.style.clone(),
        lan,
        port: saved.port,
        lan_urls,
        config_path: config::config_path(&saved.data_dir).display().to_string(),
        data_dir: saved.data_dir.display().to_string(),
        cache_dir: saved.cache_dir.display().to_string(),
        audio: dir_stats(&saved.cache_dir.join("audio"), &["mp3", "wav"]),
        converted: dir_stats(&saved.cache_dir.join("converted"), &["epub"]),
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
    /// `""` goes back to the library Calibre itself uses.
    library: Option<String>,
    calibre_dir: Option<String>,
    gemini_key: Option<String>,
    gemini_model: Option<String>,
    azure_key: Option<String>,
    azure_region: Option<String>,
    cosy_url: Option<String>,
    cosy_voice: Option<String>,
    cosy_style: Option<String>,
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

fn set_path(json: &mut Map<String, Value>, key: &str, value: &str) {
    if value.trim().is_empty() {
        json.remove(key);
    } else {
        json.insert(key.into(), Value::String(value.trim().into()));
    }
}

/// A section that needs a key (gemini, azure): `""` as the key drops the section.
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

    if let Some(lib) = &p.library {
        if !lib.trim().is_empty() && !Path::new(lib.trim()).join("metadata.db").is_file() {
            return Err(ApiError::unprocessable("这个文件夹里没有 metadata.db，不是 Calibre 书库"));
        }
        set_path(&mut json, "library", lib);
    }
    if let Some(dir) = &p.calibre_dir {
        let exe = if cfg!(windows) { "ebook-convert.exe" } else { "ebook-convert" };
        if !dir.trim().is_empty() && !Path::new(dir.trim()).join(exe).is_file() {
            return Err(ApiError::unprocessable(format!("这个文件夹里没有 {exe}")));
        }
        set_path(&mut json, "calibre_dir", dir);
    }
    set_secret_section(&mut json, "gemini", p.gemini_key.as_deref(), &[("model", p.gemini_model.as_ref())]);
    if let Some(region) = &p.azure_region {
        if p.azure_key.as_deref().is_some_and(|k| !k.trim().is_empty()) && region.trim().is_empty() {
            return Err(ApiError::unprocessable("Azure 需要填写区域（例如 eastasia）"));
        }
    }
    set_secret_section(&mut json, "azure", p.azure_key.as_deref(), &[("region", p.azure_region.as_ref())]);
    if p.cosy_url.is_some() || p.cosy_voice.is_some() || p.cosy_style.is_some() {
        let sec = section(&mut json, "cosyvoice");
        for (field, value) in [("url", &p.cosy_url), ("voice", &p.cosy_voice), ("style", &p.cosy_style)] {
            if let Some(v) = value {
                // The style may legitimately be empty (the voice clip's own manner).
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
    // Translation applies immediately.
    *s.gemini.write().unwrap() = saved.gemini.map(|g| Arc::new(Gemini::new(g)));
    Ok(Json(view(&s)?))
}

#[derive(Serialize)]
pub struct TestResult {
    ok: bool,
    message: String,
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
        "azure" => match cfg.azure {
            None => Err(anyhow::anyhow!("还没有填写 Azure 密钥")),
            Some(a) => tts::test_azure(&a).await.map(|_| format!("Azure Speech（{}）可用", a.region)),
        },
        "cosyvoice" => tts::test_cosy(&cfg.cosyvoice)
            .await
            .map(|voices| format!("服务在线，可用声音：{}", voices.join("、"))),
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
            if !matches!(ext, "mp3" | "wav" | "part") {
                continue;
            }
            if keep.contains(stem) {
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
        for text in store.spoken_texts(p.book)? {
            keys.insert(s.tts.key(&text, &narrator));
        }
    }
    Ok(keys)
}

/// Deletes EPUBs converted from MOBI/AZW3; they are made again when a book is opened.
pub async fn clear_converted(State(s): S) -> ApiResult<Cleared> {
    let dir = s.cfg.cache_dir.join("converted");
    let mut c = Cleared { files: 0, bytes: 0, kept: 0 };
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("epub") {
            continue;
        }
        let len = e.metadata().map(|m| m.len()).unwrap_or(0);
        if std::fs::remove_file(&path).is_ok() {
            c.files += 1;
            c.bytes += len;
        }
    }
    Ok(Json(c))
}

/// Re-reads the Calibre library now instead of within 30 seconds.
pub async fn rescan(State(s): S) -> Result<StatusCode, ApiError> {
    *s.books.lock().unwrap() = None;
    s.books()?;
    Ok(StatusCode::NO_CONTENT)
}

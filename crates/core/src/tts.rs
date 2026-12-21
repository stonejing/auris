//! Speech, and the on-disk audio cache. Two tracks:
//! - **Fast** voices answer while you listen: `edge`, the neural voices behind
//!   Edge's Read Aloud, fetched online straight from Auris, with when each
//!   word is spoken; or `lark`, any of Lark's engines with any of its voices,
//!   which are only fast enough on a quick engine (MOSS-Nano) and give no
//!   word times.
//! - The **narrator** is a cloned voice on the GPU of Lark, the speech service
//!   the apps on this machine share (`D:\Code\project\lark`,
//!   `http://127.0.0.1:9233` by default; `POST /tts`), by whichever of its
//!   engines is configured (CosyVoice, Qwen3-TTS, MOSS-Nano...): far more
//!   natural but slower than real time on older GPUs, so whole books are
//!   generated ahead in the background and played from the cache once there.
//!
//! Voice ids are `<provider>:<name>`, e.g. `edge:zh-CN-XiaoxiaoNeural`,
//! `lark:moss-nano/default` (engine/voice) or `cosy:default` (the narrator).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore};

use crate::clean::Lang;

#[derive(Debug, Clone, Serialize)]
pub struct Voice {
    pub id: String,
    pub lang: Lang,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Clip {
    /// Cache key; the audio is served as `<key>.<ext>`.
    pub key: String,
    pub ext: &'static str,
}

/// When a word is spoken in a clip, as Edge reports it (CosyVoice does not).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WordTime {
    pub start_ms: u32,
    pub end_ms: u32,
    pub text: String,
}

/// A spoken word placed in the displayed sentence: `[start_ms, end_ms, from, to]`,
/// with `from..to` in UTF-16 code units, as the browser counts.
pub type WordSpan = [u32; 4];

/// Places each spoken word in `display`, the sentence as shown. The engine
/// speaks a cleaned version of it, so words are looked up in order a short way
/// ahead, case-insensitively; one that cannot be found is skipped.
pub fn align_words(display: &str, words: &[WordTime]) -> Vec<WordSpan> {
    // Lowercased characters with their UTF-16 start and end offsets, leaving out
    // readings in brackets (口笛(くちぶえ)), which the voice is not given.
    let skip = crate::furigana::reading_spans(display);
    let mut chars: Vec<(char, u32, u32)> = Vec::new();
    let mut at = 0u32;
    for (i, c) in display.char_indices() {
        let len = c.len_utf16() as u32;
        if !skip.iter().any(|r| r.contains(&i)) {
            chars.push((c.to_lowercase().next().unwrap_or(c), at, at + len));
        }
        at += len;
    }
    let mut cursor = 0;
    let mut out = Vec::new();
    for w in words {
        let needle: Vec<char> = w.text.trim().chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
        if needle.is_empty() || !needle.iter().any(|c| c.is_alphanumeric()) {
            continue;
        }
        let window = (cursor + needle.len() + 40).min(chars.len());
        let found = (cursor..window.saturating_sub(needle.len() - 1))
            .find(|&i| chars[i..i + needle.len()].iter().map(|(c, ..)| *c).eq(needle.iter().copied()));
        if let Some(i) = found {
            out.push([w.start_ms, w.end_ms, chars[i].1, chars[i + needle.len() - 1].2]);
            cursor = i + needle.len();
        }
    }
    out
}

/// Where Lark is and how the narrator speaks. Read from `lark` in
/// `config.json`, or `cosyvoice` as older versions wrote it.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct LarkConfig {
    pub url: String,
    /// A voice Lark knows (`GET /voices`): a short clip in its `voices` folder.
    pub voice: String,
    /// The Lark engine that speaks it (`GET /engines`), e.g. `cosyvoice` or
    /// `qwen-tts`; empty for whichever Lark gives apps by default.
    pub engine: String,
    /// A spoken instruction for the delivery; empty for the clip's own manner.
    pub style: String,
}

impl Default for LarkConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:9233".into(),
            voice: "default".into(),
            engine: String::new(),
            style: "请用平稳、自然、娓娓道来的有声书朗读语气来念".into(),
        }
    }
}

/// Configuration for any OpenAI-compatible `/audio/speech` TTS API
/// (OpenAI, SiliconFlow, Fish Audio, Kokoro-FastAPI, GPT-SoVITS / CosyVoice bridges, etc.).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenAiTtsConfig {
    /// Base URL (e.g. `https://api.openai.com/v1`, `http://127.0.0.1:8880/v1`), or full `/audio/speech` URL.
    pub url: String,
    /// Optional Bearer API key (leave empty for local servers that require no auth).
    pub key: String,
    /// Model name (e.g. `tts-1`, `gpt-4o-mini-tts`, `kokoro`, `FunAudioLLM/CosyVoice2-0.5B`).
    pub model: String,
    /// Voices offered by this service (e.g. `["alloy", "nova", "shimmer"]`).
    pub voices: Vec<String>,
    /// Optional delivery/style instructions (supported by `gpt-4o-mini-tts` and some compatible APIs).
    pub instructions: String,
}

impl std::fmt::Debug for OpenAiTtsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiTtsConfig")
            .field("url", &self.url)
            .field("model", &self.model)
            .field("voices", &self.voices)
            .finish_non_exhaustive()
    }
}

impl Default for OpenAiTtsConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            key: String::new(),
            model: "tts-1".into(),
            voices: vec!["alloy".into(), "nova".into(), "shimmer".into(), "echo".into(), "onyx".into(), "fable".into()],
            instructions: String::new(),
        }
    }
}

impl OpenAiTtsConfig {
    pub fn from_env() -> Option<Self> {
        let url = std::env::var("AURIS_TTS_URL").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())?;
        let key = std::env::var("AURIS_TTS_KEY").unwrap_or_default().trim().to_string();
        let model = std::env::var("AURIS_TTS_MODEL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "tts-1".into());
        let voices = std::env::var("AURIS_TTS_VOICES")
            .ok()
            .map(|s| parse_voice_list(&s))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| Self::default().voices);
        let instructions = std::env::var("AURIS_TTS_INSTRUCTIONS").unwrap_or_default().trim().to_string();
        Some(Self { url, key, model, voices, instructions })
    }

    pub fn effective_voices(&self) -> Vec<String> {
        let list: Vec<String> = self.voices.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if list.is_empty() { Self::default().voices } else { list }
    }

    pub fn speech_url(&self) -> String {
        let base = self.url.trim().trim_end_matches('/');
        if base.ends_with("/audio/speech") {
            base.to_string()
        } else {
            format!("{base}/audio/speech")
        }
    }
}

/// Splits a comma/newline/semicolon-separated list of voice names.
pub fn parse_voice_list(raw: &str) -> Vec<String> {
    raw.split(|c: char| matches!(c, ',' | '，' | ';' | '\n' | '\r'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// What to tell the user when Lark does not answer.
const START_LARK: &str = "请先启动本地 Lark 语音服务，或在设置中切换到其他 TTS 服务";

/// Edge Read Aloud voices worth offering first, with friendlier names; also
/// the whole list while Edge's own cannot be fetched.
const EDGE_VOICES: &[(&str, Lang, &str)] = &[
    ("zh-CN-XiaoxiaoNeural", Lang::Zh, "晓晓（女，温暖）"),
    ("zh-CN-YunxiNeural", Lang::Zh, "云希（男，活泼）"),
    ("zh-CN-YunjianNeural", Lang::Zh, "云健（男，沉稳）"),
    ("zh-CN-XiaoyiNeural", Lang::Zh, "晓伊（女，轻快）"),
    ("en-US-AvaNeural", Lang::En, "Ava (US, female)"),
    ("en-US-AndrewNeural", Lang::En, "Andrew (US, male)"),
    ("en-US-EmmaNeural", Lang::En, "Emma (US, female)"),
    ("en-GB-SoniaNeural", Lang::En, "Sonia (UK, female)"),
    ("ja-JP-NanamiNeural", Lang::Ja, "七海（女）"),
    ("ja-JP-KeitaNeural", Lang::Ja, "圭太（男）"),
];

/// The cache key of a sentence in a voice. `engine` and `style` only count for
/// the narrator: Auris Cloud calls this too, to find the clips the desktop app
/// uploaded, so changing it orphans what is on the cloud as well as what is here.
pub fn clip_key(text: &str, voice: &str, engine: &str, style: &str) -> String {
    // The narrator's engine and delivery instruction change the audio as much as the voice does.
    // Lark's default engine is left out, so audio made before engines could be chosen is still found.
    let narrated;
    let voice = if voice.starts_with("cosy:") && !engine.is_empty() {
        narrated = format!("{voice}@{engine}");
        &narrated
    } else {
        voice
    };
    let digest = if voice.starts_with("cosy:") && !style.is_empty() {
        Sha256::digest(format!("{voice}|{style}|{text}"))
    } else {
        Sha256::digest(format!("{voice}|{text}"))
    };
    hex::encode(&digest[..16])
}

/// Synthesizes into a content-addressed cache; concurrent requests for the
/// same clip are coalesced.
pub struct Tts {
    dir: PathBuf,
    lark: Lark,
    openai: std::sync::RwLock<Option<OpenAiTts>>,
    /// Edge's voices, once it has answered.
    edge_voices: std::sync::Mutex<Option<Vec<Voice>>>,
    permits: Semaphore,
    inflight: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl Tts {
    pub fn new(cache_dir: PathBuf, lark: LarkConfig) -> Result<Self> {
        std::fs::create_dir_all(&cache_dir)?;
        Ok(Self {
            dir: cache_dir,
            lark: Lark::new(lark),
            openai: std::sync::RwLock::new(None),
            edge_voices: Default::default(),
            permits: Semaphore::new(3),
            inflight: Mutex::default(),
        })
    }

    /// Replaces the OpenAI-compatible TTS API client; applies immediately.
    pub fn set_openai(&self, cfg: Option<OpenAiTtsConfig>) {
        let client = cfg.filter(|c| !c.url.trim().is_empty()).map(OpenAiTts::new);
        *self.openai.write().unwrap() = client;
    }

    /// The voices for Chinese, English and Japanese: the Edge ones in
    /// [`EDGE_VOICES`], then OpenAI-compatible API voices (if configured),
    /// then Lark's while it is running, then the rest of Edge's.
    pub async fn voices(&self) -> Vec<Voice> {
        let mut out = self.edge_voice_list().await;
        let mut extra = self.openai_voices();
        // Asked every time, so voices and engines added in Lark show up without a restart.
        match self.lark_voices().await {
            Ok(lark) => extra.extend(lark),
            Err(e) => tracing::debug!("Lark voices: {e:#}"),
        }
        if !extra.is_empty() {
            let at = EDGE_VOICES.len().min(out.len());
            out.splice(at..at, extra);
        }
        out
    }

    fn openai_voices(&self) -> Vec<Voice> {
        let guard = self.openai.read().unwrap();
        let Some(client) = guard.as_ref() else { return Vec::new() };
        let model = client.cfg.model.trim();
        let voices = client.cfg.effective_voices();
        let mut out = Vec::new();
        for lang in [Lang::Zh, Lang::En, Lang::Ja] {
            for v in &voices {
                let label = if model.is_empty() {
                    format!("API · {v}")
                } else {
                    format!("API · {v}（{model}）")
                };
                out.push(Voice { id: format!("openai:{v}"), lang, name: label });
            }
        }
        out
    }

    /// Every pairing of Lark's engines and voices, for each language: clone
    /// voices speak whatever language they are given.
    async fn lark_voices(&self) -> Result<Vec<Voice>> {
        let engines = self.lark.engines().await?;
        let voices = self.lark.voice_names().await?;
        let mut out = Vec::new();
        for lang in [Lang::Zh, Lang::En, Lang::Ja] {
            for e in &engines {
                for v in &voices {
                    out.push(Voice { id: format!("lark:{}/{v}", e.id), lang, name: format!("Lark · {} · {v}", e.label) });
                }
            }
        }
        Ok(out)
    }

    async fn edge_voice_list(&self) -> Vec<Voice> {
        if let Some(v) = self.edge_voices.lock().unwrap().clone() {
            return v;
        }
        let mut out: Vec<Voice> = EDGE_VOICES
            .iter()
            .map(|(id, lang, name)| Voice { id: format!("edge:{id}"), lang: *lang, name: format!("Edge · {name}") })
            .collect();
        match edge_voices().await {
            Ok(all) => {
                for v in all {
                    let (Some(name), Some(locale)) = (v.short_name, v.locale) else { continue };
                    let Some(lang) = Lang::from_code(&locale) else { continue };
                    let id = format!("edge:{name}");
                    if out.iter().any(|o| o.id == id) {
                        continue;
                    }
                    // zh-CN-XiaoxiaoNeural → Xiaoxiao
                    let short = name.rsplit('-').next().unwrap_or(&name).trim_end_matches("Neural");
                    let gender = match v.gender.as_deref().unwrap_or_default() {
                        "Female" => "，女",
                        "Male" => "，男",
                        _ => "",
                    };
                    out.push(Voice { id, lang, name: format!("Edge · {short}（{locale}{gender}）") });
                }
                *self.edge_voices.lock().unwrap() = Some(out.clone());
            }
            // Not remembered, so the full list shows up once Edge can be reached.
            Err(e) => tracing::warn!("Edge voices: {e:#}"),
        }
        out
    }

    pub fn default_voice(&self, lang: Lang) -> String {
        let id = match lang {
            Lang::Zh => "zh-CN-XiaoxiaoNeural",
            Lang::En => "en-US-AvaNeural",
            Lang::Ja => "ja-JP-NanamiNeural",
        };
        format!("edge:{id}")
    }

    /// The narrator's voice id.
    pub fn narrator(&self) -> String {
        format!("cosy:{}", self.lark.cfg.voice)
    }

    pub fn narrator_style(&self) -> &str {
        &self.lark.cfg.style
    }

    /// The narrator's Lark engine; empty for Lark's default.
    pub fn narrator_engine(&self) -> &str {
        &self.lark.cfg.engine
    }

    pub fn key(&self, text: &str, voice: &str) -> String {
        if voice.starts_with("openai:") {
            let guard = self.openai.read().unwrap();
            if let Some(client) = guard.as_ref() {
                let digest = Sha256::digest(format!(
                    "{voice}|{}|{}|{}|{text}",
                    client.cfg.speech_url(),
                    client.cfg.model,
                    client.cfg.instructions
                ));
                return hex::encode(&digest[..16]);
            }
        }
        clip_key(text, voice, &self.lark.cfg.engine, &self.lark.cfg.style)
    }

    /// Where a clip of this cache is.
    pub fn clip_path(&self, clip: &Clip) -> PathBuf {
        self.dir.join(format!("{}.{}", clip.key, clip.ext))
    }

    /// Path of a cached clip, for serving. Rejects anything that is not a cache key.
    pub fn audio_path(&self, file: &str) -> Option<PathBuf> {
        let (key, ext) = file.split_once('.')?;
        if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) || !matches!(ext, "mp3" | "wav") {
            return None;
        }
        let p = self.dir.join(file);
        p.is_file().then_some(p)
    }

    /// Word timings saved with a clip, if there are any.
    pub fn words(&self, clip: &Clip) -> Option<Vec<WordTime>> {
        let bytes = std::fs::read(self.dir.join(format!("{}.words.json", clip.key))).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// The clip if it has been synthesized already.
    pub fn cached(&self, text: &str, voice: &str) -> Option<Clip> {
        let key = self.key(text, voice);
        ["mp3", "wav"]
            .into_iter()
            .find(|ext| self.dir.join(format!("{key}.{ext}")).is_file())
            .map(|ext| Clip { key, ext })
    }

    pub async fn clip(&self, text: &str, voice: &str) -> Result<Clip> {
        let key = self.key(text, voice);
        let lock = self.inflight.lock().await.entry(key.clone()).or_default().clone();
        let guard = lock.lock().await;
        let result = self.clip_locked(&key, text, voice).await;
        drop(guard);
        self.inflight.lock().await.remove(&key);
        result
    }

    async fn clip_locked(&self, key: &str, text: &str, voice: &str) -> Result<Clip> {
        if let Some(clip) = self.cached(text, voice) {
            return Ok(clip);
        }
        let (provider, name) = voice.split_once(':').ok_or_else(|| anyhow!("bad voice id {voice}"))?;
        let mut words = Vec::new();
        let (bytes, ext) = match provider {
            // Lark queues on its GPU; it must not hold up the Edge voices' permits.
            "cosy" => (self.lark.tts(text, name, &self.lark.cfg.engine, &self.lark.cfg.style).await?, "wav"),
            "lark" => {
                let (engine, name) = name.split_once('/').ok_or_else(|| anyhow!("bad voice id {voice}"))?;
                (self.lark.tts(text, name, engine, "").await?, "wav")
            }
            "edge" => {
                let _permit = self.permits.acquire().await?;
                let (audio, w) = edge_say(text, name).await?;
                words = w;
                (audio, "mp3")
            }
            "openai" => {
                let client = self
                    .openai
                    .read()
                    .unwrap()
                    .clone()
                    .ok_or_else(|| anyhow!("还没有配置自定义 TTS API（请在设置 → 开放语音 API 中填写服务地址）"))?;
                let _permit = self.permits.acquire().await?;
                client.tts(text, name).await?
            }
            other => bail!("unknown TTS provider {other}"),
        };
        // Timings first, so a clip that exists always has its timings next to it.
        if !words.is_empty() {
            write_atomic(&self.dir.join(format!("{key}.words.json")), &serde_json::to_vec(&words)?)?;
        }
        write_atomic(&self.dir.join(format!("{key}.{ext}")), &bytes)?;
        Ok(Clip { key: key.to_string(), ext })
    }

    /// Whether Lark is up and has the narrator's voice.
    pub async fn narrator_ready(&self) -> Result<()> {
        self.lark.check().await.map(|_| ())
    }
}

/// Tests an OpenAI-compatible `/audio/speech` service with a short sample sentence.
pub async fn test_openai_tts(cfg: &OpenAiTtsConfig) -> Result<String> {
    if cfg.url.trim().is_empty() {
        bail!("请先填写 TTS API 地址");
    }
    let client = OpenAiTts::new(cfg.clone());
    let voices = cfg.effective_voices();
    let voice = voices.first().map(String::as_str).unwrap_or("alloy");
    let (bytes, ext) = client.tts("Hello, Auris.", voice).await?;
    Ok(format!("连接成功（模型 {}，声音 {}，返回 {:.1} KB {}）", cfg.model, voice, bytes.len() as f64 / 1024.0, ext.to_uppercase()))
}

#[derive(Clone)]
struct OpenAiTts {
    cfg: OpenAiTtsConfig,
    http: reqwest::Client,
}

impl OpenAiTts {
    fn new(cfg: OpenAiTtsConfig) -> Self {
        Self { cfg, http: reqwest::Client::new() }
    }

    async fn tts(&self, text: &str, voice: &str) -> Result<(Vec<u8>, &'static str)> {
        let mut body = serde_json::json!({
            "model": self.cfg.model,
            "input": text,
            "voice": voice,
            "response_format": "mp3",
        });
        if !self.cfg.instructions.trim().is_empty() {
            body["instructions"] = serde_json::json!(self.cfg.instructions.trim());
        }
        let url = self.cfg.speech_url();
        let mut req = self.http.post(&url).json(&body).timeout(Duration::from_secs(60));
        if !self.cfg.key.trim().is_empty() {
            req = req.bearer_auth(self.cfg.key.trim());
        }
        let resp = req.send().await.map_err(|e| {
            if e.is_connect() {
                anyhow!("连不上 TTS API（{url}），请检查地址和网络")
            } else if e.is_timeout() {
                anyhow!("TTS API（{url}）响应超时")
            } else {
                anyhow!("TTS API 请求失败：{e}")
            }
        })?;
        let status = resp.status();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let bytes = resp.bytes().await?.to_vec();
        if !status.is_success() {
            let detail = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|v| {
                    v.get("error")
                        .and_then(|e| e.get("message").and_then(|m| m.as_str()).or_else(|| e.as_str()))
                        .or_else(|| v.get("detail").and_then(|d| d.as_str()))
                        .map(String::from)
                })
                .unwrap_or_else(|| String::from_utf8_lossy(&bytes).chars().take(240).collect());
            bail!("TTS API 返回 HTTP {status}：{detail}");
        }
        if bytes.is_empty() {
            bail!("TTS API 没有返回音频数据（声音 {voice}）");
        }
        let ext = if content_type.contains("wav") || bytes.starts_with(b"RIFF") { "wav" } else { "mp3" };
        Ok((bytes, ext))
    }
}

/// Lark's voices; fails if it is down or lacks the configured voice or engine.
pub async fn test_lark(cfg: &LarkConfig) -> Result<Vec<String>> {
    Lark::new(cfg.clone()).check().await
}

/// One of Lark's speech engines, from `GET /engines`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LarkEngine {
    pub id: String,
    /// The model, e.g. `Fun-CosyVoice3-0.5B`.
    pub label: String,
    /// In GPU memory now; one that is not is loaded when first asked for.
    #[serde(default)]
    pub loaded: bool,
    /// The one apps get when they name none.
    #[serde(default)]
    pub default: bool,
}

/// The engines Lark can speak with.
pub async fn lark_engines(cfg: &LarkConfig) -> Result<Vec<LarkEngine>> {
    Lark::new(cfg.clone()).engines().await
}

/// The HTTP client for Lark.
struct Lark {
    cfg: LarkConfig,
    http: reqwest::Client,
}

impl Lark {
    fn new(cfg: LarkConfig) -> Self {
        Self { cfg, http: reqwest::Client::new() }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.cfg.url.trim_end_matches('/'))
    }

    /// Sends a request, turning "nobody is listening" and Lark's own errors into messages for the user.
    async fn send(&self, req: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let resp = req.send().await.map_err(|e| {
            if e.is_connect() {
                anyhow!("连不上 Lark 语音服务（{}）。{START_LARK}", self.cfg.url)
            } else if e.is_timeout() {
                anyhow!("Lark 语音服务（{}）没有及时响应", self.cfg.url)
            } else {
                anyhow!("Lark 语音服务：{e}")
            }
        })?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            // FastAPI puts the reason in `detail`.
            let detail = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v.get("detail").and_then(|d| d.as_str()).map(str::to_string))
                .unwrap_or(body);
            bail!("Lark 语音服务出错（HTTP {status}）：{detail}");
        }
        Ok(resp)
    }

    /// The voices to clone from: clips in Lark's `voices` folder.
    async fn voice_names(&self) -> Result<Vec<String>> {
        let resp = self.send(self.http.get(self.url("/voices")).timeout(Duration::from_secs(5))).await?;
        Ok(resp.json().await?)
    }

    async fn check(&self) -> Result<Vec<String>> {
        let voices = self.voice_names().await?;
        if !voices.contains(&self.cfg.voice) {
            bail!("Lark 没有声音 {:?}（它有 {}）", self.cfg.voice, voices.join("、"));
        }
        if !self.cfg.engine.is_empty() {
            let engines = self.engines().await?;
            if !engines.iter().any(|e| e.id == self.cfg.engine) {
                let ids: Vec<_> = engines.iter().map(|e| e.id.as_str()).collect();
                bail!("Lark 没有模型 {:?}（它有 {}）", self.cfg.engine, ids.join("、"));
            }
        }
        Ok(voices)
    }

    async fn engines(&self) -> Result<Vec<LarkEngine>> {
        #[derive(Deserialize)]
        struct Entry {
            kind: String,
            #[serde(flatten)]
            engine: LarkEngine,
        }
        let resp = self.send(self.http.get(self.url("/engines")).timeout(Duration::from_secs(5))).await?;
        let all: Vec<Entry> = resp.json().await?;
        Ok(all.into_iter().filter(|e| e.kind == "tts").map(|e| e.engine).collect())
    }

    /// A Lark voice, as WAV; `engine` empty for Lark's default. `strict`: a
    /// voice Lark lacks is an error (404), not its default voice.
    async fn tts(&self, text: &str, voice: &str, engine: &str, style: &str) -> Result<Vec<u8>> {
        let body = serde_json::json!({ "text": text, "voice": voice, "speed": 1.0, "style": style, "engine": engine, "strict": true });
        // A long sentence takes a minute or more on an older GPU, longer behind other apps' requests.
        let req = self.http.post(self.url("/tts")).json(&body).timeout(Duration::from_secs(900));
        Ok(self.send(req).await?.bytes().await?.to_vec())
    }
}

/// Edge turns connections away now and then (HTTP 503), even when asked once a
/// minute; the next try often works. How long to wait before each new try.
const EDGE_RETRY_WAITS: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(6)];

/// Runs `op`, trying again after each of `waits` while it fails.
async fn retrying<T, F, Fut>(waits: &[Duration], mut op: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let mut waits = waits.iter();
    loop {
        match op().await {
            Ok(value) => return Ok(value),
            Err(e) => match waits.next() {
                Some(wait) => {
                    tracing::warn!("{e:#}; trying again in {wait:?}");
                    tokio::time::sleep(*wait).await;
                }
                None => return Err(e),
            },
        }
    }
}

/// An Edge voice, as MP3, and when each word is spoken. The player applies
/// the speaking rate, so it is always 1.
async fn edge_say(text: &str, voice: &str) -> Result<(Vec<u8>, Vec<WordTime>)> {
    use msedge_tts::tts::{SpeechConfig, client::connect};
    let config = SpeechConfig {
        voice_name: voice.to_string(),
        audio_format: "audio-24khz-48kbitrate-mono-mp3".into(),
        pitch: 0,
        rate: 0,
        volume: 0,
    };
    let ssml = escape_xml(text);
    let spoken = retrying(&EDGE_RETRY_WAITS, || {
        let (ssml, config) = (ssml.clone(), config.clone());
        async move {
            tokio::task::spawn_blocking(move || connect().and_then(|mut c| c.synthesize(&ssml, &config)))
                .await?
                .map_err(|e| anyhow!("Edge 语音出错（需要联网）：{e}"))
        }
    })
    .await?;
    if spoken.audio_bytes.is_empty() {
        bail!("Edge 语音没有返回音频（声音 {voice}）");
    }
    let words = spoken
        .audio_metadata
        .iter()
        .filter(|m| m.metadata_type.as_deref() == Some("WordBoundary"))
        .filter_map(|m| {
            // Edge counts in ticks of 100 ns.
            let start_ms = (m.offset / 10_000) as u32;
            let text = unescape_xml(m.text.as_deref()?);
            Some(WordTime { start_ms, end_ms: start_ms + (m.duration / 10_000) as u32, text })
        })
        .collect();
    Ok((spoken.audio_bytes, words))
}

/// Every Edge voice.
async fn edge_voices() -> Result<Vec<msedge_tts::voice::Voice>> {
    tokio::task::spawn_blocking(msedge_tts::voice::get_voices_list)
        .await?
        .map_err(|e| anyhow!("Edge 声音列表（需要联网）：{e}"))
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Edge reports words as they appear in what it was sent, escapes and all.
fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn write_atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = p.with_extension("part");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, p)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retrying_stops_at_the_first_success_or_after_every_wait() {
        let waits = [Duration::ZERO; 2];
        let mut calls = 0;
        let ok = retrying(&waits, || {
            calls += 1;
            let n = calls;
            async move { if n < 3 { bail!("503") } else { Ok(n) } }
        })
        .await;
        assert_eq!(ok.unwrap(), 3);

        let mut calls = 0;
        let failed: Result<()> = retrying(&waits, || {
            calls += 1;
            async { bail!("503") }
        })
        .await;
        assert!(failed.is_err());
        assert_eq!(calls, 3, "the first try and one after each wait");
    }

    /// Needs the network; run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn edge_speaks_with_word_times() {
        let (mp3, words) = edge_say("你好，这是一个“测试” & <示例>。", "zh-CN-XiaoxiaoNeural").await.unwrap();
        assert!(mp3.len() > 5_000);
        assert!(words.iter().any(|w| w.text.contains("示例")), "{words:?}");
        assert!(edge_voices().await.unwrap().iter().any(|v| v.short_name.as_deref() == Some("zh-CN-YunxiNeural")));
    }

    /// Needs Lark running; run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn lark_lists_engines() {
        let engines = lark_engines(&LarkConfig::default()).await.unwrap();
        assert!(engines.iter().any(|e| e.id == "cosyvoice"), "{engines:?}");
        assert_eq!(engines.iter().filter(|e| e.default).count(), 1, "{engines:?}");
        let missing = LarkConfig { engine: "no-such-engine".into(), ..LarkConfig::default() };
        assert!(format!("{:#}", test_lark(&missing).await.unwrap_err()).contains("没有模型"));
    }

    /// Needs Lark running with MOSS-Nano; run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn lark_voices_speak_live() {
        let dir = std::env::temp_dir().join("auris-lark-live");
        let _ = std::fs::remove_dir_all(&dir);
        let tts = Tts::new(dir.clone(), LarkConfig::default()).unwrap();
        let voices = tts.voices().await;
        let id = "lark:moss-nano/default";
        assert!(voices.iter().any(|v| v.id == id && v.lang == Lang::Ja), "{voices:?}");
        let clip = tts.clip("你好，这是一个测试。", id).await.unwrap();
        assert_eq!(clip.ext, "wav");
        assert!(tts.words(&clip).is_none());
        assert!(tts.clip("你好", "lark:no-such-engine/default").await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Needs Lark running; run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn lark_narrates() {
        let lark = Lark::new(LarkConfig::default());
        let wav = lark.tts("你好，这是一个测试。", "default", "", "").await.unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert!(lark.tts("你好", "no-such-voice", "", "").await.is_err());
    }

    #[tokio::test]
    async fn lark_down_says_how_to_start_it() {
        // Nothing listens on port 9 (discard) here.
        let lark = Lark::new(LarkConfig { url: "http://127.0.0.1:9".into(), ..LarkConfig::default() });
        let err = format!("{:#}", lark.tts("你好", "default", "", "").await.unwrap_err());
        assert!(err.contains("Lark"), "{err}");
    }

    #[test]
    fn openai_tts_voices_and_keys() {
        let dir = std::env::temp_dir();
        let tts = Tts::new(dir, LarkConfig::default()).unwrap();
        let cfg = OpenAiTtsConfig {
            url: "https://api.openai.com/v1".into(),
            key: "sk-test".into(),
            model: "tts-1".into(),
            voices: vec!["nova".into(), "alloy".into()],
            instructions: String::new(),
        };
        assert_eq!(cfg.speech_url(), "https://api.openai.com/v1/audio/speech");
        tts.set_openai(Some(cfg.clone()));
        let k1 = tts.key("Hello", "openai:nova");
        tts.set_openai(Some(OpenAiTtsConfig { model: "gpt-4o-mini-tts".into(), ..cfg }));
        let k2 = tts.key("Hello", "openai:nova");
        assert_ne!(k1, k2);
        assert_eq!(parse_voice_list("alloy, nova，shimmer\necho"), vec!["alloy", "nova", "shimmer", "echo"]);
    }

    #[test]
    fn words_are_placed_in_the_displayed_text() {
        let w = |start_ms, text: &str| WordTime { start_ms, end_ms: start_ms + 100, text: text.into() };
        // Case and punctuation differ from what was spoken; "—" was never spoken.
        let spans = align_words("The Plain of Esdraelon — near Megiddo.", &[w(0, "the"), w(200, "plain"), w(400, "of"), w(600, "Esdraelon"), w(900, "near"), w(1100, "Megiddo")]);
        assert_eq!(spans.iter().map(|s| (s[2], s[3])).collect::<Vec<_>>(), [(0, 3), (4, 9), (10, 12), (13, 22), (25, 29), (30, 37)]);
        // Offsets count UTF-16 units, and a word that is not there is skipped.
        let spans = align_words("“你好”，世界", &[w(0, "你好"), w(300, "宇宙"), w(500, "世界")]);
        assert_eq!(spans.iter().map(|s| (s[0], s[2], s[3])).collect::<Vec<_>>(), [(0, 1, 3), (500, 5, 7)]);
        // Readings in brackets were not spoken; a word may run across one.
        let spans = align_words("口笛(くちぶえ)を吹( ふ )いて", &[w(0, "口笛"), w(200, "を"), w(300, "吹いて")]);
        assert_eq!(spans.iter().map(|s| (s[2], s[3])).collect::<Vec<_>>(), [(0, 2), (8, 9), (9, 17)]);
    }

    #[test]
    fn narrator_style_changes_the_key() {
        let dir = std::env::temp_dir();
        let a = Tts::new(dir.clone(), LarkConfig::default()).unwrap();
        let b = Tts::new(dir, LarkConfig { style: String::new(), ..LarkConfig::default() }).unwrap();
        assert_ne!(a.key("你好", "cosy:default"), b.key("你好", "cosy:default"));
        assert_eq!(a.key("你好", "edge:x"), b.key("你好", "edge:x"));
    }

    /// The cloud finds uploaded clips with `clip_key`, so it must name them as this cache does.
    #[test]
    fn the_cloud_names_clips_as_the_cache_does() {
        let cfg = LarkConfig { engine: "qwen-tts".into(), style: "慢一点".into(), ..LarkConfig::default() };
        let tts = Tts::new(std::env::temp_dir(), cfg.clone()).unwrap();
        let voice = tts.narrator();
        assert_eq!(tts.key("你好", &voice), clip_key("你好", &voice, &cfg.engine, &cfg.style));
        assert_ne!(clip_key("你好", &voice, "", &cfg.style), clip_key("你好", &voice, &cfg.engine, &cfg.style));
        // A fast voice's clip depends on neither.
        assert_eq!(clip_key("你好", "edge:x", "a", "b"), clip_key("你好", "edge:x", "", ""));
    }

    #[test]
    fn narrator_engine_changes_the_key() {
        let dir = std::env::temp_dir();
        let a = Tts::new(dir.clone(), LarkConfig::default()).unwrap();
        let b = Tts::new(dir, LarkConfig { engine: "qwen-tts".into(), ..LarkConfig::default() }).unwrap();
        assert_ne!(a.key("你好", "cosy:default"), b.key("你好", "cosy:default"));
        assert_eq!(a.key("你好", "edge:x"), b.key("你好", "edge:x"));
    }
}

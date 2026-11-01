//! Speech through Lark, the speech service the apps on this machine share
//! (`D:\Code\project\lark`, `http://127.0.0.1:9233` by default), and the
//! on-disk audio cache. Auris has no speech engine of its own.
//!
//! Two tracks:
//! - **Fast** voices answer while you listen: `edge`, the neural voices behind
//!   Edge's Read Aloud, which Lark fetches online (`POST /edge`), with when
//!   each word is spoken.
//! - The **narrator** is CosyVoice on Lark's GPU (`POST /tts`): far more
//!   natural but slower than real time on older GPUs, so whole books are
//!   generated ahead in the background and played from the cache once there.
//!
//! Voice ids are `<provider>:<name>`, e.g. `edge:zh-CN-XiaoxiaoNeural` or `cosy:default`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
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
    /// A CosyVoice voice Lark knows (`GET /voices`): a short clip in its `voices` folder.
    pub voice: String,
    /// A spoken instruction for the delivery; empty for the clip's own manner.
    pub style: String,
}

impl Default for LarkConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:9233".into(),
            voice: "default".into(),
            style: "请用平稳、自然、娓娓道来的有声书朗读语气来念".into(),
        }
    }
}

/// What to tell the user when Lark does not answer.
const START_LARK: &str = r"请先启动 Lark：运行 D:\Code\project\lark\start.ps1，或在任务计划程序里启动 Lark 任务";

/// Edge Read Aloud voices worth offering first, with friendlier names; also
/// the whole list while Lark cannot be asked for its own.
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

/// Synthesizes into a content-addressed cache; concurrent requests for the
/// same clip are coalesced.
pub struct Tts {
    dir: PathBuf,
    lark: Lark,
    /// Lark's Edge voices, once it has answered.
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
            edge_voices: Default::default(),
            permits: Semaphore::new(3),
            inflight: Mutex::default(),
        })
    }

    /// The Edge voices for Chinese, English and Japanese: the ones in
    /// [`EDGE_VOICES`] first, then the rest of what Lark offers.
    pub async fn voices(&self) -> Vec<Voice> {
        if let Some(v) = self.edge_voices.lock().unwrap().clone() {
            return v;
        }
        let mut out: Vec<Voice> = EDGE_VOICES
            .iter()
            .map(|(id, lang, name)| Voice { id: format!("edge:{id}"), lang: *lang, name: format!("Edge · {name}") })
            .collect();
        match self.lark.edge_voices().await {
            Ok(all) => {
                for v in all {
                    let Some(lang) = Lang::from_code(&v.locale) else { continue };
                    let id = format!("edge:{}", v.name);
                    if out.iter().any(|o| o.id == id) {
                        continue;
                    }
                    // zh-CN-XiaoxiaoNeural → Xiaoxiao
                    let short = v.name.rsplit('-').next().unwrap_or(&v.name).trim_end_matches("Neural");
                    let gender = match v.gender.as_str() {
                        "Female" => "，女",
                        "Male" => "，男",
                        _ => "",
                    };
                    out.push(Voice { id, lang, name: format!("Edge · {short}（{}{gender}）", v.locale) });
                }
                *self.edge_voices.lock().unwrap() = Some(out.clone());
            }
            // Not remembered, so the full list shows up once Lark is back.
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

    pub fn key(&self, text: &str, voice: &str) -> String {
        // The narrator's delivery instruction changes the audio as much as the voice does.
        let style = &self.lark.cfg.style;
        let digest = if voice.starts_with("cosy:") && !style.is_empty() {
            Sha256::digest(format!("{voice}|{style}|{text}"))
        } else {
            Sha256::digest(format!("{voice}|{text}"))
        };
        hex::encode(&digest[..16])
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
            // The narrator queues on Lark's GPU; it must not hold up the fast voices' permits.
            "cosy" => (self.lark.tts(text, name).await?, "wav"),
            "edge" => {
                let _permit = self.permits.acquire().await?;
                let (audio, w) = self.lark.edge(text, name).await?;
                words = w;
                (audio, "mp3")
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

/// Lark's CosyVoice voices; fails if it is down or lacks the configured voice.
pub async fn test_lark(cfg: &LarkConfig) -> Result<Vec<String>> {
    Lark::new(cfg.clone()).check().await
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

    async fn check(&self) -> Result<Vec<String>> {
        let resp = self.send(self.http.get(self.url("/voices")).timeout(Duration::from_secs(5))).await?;
        let voices: Vec<String> = resp.json().await?;
        if !voices.contains(&self.cfg.voice) {
            bail!("Lark 没有声音 {:?}（它有 {}）", self.cfg.voice, voices.join("、"));
        }
        Ok(voices)
    }

    /// CosyVoice, as WAV. `strict`: a voice Lark lacks is an error (404), not its default voice.
    async fn tts(&self, text: &str, voice: &str) -> Result<Vec<u8>> {
        let body = serde_json::json!({ "text": text, "voice": voice, "speed": 1.0, "style": self.cfg.style, "strict": true });
        // A long sentence takes a minute or more on an older GPU, longer behind other apps' requests.
        let req = self.http.post(self.url("/tts")).json(&body).timeout(Duration::from_secs(900));
        Ok(self.send(req).await?.bytes().await?.to_vec())
    }

    /// An Edge voice, as MP3, and when each word is spoken. The player applies
    /// the speaking rate, so it is always 1.
    async fn edge(&self, text: &str, voice: &str) -> Result<(Vec<u8>, Vec<WordTime>)> {
        #[derive(Deserialize)]
        struct Spoken {
            audio: String,
            #[serde(default)]
            words: Vec<WordTime>,
        }
        let body = serde_json::json!({ "text": text, "voice": voice, "speed": 1.0, "words": true });
        let req = self.http.post(self.url("/edge")).json(&body).timeout(Duration::from_secs(60));
        let spoken: Spoken = self.send(req).await?.json().await.context("Lark 的 Edge 语音返回了无法识别的内容")?;
        let audio = base64::engine::general_purpose::STANDARD.decode(spoken.audio).context("Lark 的 Edge 音频")?;
        if audio.is_empty() {
            bail!("Lark 的 Edge 语音没有返回音频");
        }
        Ok((audio, spoken.words))
    }

    /// Every Edge voice; Lark fetches the list once and keeps it.
    async fn edge_voices(&self) -> Result<Vec<EdgeVoice>> {
        let req = self.http.get(self.url("/edge/voices")).timeout(Duration::from_secs(20));
        Ok(self.send(req).await?.json().await?)
    }
}

/// An entry of Lark's `GET /edge/voices`.
#[derive(Deserialize)]
struct EdgeVoice {
    name: String,
    locale: String,
    #[serde(default)]
    gender: String,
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

    /// Needs Lark running and the network; run with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn lark_speaks_both_tracks() {
        let lark = Lark::new(LarkConfig::default());
        let (mp3, words) = lark.edge("你好，这是一个“测试” & <示例>。", "zh-CN-XiaoxiaoNeural").await.unwrap();
        assert!(mp3.len() > 5_000);
        assert!(!words.is_empty());
        assert!(lark.edge_voices().await.unwrap().iter().any(|v| v.name == "zh-CN-YunxiNeural"));
        let wav = lark.tts("你好，这是一个测试。", "default").await.unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert!(lark.tts("你好", "no-such-voice").await.is_err());
    }

    #[tokio::test]
    async fn lark_down_says_how_to_start_it() {
        // Nothing listens on port 9 (discard) here.
        let lark = Lark::new(LarkConfig { url: "http://127.0.0.1:9".into(), ..LarkConfig::default() });
        let err = format!("{:#}", lark.edge("你好", "zh-CN-XiaoxiaoNeural").await.unwrap_err());
        assert!(err.contains("start.ps1"), "{err}");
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
}

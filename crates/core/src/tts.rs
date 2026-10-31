//! Text-to-speech providers and the on-disk audio cache.
//!
//! Two tracks:
//! - **Fast** voices answer while you listen: `edge` (the neural voices behind
//!   Edge's Read Aloud; free, online, unofficial), `azure` (the same voices via
//!   the official API; needs a key) and `win` (the voices built into Windows;
//!   offline, robotic, the last resort).
//! - The **narrator** is a local CosyVoice service (see `burrow/tts`): far more
//!   natural but slower than real time on older GPUs, so whole books are
//!   generated ahead in the background and played from the cache once there.
//!
//! Voice ids are `<provider>:<name>`, e.g. `edge:zh-CN-XiaoxiaoNeural`,
//! `win:Microsoft Huihui` or `cosy:default`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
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

#[derive(Clone, serde::Deserialize)]
pub struct AzureConfig {
    pub key: String,
    pub region: String,
}

impl std::fmt::Debug for AzureConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzureConfig").field("region", &self.region).finish_non_exhaustive()
    }
}

impl AzureConfig {
    pub fn from_env() -> Option<Self> {
        let key = std::env::var("AURIS_AZURE_KEY").ok().filter(|s| !s.is_empty())?;
        let region = std::env::var("AURIS_AZURE_REGION").ok().filter(|s| !s.is_empty())?;
        Some(Self { key, region })
    }
}

/// The local CosyVoice service that narrates books ahead of time.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CosyConfig {
    pub url: String,
    /// A voice the service knows (`GET /voices`): a short clip in its `voices` folder.
    pub voice: String,
    /// A spoken instruction for the delivery; empty for the clip's own manner.
    pub style: String,
}

impl Default for CosyConfig {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:9233".into(),
            voice: "default".into(),
            style: "请用平稳、自然、娓娓道来的有声书朗读语气来念".into(),
        }
    }
}

/// Azure neural voices worth offering (all support Chinese/English mixing well;
/// the Multilingual ones switch language mid-sentence).
const AZURE_VOICES: &[(&str, Lang, &str)] = &[
    ("zh-CN-XiaoxiaoNeural", Lang::Zh, "晓晓（女，温暖）"),
    ("zh-CN-YunxiNeural", Lang::Zh, "云希（男，活泼）"),
    ("zh-CN-YunjianNeural", Lang::Zh, "云健（男，沉稳）"),
    ("zh-CN-XiaoyiNeural", Lang::Zh, "晓伊（女，轻快）"),
    ("zh-CN-XiaoxiaoMultilingualNeural", Lang::Zh, "晓晓 多语言（中英混读）"),
    ("en-US-AvaMultilingualNeural", Lang::En, "Ava Multilingual (US, female)"),
    ("en-US-AndrewMultilingualNeural", Lang::En, "Andrew Multilingual (US, male)"),
    ("en-US-EmmaNeural", Lang::En, "Emma (US, female)"),
    ("en-GB-SoniaNeural", Lang::En, "Sonia (UK, female)"),
    ("ja-JP-NanamiNeural", Lang::Ja, "七海（女）"),
    ("ja-JP-KeitaNeural", Lang::Ja, "圭太（男）"),
];

/// Edge Read Aloud voices (the non-Multilingual subset of the Azure ones).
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
    azure: Option<AzureConfig>,
    cosy: CosyConfig,
    http: reqwest::Client,
    permits: Semaphore,
    inflight: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl Tts {
    pub fn new(cache_dir: PathBuf, azure: Option<AzureConfig>, cosy: CosyConfig) -> Result<Self> {
        std::fs::create_dir_all(&cache_dir)?;
        Ok(Self {
            dir: cache_dir,
            azure,
            cosy,
            http: reqwest::Client::new(),
            permits: Semaphore::new(3),
            inflight: Mutex::default(),
        })
    }

    pub fn voices(&self) -> Vec<Voice> {
        let mut out = Vec::new();
        if self.azure.is_some() {
            out.extend(AZURE_VOICES.iter().map(|(id, lang, name)| Voice {
                id: format!("azure:{id}"),
                lang: *lang,
                name: format!("Azure · {name}"),
            }));
        }
        out.extend(EDGE_VOICES.iter().map(|(id, lang, name)| Voice {
            id: format!("edge:{id}"),
            lang: *lang,
            name: format!("Edge · {name}"),
        }));
        out.extend(windows_voices());
        out
    }

    pub fn default_voice(&self, lang: Lang) -> String {
        if self.azure.is_some() {
            let id = match lang {
                Lang::Zh => "zh-CN-XiaoxiaoNeural",
                Lang::En => "en-US-AvaMultilingualNeural",
                Lang::Ja => "ja-JP-NanamiNeural",
            };
            return format!("azure:{id}");
        }
        let id = match lang {
            Lang::Zh => "zh-CN-XiaoxiaoNeural",
            Lang::En => "en-US-AvaNeural",
            Lang::Ja => "ja-JP-NanamiNeural",
        };
        format!("edge:{id}")
    }

    /// The offline voice to fall back on when an online one fails.
    fn windows_default(lang: Lang) -> Option<String> {
        let preferred = match lang {
            Lang::Zh => "Microsoft Huihui",
            Lang::En => "Microsoft Zira",
            Lang::Ja => "Microsoft Haruka",
        };
        let voices = windows_voices();
        voices
            .iter()
            .find(|v| v.id == format!("win:{preferred}"))
            .or_else(|| voices.iter().find(|v| v.lang == lang))
            .map(|v| v.id.clone())
    }

    /// The narrator's voice id.
    pub fn narrator(&self) -> String {
        format!("cosy:{}", self.cosy.voice)
    }

    pub fn narrator_style(&self) -> &str {
        &self.cosy.style
    }

    pub fn key(&self, text: &str, voice: &str) -> String {
        // The narrator's delivery instruction changes the audio as much as the voice does.
        let digest = if voice.starts_with("cosy:") && !self.cosy.style.is_empty() {
            Sha256::digest(format!("{voice}|{}|{text}", self.cosy.style))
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

    /// Like [`Self::clip`], but falls back to an offline Windows voice when an
    /// online one fails. Returns the voice actually used.
    pub async fn clip_or_fallback(&self, text: &str, voice: &str, lang: Lang) -> Result<(Clip, String)> {
        match self.clip(text, voice).await {
            Ok(clip) => Ok((clip, voice.to_string())),
            Err(e) if !voice.starts_with("win:") => {
                let Some(fallback) = Self::windows_default(lang) else { return Err(e) };
                tracing::warn!("{voice} failed, falling back to {fallback}: {e:#}");
                Ok((self.clip(text, &fallback).await?, fallback))
            }
            Err(e) => Err(e),
        }
    }

    async fn clip_locked(&self, key: &str, text: &str, voice: &str) -> Result<Clip> {
        if let Some(clip) = self.cached(text, voice) {
            return Ok(clip);
        }
        let (provider, name) = voice.split_once(':').ok_or_else(|| anyhow!("bad voice id {voice}"))?;
        // The narrator is slow and serialized by the service itself; it must not
        // hold up the fast voices' permits.
        let _permit = if provider == "cosy" { None } else { Some(self.permits.acquire().await?) };
        let (bytes, ext) = match provider {
            "cosy" => (cosy_synth(&self.http, &self.cosy, text, name).await?, "wav"),
            "edge" => {
                let (text, name) = (text.to_string(), name.to_string());
                (tokio::task::spawn_blocking(move || edge_synth(&text, &name)).await??, "mp3")
            }
            "azure" => {
                let cfg = self.azure.as_ref().ok_or_else(|| anyhow!("Azure Speech is not configured"))?;
                (azure_synth(&self.http, cfg, text, name).await?, "mp3")
            }
            "win" => {
                let (text, name) = (text.to_string(), name.to_string());
                (tokio::task::spawn_blocking(move || windows_synth(&text, &name)).await??, "wav")
            }
            other => bail!("unknown TTS provider {other}"),
        };
        write_atomic(&self.dir.join(format!("{key}.{ext}")), &bytes)?;
        Ok(Clip { key: key.to_string(), ext })
    }

    /// Whether the narrator service is up and has its voice.
    pub async fn narrator_ready(&self) -> Result<()> {
        check_cosy(&self.http, &self.cosy).await.map(|_| ())
    }
}

/// The voices a CosyVoice service offers; fails if it is down or lacks the configured voice.
pub async fn test_cosy(cfg: &CosyConfig) -> Result<Vec<String>> {
    check_cosy(&reqwest::Client::new(), cfg).await
}

/// Synthesizes a short phrase to check an Azure key and region.
pub async fn test_azure(cfg: &AzureConfig) -> Result<()> {
    let audio = azure_synth(&reqwest::Client::new(), cfg, "测试", "zh-CN-XiaoxiaoNeural").await?;
    if audio.is_empty() {
        bail!("Azure Speech returned no audio");
    }
    Ok(())
}

async fn check_cosy(http: &reqwest::Client, cfg: &CosyConfig) -> Result<Vec<String>> {
    let voices: Vec<String> = serde_json::from_slice(
        &http
            .get(format!("{}/voices", cfg.url.trim_end_matches('/')))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .context("CosyVoice service is not running")?
            .error_for_status()?
            .bytes()
            .await?,
    )?;
    if !voices.contains(&cfg.voice) {
        bail!("CosyVoice has no voice {:?} (it has {})", cfg.voice, voices.join(", "));
    }
    Ok(voices)
}

async fn cosy_synth(http: &reqwest::Client, cfg: &CosyConfig, text: &str, voice: &str) -> Result<Vec<u8>> {
    let body = serde_json::json!({ "text": text, "voice": voice, "speed": 1.0, "style": cfg.style });
    let resp = http
        .post(format!("{}/tts", cfg.url.trim_end_matches('/')))
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&body)?)
        // A long sentence takes a minute or more on an older GPU.
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .context("CosyVoice request")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("CosyVoice returned HTTP {status}: {}", resp.text().await.unwrap_or_default());
    }
    Ok(resp.bytes().await?.to_vec())
}

fn edge_synth(text: &str, voice: &str) -> Result<Vec<u8>> {
    use msedge_tts::tts::{SpeechConfig, client::connect};
    let config = SpeechConfig {
        voice_name: voice.to_string(),
        audio_format: "audio-24khz-48kbitrate-mono-mp3".into(),
        pitch: 0,
        rate: 0,
        volume: 0,
    };
    let audio = connect()
        .and_then(|mut c| c.synthesize(&escape_xml(text), &config))
        .map_err(|e| anyhow!("Edge TTS: {e}"))?;
    if audio.audio_bytes.is_empty() {
        bail!("Edge TTS returned no audio");
    }
    Ok(audio.audio_bytes)
}

fn write_atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = p.with_extension("part");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, p)?;
    Ok(())
}

async fn azure_synth(http: &reqwest::Client, cfg: &AzureConfig, text: &str, voice: &str) -> Result<Vec<u8>> {
    let lang = voice.splitn(3, '-').take(2).collect::<Vec<_>>().join("-");
    let ssml = format!(
        "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='{lang}'>\
         <voice name='{voice}'>{}</voice></speak>",
        escape_xml(text)
    );
    let url = format!("https://{}.tts.speech.microsoft.com/cognitiveservices/v1", cfg.region);
    let resp = http
        .post(url)
        .header("Ocp-Apim-Subscription-Key", &cfg.key)
        .header("Content-Type", "application/ssml+xml")
        .header("X-Microsoft-OutputFormat", "audio-24khz-48kbitrate-mono-mp3")
        .header("User-Agent", "auris")
        .body(ssml)
        .send()
        .await
        .context("Azure Speech request")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("Azure Speech returned HTTP {status}: {}", resp.text().await.unwrap_or_default());
    }
    Ok(resp.bytes().await?.to_vec())
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

#[cfg(windows)]
fn windows_voices() -> Vec<Voice> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    let Ok(all) = SpeechSynthesizer::AllVoices() else { return Vec::new() };
    let mut out = Vec::new();
    for v in all {
        let (Ok(name), Ok(lang)) = (v.DisplayName(), v.Language()) else { continue };
        let Some(lang) = Lang::from_code(&lang.to_string()) else { continue };
        let name = name.to_string();
        out.push(Voice { id: format!("win:{name}"), lang, name: format!("Windows · {name}") });
    }
    out
}

#[cfg(not(windows))]
fn windows_voices() -> Vec<Voice> {
    Vec::new()
}

#[cfg(windows)]
fn windows_synth(text: &str, voice: &str) -> Result<Vec<u8>> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    use windows::Storage::Streams::DataReader;
    use windows::core::HSTRING;

    let synth = SpeechSynthesizer::new()?;
    let found = SpeechSynthesizer::AllVoices()?
        .into_iter()
        .find(|v| v.DisplayName().is_ok_and(|n| n.to_string() == voice))
        .ok_or_else(|| anyhow!("Windows voice {voice} is not installed"))?;
    synth.SetVoice(&found)?;
    let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
    let size = u32::try_from(stream.Size()?)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.join()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf)?;
    Ok(buf)
}

#[cfg(not(windows))]
fn windows_synth(_text: &str, _voice: &str) -> Result<Vec<u8>> {
    bail!("Windows voices are only available on Windows")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_voice_synthesizes() {
        let voices = windows_voices();
        let zh = voices.iter().find(|v| v.lang == Lang::Zh).expect("a Chinese Windows voice");
        let wav = windows_synth("你好，这是一个测试。", zh.id.trim_start_matches("win:")).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert!(wav.len() > 10_000);
    }

    /// Needs the network; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn edge_voice_synthesizes() {
        let mp3 = edge_synth("你好，这是一个“测试” & <示例>。", "zh-CN-XiaoxiaoNeural").unwrap();
        assert!(mp3.len() > 5_000);
    }

    #[test]
    fn narrator_style_changes_the_key() {
        let dir = std::env::temp_dir();
        let a = Tts::new(dir.clone(), None, CosyConfig::default()).unwrap();
        let b = Tts::new(dir, None, CosyConfig { style: String::new(), ..CosyConfig::default() }).unwrap();
        assert_ne!(a.key("你好", "cosy:default"), b.key("你好", "cosy:default"));
        assert_eq!(a.key("你好", "edge:x"), b.key("你好", "edge:x"));
    }
}

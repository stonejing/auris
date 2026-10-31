//! Text-to-speech providers and the on-disk audio cache.
//!
//! Providers:
//! - `win`: the speech voices built into Windows (offline, no setup).
//! - `azure`: Azure AI Speech neural voices via the official REST API; needs
//!   `AURIS_AZURE_KEY` and `AURIS_AZURE_REGION`.
//!
//! Voice ids are `<provider>:<name>`, e.g. `win:Microsoft Huihui` or
//! `azure:zh-CN-XiaoxiaoNeural`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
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

/// Synthesizes into a content-addressed cache; concurrent requests for the
/// same clip are coalesced.
pub struct Tts {
    dir: PathBuf,
    azure: Option<AzureConfig>,
    http: reqwest::Client,
    permits: Semaphore,
    inflight: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl Tts {
    pub fn new(cache_dir: PathBuf, azure: Option<AzureConfig>) -> Result<Self> {
        std::fs::create_dir_all(&cache_dir)?;
        Ok(Self {
            dir: cache_dir,
            azure,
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
            .unwrap_or_else(|| format!("win:{preferred}"))
    }

    pub fn key(text: &str, voice: &str) -> String {
        let digest = Sha256::digest(format!("{voice}|{text}"));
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

    pub async fn clip(&self, text: &str, voice: &str) -> Result<Clip> {
        let key = Self::key(text, voice);
        let lock = self.inflight.lock().await.entry(key.clone()).or_default().clone();
        let guard = lock.lock().await;
        let result = self.clip_locked(&key, text, voice).await;
        drop(guard);
        self.inflight.lock().await.remove(&key);
        result
    }

    async fn clip_locked(&self, key: &str, text: &str, voice: &str) -> Result<Clip> {
        for ext in ["mp3", "wav"] {
            if self.dir.join(format!("{key}.{ext}")).is_file() {
                return Ok(Clip { key: key.to_string(), ext });
            }
        }
        let _permit = self.permits.acquire().await?;
        let (provider, name) = voice.split_once(':').ok_or_else(|| anyhow!("bad voice id {voice}"))?;
        let (bytes, ext) = match provider {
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
}

//! Takes the narrator's audio to Auris Cloud (docs/sync-design.md §5), so the
//! web app and the phone can play it: what has been narrated of the queued
//! books goes up as MP3, a little at a time. Apart from the sync loop, because
//! a book's worth takes hours and positions must not wait behind it.

use std::collections::HashSet;
use std::io::Cursor;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use auris_core::store::timestamp;
use auris_core::tts::Clip;
use auris_proto::{Change, ClipKeys, Narrator, Push};
use mp3lame_encoder::{Bitrate, Builder, FlushGap, MonoPcm, Quality, max_required_buffer_size};
use serde::Serialize;

use crate::AppState;
use crate::sync::{Books, Round};

/// How often to look for newly narrated sentences.
const PERIOD: Duration = Duration::from_secs(300);
/// Clips asked about at a time.
const BATCH: usize = 1000;
/// The format of the Edge voices: clips of the same format can be joined end to end.
const SAMPLE_RATE: u32 = 24_000;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ClipStatus {
    /// Clips of the queued books known to be on the cloud.
    pub on_cloud: usize,
    /// Clips still to go.
    pub waiting: usize,
    pub error: Option<String>,
}

/// What this run has learned about one cloud account.
#[derive(Default)]
struct Uploads {
    account: Option<(String, String)>,
    /// Clips that need no sending: there already, or unreadable here.
    done: HashSet<String>,
    /// The narrator the cloud was last told about.
    told: Option<Narrator>,
}

pub async fn run(s: Arc<AppState>) {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build().expect("http client");
    let mut uploads = Uploads::default();
    loop {
        let cloud = s.cloud.read().unwrap().clone();
        if let Some(cloud) = cloud {
            let account = Some((cloud.url.clone(), cloud.user.clone()));
            if uploads.account != account {
                uploads = Uploads { account, ..Uploads::default() };
            }
            let round = Round { s: &s, http: &http, cloud: &cloud };
            let result = uploads.pass(&round).await;
            let mut status = s.clip_status.lock().unwrap();
            status.error = result.as_ref().err().map(|e| format!("{e:#}"));
            if let Err(e) = result {
                tracing::warn!("narration upload: {e:#}");
            }
        } else {
            *s.clip_status.lock().unwrap() = ClipStatus::default();
        }
        tokio::time::sleep(PERIOD).await;
    }
}

impl Uploads {
    async fn pass(&mut self, round: &Round<'_>) -> Result<()> {
        let s = round.s;
        let narrator = Narrator { voice: s.tts.narrator(), engine: s.tts.narrator_engine().into(), style: s.tts.narrator_style().into() };
        let st = s.clone();
        let voice = narrator.voice.clone();
        let clips = tokio::task::spawn_blocking(move || narrated_clips(&st, &voice)).await??;
        let total = clips.len();
        let mut waiting: Vec<Clip> = clips.into_iter().filter(|c| !self.done.contains(&c.key)).collect();
        self.report(s, total, waiting.len());
        while !waiting.is_empty() {
            let rest = waiting.split_off(waiting.len().min(BATCH));
            let keys = waiting.iter().map(|c| c.key.clone()).collect();
            let req = round.http.post(round.url("/sync/clips/missing")).json(&ClipKeys { keys });
            let missing: ClipKeys = round.send(req).await?.json().await?;
            // After the first answer, so a cloud that cannot take clips is told nothing.
            self.tell(round, &narrator).await?;
            let missing: HashSet<String> = missing.keys.into_iter().collect();
            let left = rest.len();
            for (i, clip) in waiting.iter().enumerate() {
                if missing.contains(&clip.key) {
                    self.send(round, clip).await?;
                }
                self.done.insert(clip.key.clone());
                self.report(s, total, left + waiting.len() - i - 1);
            }
            waiting = rest;
        }
        Ok(())
    }

    fn report(&self, s: &AppState, total: usize, waiting: usize) {
        let mut status = s.clip_status.lock().unwrap();
        status.on_cloud = total - waiting;
        status.waiting = waiting;
    }

    /// Has the cloud look for this narrator's clips, unless it already does.
    async fn tell(&mut self, round: &Round<'_>, narrator: &Narrator) -> Result<()> {
        if self.told.as_ref() == Some(narrator) {
            return Ok(());
        }
        let change = Change::Setting { key: "narrator".into(), value: serde_json::to_value(narrator)?, at: timestamp() };
        round.send(round.http.post(round.url("/sync/push")).json(&Push { changes: vec![change] })).await?;
        self.told = Some(narrator.clone());
        Ok(())
    }

    /// Sends a clip. One that cannot be read is left out, not retried forever.
    async fn send(&self, round: &Round<'_>, clip: &Clip) -> Result<()> {
        let path = round.s.tts.clip_path(clip);
        let mp3 = tokio::task::spawn_blocking(move || std::fs::read(&path).map_err(anyhow::Error::from).and_then(|wav| to_mp3(&wav))).await?;
        match mp3 {
            Ok(mp3) => {
                round.send(round.http.put(round.url(&format!("/sync/clips/{}.mp3", clip.key))).body(mp3)).await?;
            }
            Err(e) => tracing::warn!("narration upload: skipped {}: {e:#}", clip.key),
        }
        Ok(())
    }
}

/// The narrator's clips of the queued books that are done, each once. Books
/// without a uuid cannot be on the cloud.
fn narrated_clips(s: &AppState, voice: &str) -> Result<Vec<Clip>> {
    let books = Books::new(&s.books()?);
    let sentences = {
        let store = s.store.lock().unwrap();
        let mut all = Vec::new();
        for p in store.pregen_queue()? {
            if books.uid_of.contains_key(&p.book) {
                all.extend(store.speakable(&p.book)?);
            }
        }
        all
    };
    let mut seen = HashSet::new();
    Ok(sentences
        .iter()
        .filter_map(|(_, text)| s.tts.cached(text, voice))
        .filter(|c| c.ext == "wav" && seen.insert(c.key.clone()))
        .collect())
}

/// A clip from Lark, as the same MP3 the Edge voices are: a tenth of the size,
/// and what the phone plays natively.
fn to_mp3(wav: &[u8]) -> Result<Vec<u8>> {
    let reader = hound::WavReader::new(Cursor::new(wav))?;
    let spec = reader.spec();
    if spec.sample_format != hound::SampleFormat::Int || spec.bits_per_sample != 16 {
        return Err(anyhow!("not 16-bit audio: {spec:?}"));
    }
    let samples = reader.into_samples::<i16>().collect::<Result<Vec<i16>, _>>()?;
    let channels = spec.channels.max(1) as usize;
    let mono: Vec<i16> = if channels == 1 {
        samples
    } else {
        samples.chunks_exact(channels).map(|f| (f.iter().map(|&x| i32::from(x)).sum::<i32>() / channels as i32) as i16).collect()
    };
    let lame = |e: mp3lame_encoder::BuildError| anyhow!("LAME: {e:?}");
    let mut encoder = Builder::new()
        .ok_or_else(|| anyhow!("LAME did not start"))?
        .with_num_channels(1)
        .map_err(lame)?
        .with_sample_rate(spec.sample_rate)
        .map_err(lame)?
        .with_output_sample_rate(NonZeroU32::new(SAMPLE_RATE))
        .map_err(lame)?
        .with_brate(Bitrate::Kbps48)
        .map_err(lame)?
        .with_quality(Quality::Good)
        .map_err(lame)?
        .build()
        .map_err(lame)?;
    let mut out = Vec::with_capacity(max_required_buffer_size(mono.len()));
    encoder.encode_to_vec(MonoPcm(&mono), &mut out).map_err(|e| anyhow!("LAME: {e:?}"))?;
    out.reserve(max_required_buffer_size(0));
    encoder.flush_to_vec::<FlushGap>(&mut out).map_err(|e| anyhow!("LAME: {e:?}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, secs: f32) -> Vec<u8> {
        let spec = hound::WavSpec { channels, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut out = Cursor::new(Vec::new());
        let mut w = hound::WavWriter::new(&mut out, spec).unwrap();
        for i in 0..(rate as f32 * secs) as u32 {
            let v = ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 8000.0) as i16;
            for _ in 0..channels {
                w.write_sample(v).unwrap();
            }
        }
        w.finalize().unwrap();
        out.into_inner()
    }

    /// What Lark's engines give (24 kHz, 48 kHz) comes out the same size: 48 kbps is 6000 bytes a second.
    #[test]
    fn lark_audio_becomes_mp3() {
        for (rate, channels) in [(24_000, 1), (48_000, 1), (48_000, 2)] {
            let mp3 = to_mp3(&wav(rate, channels, 2.0)).unwrap();
            assert_eq!(mp3[0], 0xFF, "{rate} {channels}");
            assert_eq!(mp3[1] & 0xE0, 0xE0, "{rate} {channels}");
            assert!((10_000..14_000).contains(&mp3.len()), "{rate} {channels}: {}", mp3.len());
        }
    }

    #[test]
    fn what_is_not_audio_is_an_error() {
        assert!(to_mp3(b"not a wav file").is_err());
    }
}

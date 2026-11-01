//! Background narration: walks the queued books and has the local CosyVoice
//! service read every sentence into the audio cache, so playback can use it
//! instead of the fast voice. One sentence at a time, starting from where you
//! are listening, so the part you will hear next is ready first.

use std::sync::Arc;
use std::time::{Duration, Instant};

use auris_core::calibre::BookKey;
use serde::Serialize;

use crate::AppState;

/// What the narrator is doing right now (in memory; the queue itself is in the database).
#[derive(Debug, Clone, Default, Serialize)]
pub struct NarratorStatus {
    /// `None` until the service was first checked.
    pub online: Option<bool>,
    /// Why it is offline.
    pub error: Option<String>,
    /// The book being narrated.
    pub book: Option<BookKey>,
    /// Seconds of work per sentence, smoothed; for the time estimate.
    pub secs_per_sentence: Option<f64>,
}

const RETRY: Duration = Duration::from_secs(30);

pub async fn run(state: Arc<AppState>) {
    loop {
        let next = state.store.lock().unwrap().pregen_queue().map(|q| q.into_iter().find(|p| p.done_at.is_none()));
        let book = match next {
            Ok(Some(p)) => p.book,
            Ok(None) => {
                state.narrator.lock().unwrap().book = None;
                state.pregen_wake.notified().await;
                continue;
            }
            Err(e) => {
                tracing::error!("pregen queue: {e:#}");
                tokio::time::sleep(RETRY).await;
                continue;
            }
        };
        if let Err(e) = state.tts.narrator_ready().await {
            {
                let mut st = state.narrator.lock().unwrap();
                if st.online != Some(false) {
                    tracing::warn!("narrator offline: {e:#}");
                }
                st.online = Some(false);
                st.error = Some(format!("{e:#}"));
                st.book = None;
            }
            // Wake early if the queue changes, so a removed book stops showing as waiting.
            let _ = tokio::time::timeout(RETRY, state.pregen_wake.notified()).await;
            continue;
        }
        {
            let mut st = state.narrator.lock().unwrap();
            st.online = Some(true);
            st.error = None;
            st.book = Some(book.clone());
        }
        match narrate_book(&state, &book).await {
            Ok(true) => {
                tracing::info!("narrated all of book {book}");
                if let Err(e) = state.store.lock().unwrap().set_pregen_done(&book, true) {
                    tracing::error!("pregen done: {e:#}");
                }
            }
            Ok(false) => {} // removed from the queue, or the service went away; look again
            Err(e) => {
                tracing::error!("narrating book {book}: {e:#}");
                tokio::time::sleep(RETRY).await;
            }
        }
    }
}

/// Narrates what is missing. `Ok(true)` once a full pass is through; a sentence
/// the service rejects is left to the fast voice rather than retried forever.
async fn narrate_book(state: &Arc<AppState>, book: &BookKey) -> anyhow::Result<bool> {
    let (sentences, from) = {
        let store = state.store.lock().unwrap();
        (store.speakable(book)?, store.progress(book)?.map(|p| p.seq).unwrap_or(0))
    };
    if sentences.is_empty() {
        // Not imported yet; the enqueue endpoint imports first, so this is a book that failed to.
        anyhow::bail!("book {book} has no text");
    }
    let voice = state.tts.narrator();
    // From the current position to the end, then the beginning.
    let start = sentences.partition_point(|(seq, _)| *seq < from);
    let order = sentences[start..].iter().chain(&sentences[..start]);
    let mut skipped = 0;
    for (seq, text) in order {
        if state.tts.cached(text, &voice).is_some() {
            continue;
        }
        if state.store.lock().unwrap().pregen(book)?.is_none() {
            return Ok(false);
        }
        let started = Instant::now();
        match state.tts.clip(text, &voice).await {
            Ok(_) => {
                let took = started.elapsed().as_secs_f64();
                let mut st = state.narrator.lock().unwrap();
                st.secs_per_sentence = Some(st.secs_per_sentence.map_or(took, |avg| avg * 0.9 + took * 0.1));
            }
            Err(e) => {
                // A service that went away ends this pass; one odd sentence is skipped.
                if state.tts.narrator_ready().await.is_err() {
                    tracing::warn!("narrator went away at book {book} sentence {seq}: {e:#}");
                    return Ok(false);
                }
                tracing::warn!("narrator skipped book {book} sentence {seq}: {e:#}");
                skipped += 1;
            }
        }
    }
    if skipped > 0 {
        tracing::warn!("book {book}: {skipped} sentences left to the fast voice");
    }
    Ok(true)
}

//! What the desktop app, Auris Cloud and the other clients say to each other
//! (see docs/sync-design.md). Books are named by Calibre's uuid (`uid`) here,
//! never by a library-local id; times are RFC 3339 in UTC (`…Z`), which sort
//! as strings.

use serde::{Deserialize, Serialize};

/// `POST /api/auth/login`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Login {
    pub username: String,
    pub password: String,
    /// Shown in the list of devices, e.g. "Windows 台式机".
    pub device: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginReply {
    /// Sent back as `Authorization: Bearer <token>`.
    pub token: String,
    pub device_id: String,
}

/// `PUT /api/sync/books/{uid}`: a book's text as the desktop app cleaned it.
/// The cloud keeps only the latest `rev`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishBook {
    pub uid: String,
    /// Changes whenever the sentences do; same text, same rev.
    pub rev: String,
    pub meta: BookMeta,
    pub chapters: Vec<PublishChapter>,
    pub segments: Vec<PublishSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookMeta {
    pub title: String,
    pub authors: Vec<String>,
    pub languages: Vec<String>,
    pub tags: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    /// Calibre's "date added".
    pub added: String,
    pub description: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishChapter {
    pub idx: i64,
    pub title: String,
    pub first_seq: i64,
    pub count: i64,
    pub level: i64,
    /// The chapter exactly as the desktop app's `/chapters/{idx}` serves it
    /// (paragraphs, sentences, readings), so the cloud needs no text tools.
    pub view: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishSegment {
    pub seq: i64,
    pub chapter: i64,
    pub raw: String,
    /// What is spoken; empty for a picture.
    pub tts: String,
    /// The language it is spoken in (a kanji-only line of a Japanese book is `ja`).
    pub lang: String,
}

/// `GET /api/sync/books`: what the cloud holds, to see what needs publishing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShelfEntry {
    pub uid: String,
    pub rev: String,
    pub has_cover: bool,
}

/// `POST /api/sync/clips/missing`, both ways: the narrated clips a device has,
/// and the ones among them the cloud lacks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClipKeys {
    pub keys: Vec<String>,
}

/// Who narrates, as the `narrator` setting: with these the cloud works out the
/// clip of any sentence by itself (`auris_core::tts::clip_key`), so narration
/// keeps working when a new rev of a book moves its sentences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Narrator {
    /// The voice id, e.g. `cosy:default`.
    pub voice: String,
    pub engine: String,
    pub style: String,
}

/// A piece of shared state. Every kind but `Book` can be written by any
/// device; the one with the latest `at` wins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    /// Where the book was last listened to. `anchor` is the sentence's text, to
    /// find it again in another `rev`.
    Progress {
        uid: String,
        rev: String,
        seq: i64,
        anchor: String,
        /// The device that listened; filled in by the cloud.
        #[serde(default)]
        device: String,
        at: String,
    },
    Note {
        /// Made by the device that wrote the note, so offline notes never clash.
        id: String,
        uid: String,
        rev: String,
        seq: i64,
        /// The text of sentence `seq`, like a position's.
        #[serde(default)]
        anchor: String,
        quote: String,
        note: String,
        created_at: String,
        at: String,
        #[serde(default)]
        deleted: bool,
    },
    /// The book's own speaking rate; `None` follows the settings.
    Rate { uid: String, rate: Option<f64>, at: String },
    /// A synced setting. `settings` holds the voices, rate and narrator switch.
    Setting { key: String, value: serde_json::Value, at: String },
    /// A book was published (or taken off the shelf); only the desktop app sends these.
    Book {
        uid: String,
        rev: String,
        title: String,
        #[serde(default)]
        removed: bool,
    },
}

/// `POST /api/sync/push`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Push {
    pub changes: Vec<Change>,
}

/// `GET /api/sync/changes?since=<cursor>`: the current state of everything
/// written after `since`, oldest first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Changes {
    pub changes: Vec<Change>,
    /// Where the next pull starts.
    pub cursor: i64,
    /// There is more after `cursor`: pull again.
    pub more: bool,
}

/// `GET /api/capabilities`: what this server can do, so one web interface
/// serves both the desktop app and the cloud.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capabilities {
    /// "desktop" or "cloud".
    pub kind: String,
    /// Calibre libraries, rescans, papers, Happy Path, Lark and the narrator.
    pub desktop: bool,
    /// Requests need a device token (or the login cookie).
    pub login: bool,
}

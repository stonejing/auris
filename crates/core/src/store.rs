//! Auris's own SQLite database: imported text, progress and settings.

use std::path::Path;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::clean::{self, Lang};
use crate::epub::BlockKind;

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChapterInfo {
    pub idx: i64,
    pub title: String,
    pub first_seq: i64,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Segment {
    pub seq: i64,
    pub chapter: i64,
    pub para: i64,
    pub kind: BlockKind,
    pub raw: String,
    pub tts: String,
    pub lang: Lang,
    pub line_end: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub book: i64,
    pub seq: i64,
    pub chapter: i64,
    pub total: i64,
    pub updated_at: String,
}

/// A note on a passage. `seq` is the sentence the quote starts in; it keeps
/// pointing at the same text as long as the book is not re-imported with
/// different sentence boundaries.
#[derive(Debug, Clone, Serialize)]
pub struct Note {
    pub id: i64,
    pub book: i64,
    pub seq: i64,
    pub quote: String,
    pub note: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub voice_zh: Option<String>,
    pub voice_en: Option<String>,
    pub voice_ja: Option<String>,
    pub rate: f64,
    /// Play the narrator's pre-generated audio where there is some.
    pub narrated: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { voice_zh: None, voice_en: None, voice_ja: None, rate: 1.0, narrated: true }
    }
}

/// A book queued for the narrator. `done_at` is set once every sentence was
/// narrated (and cleared again if a re-import brings new text).
#[derive(Debug, Clone, Serialize)]
pub struct Pregen {
    pub book: i64,
    pub added_at: String,
    pub done_at: Option<String>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS imports(
  book INTEGER PRIMARY KEY, title TEXT NOT NULL, lang TEXT NOT NULL,
  source TEXT NOT NULL, source_size INTEGER NOT NULL, source_mtime INTEGER NOT NULL,
  cleaner INTEGER NOT NULL, total INTEGER NOT NULL, imported_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS chapters(
  book INTEGER NOT NULL, idx INTEGER NOT NULL, title TEXT NOT NULL,
  first_seq INTEGER NOT NULL, count INTEGER NOT NULL, PRIMARY KEY(book, idx)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS segments(
  book INTEGER NOT NULL, seq INTEGER NOT NULL, chapter INTEGER NOT NULL, para INTEGER NOT NULL,
  kind TEXT NOT NULL, raw TEXT NOT NULL, tts TEXT NOT NULL, lang TEXT NOT NULL, line_end INTEGER NOT NULL,
  PRIMARY KEY(book, seq)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS progress(
  book INTEGER PRIMARY KEY, seq INTEGER NOT NULL, updated_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS notes(
  id INTEGER PRIMARY KEY AUTOINCREMENT, book INTEGER NOT NULL, seq INTEGER NOT NULL,
  quote TEXT NOT NULL, note TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS notes_book ON notes(book, seq);
CREATE TABLE IF NOT EXISTS translations(
  key TEXT PRIMARY KEY, book INTEGER, seq INTEGER, text TEXT NOT NULL,
  result TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS pregen(
  book INTEGER PRIMARY KEY, added_at TEXT NOT NULL, done_at TEXT);
";

fn now() -> String {
    // RFC 3339 in UTC without pulling in a date crate.
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let (y, m, d) = civil_from_days(days);
    let rem = secs % 86_400;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Howard Hinnant's days → civil date.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn lang_of(s: &str) -> Lang {
    Lang::from_code(s).unwrap_or(Lang::Zh)
}

fn kind_of(s: &str) -> BlockKind {
    if s == "heading" { BlockKind::Heading } else { BlockKind::Para }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// The source an import was made from, if it is current for this cleaner version.
    pub fn imported_source(&self, book: i64) -> Result<Option<Source>> {
        Ok(self
            .conn
            .query_row(
                "SELECT source, source_size, source_mtime FROM imports WHERE book = ?1 AND cleaner = ?2",
                params![book, clean::VERSION],
                |r| Ok(Source { path: r.get(0)?, size: r.get(1)?, mtime: r.get(2)? }),
            )
            .optional()?)
    }

    pub fn save_import(&mut self, book: i64, title: &str, lang: Lang, source: &Source, chapters: &[clean::Chapter]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM segments WHERE book = ?1", [book])?;
        tx.execute("DELETE FROM chapters WHERE book = ?1", [book])?;
        let mut seq: i64 = 0;
        {
            let mut ins_ch = tx.prepare("INSERT INTO chapters VALUES (?1, ?2, ?3, ?4, ?5)")?;
            let mut ins_seg = tx.prepare("INSERT INTO segments VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?;
            for (ci, ch) in chapters.iter().enumerate() {
                let first = seq;
                for (pi, p) in ch.paras.iter().enumerate() {
                    let kind = if p.kind == BlockKind::Heading { "heading" } else { "para" };
                    for s in &p.sentences {
                        ins_seg.execute(params![book, seq, ci as i64, pi as i64, kind, s.raw, s.tts, s.lang.code(), s.line_end])?;
                        seq += 1;
                    }
                }
                ins_ch.execute(params![book, ci as i64, ch.title, first, seq - first])?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO imports VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![book, title, lang.code(), source.path, source.size, source.mtime, clean::VERSION, seq, now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn outline(&self, book: i64) -> Result<Vec<ChapterInfo>> {
        let mut stmt = self.conn.prepare_cached("SELECT idx, title, first_seq, count FROM chapters WHERE book = ?1 ORDER BY idx")?;
        let rows = stmt.query_map([book], |r| {
            Ok(ChapterInfo { idx: r.get(0)?, title: r.get(1)?, first_seq: r.get(2)?, count: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn segments_where(&self, sql_tail: &str, p: impl rusqlite::Params) -> Result<Vec<Segment>> {
        let sql = format!("SELECT seq, chapter, para, kind, raw, tts, lang, line_end FROM segments WHERE {sql_tail}");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(p, |r| {
            Ok(Segment {
                seq: r.get(0)?,
                chapter: r.get(1)?,
                para: r.get(2)?,
                kind: kind_of(&r.get::<_, String>(3)?),
                raw: r.get(4)?,
                tts: r.get(5)?,
                lang: lang_of(&r.get::<_, String>(6)?),
                line_end: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every non-empty TTS text of a book, in reading order.
    pub fn spoken_texts(&self, book: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare_cached("SELECT tts FROM segments WHERE book = ?1 AND tts <> '' ORDER BY seq")?;
        let rows = stmt.query_map([book], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Rows in the translation cache.
    pub fn translation_count(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM translations", [], |r| r.get(0))?)
    }

    pub fn chapter(&self, book: i64, idx: i64) -> Result<Vec<Segment>> {
        self.segments_where("book = ?1 AND chapter = ?2 ORDER BY seq", params![book, idx])
    }

    pub fn segment(&self, book: i64, seq: i64) -> Result<Option<Segment>> {
        Ok(self.segments_where("book = ?1 AND seq = ?2", params![book, seq])?.into_iter().next())
    }

    /// The sentences that have something to say, as `(seq, tts text)`.
    pub fn speakable(&self, book: i64) -> Result<Vec<(i64, String)>> {
        let mut stmt = self.conn.prepare_cached("SELECT seq, tts FROM segments WHERE book = ?1 AND tts <> '' ORDER BY seq")?;
        let rows = stmt.query_map([book], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Queued books, oldest first.
    pub fn pregen_queue(&self) -> Result<Vec<Pregen>> {
        let mut stmt = self.conn.prepare_cached("SELECT book, added_at, done_at FROM pregen ORDER BY added_at, book")?;
        let rows = stmt.query_map([], |r| Ok(Pregen { book: r.get(0)?, added_at: r.get(1)?, done_at: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn pregen(&self, book: i64) -> Result<Option<Pregen>> {
        Ok(self.pregen_queue()?.into_iter().find(|p| p.book == book))
    }

    pub fn add_pregen(&self, book: i64) -> Result<()> {
        self.conn.execute("INSERT OR IGNORE INTO pregen VALUES (?1, ?2, NULL)", params![book, now()])?;
        Ok(())
    }

    pub fn remove_pregen(&self, book: i64) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM pregen WHERE book = ?1", [book])? > 0)
    }

    pub fn set_pregen_done(&self, book: i64, done: bool) -> Result<()> {
        let at = done.then(now);
        self.conn.execute("UPDATE pregen SET done_at = ?2 WHERE book = ?1", params![book, at])?;
        Ok(())
    }

    pub fn progress(&self, book: i64) -> Result<Option<Progress>> {
        Ok(self.all_progress(Some(book))?.into_iter().next())
    }

    pub fn all_progress(&self, book: Option<i64>) -> Result<Vec<Progress>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.book, p.seq, COALESCE(s.chapter, 0), COALESCE(i.total, 0), p.updated_at
             FROM progress p
             LEFT JOIN segments s ON s.book = p.book AND s.seq = p.seq
             LEFT JOIN imports i ON i.book = p.book
             WHERE ?1 IS NULL OR p.book = ?1
             ORDER BY p.updated_at DESC",
        )?;
        let rows = stmt.query_map([book], |r| {
            Ok(Progress { book: r.get(0)?, seq: r.get(1)?, chapter: r.get(2)?, total: r.get(3)?, updated_at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_progress(&self, book: i64, seq: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO progress VALUES (?1, ?2, ?3) ON CONFLICT(book) DO UPDATE SET seq = ?2, updated_at = ?3",
            params![book, seq, now()],
        )?;
        Ok(())
    }

    pub fn notes(&self, book: i64) -> Result<Vec<Note>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, book, seq, quote, note, created_at FROM notes WHERE book = ?1 ORDER BY seq, id",
        )?;
        let rows = stmt.query_map([book], |r| {
            Ok(Note { id: r.get(0)?, book: r.get(1)?, seq: r.get(2)?, quote: r.get(3)?, note: r.get(4)?, created_at: r.get(5)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_note(&self, book: i64, seq: i64, quote: &str, note: &str) -> Result<Note> {
        let created_at = now();
        self.conn.execute(
            "INSERT INTO notes (book, seq, quote, note, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![book, seq, quote, note, created_at],
        )?;
        Ok(Note { id: self.conn.last_insert_rowid(), book, seq, quote: quote.into(), note: note.into(), created_at })
    }

    pub fn update_note(&self, id: i64, note: &str) -> Result<bool> {
        Ok(self.conn.execute("UPDATE notes SET note = ?2 WHERE id = ?1", params![id, note])? > 0)
    }

    pub fn delete_note(&self, id: i64) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])? > 0)
    }

    /// A cached translation (JSON as returned to the client), keyed by [`crate::translate::cache_key`].
    pub fn translation(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT result FROM translations WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn save_translation(&self, key: &str, book: Option<i64>, seq: Option<i64>, text: &str, result: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO translations VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![key, book, seq, text, result, now()],
        )?;
        Ok(())
    }

    pub fn settings(&self) -> Result<Settings> {
        let json: Option<String> =
            self.conn.query_row("SELECT value FROM settings WHERE key = 'settings'", [], |r| r.get(0)).optional()?;
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    pub fn set_settings(&self, s: &Settings) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO settings VALUES ('settings', ?1)",
            [serde_json::to_string(s)?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_757), (2026, 10, 31));
    }

    #[test]
    fn import_roundtrip() {
        let dir = std::env::temp_dir().join(format!("auris-test-{}", std::process::id()));
        let mut store = Store::open(&dir.join("t.db")).unwrap();
        let chapters = vec![clean::Chapter {
            title: "第一章".into(),
            paras: vec![clean::Para { kind: BlockKind::Para, sentences: clean::split_block("你好。世界！", Lang::Zh) }],
        }];
        let src = Source { path: "a.epub".into(), size: 1, mtime: 2 };
        store.save_import(7, "书", Lang::Zh, &src, &chapters).unwrap();
        assert_eq!(store.imported_source(7).unwrap(), Some(src));
        assert_eq!(store.outline(7).unwrap()[0].count, 2);
        assert_eq!(store.segment(7, 1).unwrap().unwrap().raw, "世界！");
        store.set_progress(7, 1).unwrap();
        let p = store.progress(7).unwrap().unwrap();
        assert_eq!((p.seq, p.total), (1, 2));
        let n = store.add_note(7, 1, "世界！", "好句").unwrap();
        assert!(store.update_note(n.id, "改过").unwrap());
        assert_eq!(store.notes(7).unwrap()[0].note, "改过");
        assert!(store.delete_note(n.id).unwrap());
        assert!(store.notes(7).unwrap().is_empty());
        assert_eq!(store.speakable(7).unwrap().len(), 2);
        store.add_pregen(7).unwrap();
        store.add_pregen(7).unwrap();
        assert_eq!(store.pregen_queue().unwrap().len(), 1);
        store.set_pregen_done(7, true).unwrap();
        assert!(store.pregen(7).unwrap().unwrap().done_at.is_some());
        assert!(store.remove_pregen(7).unwrap());
        assert!(store.pregen(7).unwrap().is_none());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }
}

//! Auris's own SQLite database: imported text, progress and settings.

use std::path::Path;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::calibre::BookKey;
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
    /// Depth in the table of contents: 0 for a top-level entry, 1 for a
    /// chapter inside a part, and so on.
    pub level: i64,
    /// Characters the narrator speaks in it, for an estimate of its length.
    pub chars: i64,
}

/// Seconds listened on one day (the listener's own calendar day, `YYYY-MM-DD`).
#[derive(Debug, Clone, Serialize)]
pub struct ListenDay {
    pub day: String,
    pub seconds: i64,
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
    pub book: BookKey,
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
    pub book: BookKey,
    pub seq: i64,
    pub quote: String,
    pub note: String,
    pub created_at: String,
}

/// A note on a passage of a paper (a Zotero PDF), by page.
#[derive(Debug, Clone, Serialize)]
pub struct PaperNote {
    pub id: i64,
    pub paper: String,
    pub page: i64,
    pub quote: String,
    pub note: String,
    pub created_at: String,
}

/// A word saved in the built-in vocabulary book (standalone fallback & local mirror).
#[derive(Debug, Clone, Serialize)]
pub struct VocabEntry {
    pub id: i64,
    pub term: String,
    pub lemma: String,
    pub language: String,
    pub reading: String,
    pub meaning: String,
    pub context: String,
    pub book: Option<BookKey>,
    pub book_title: String,
    pub seq: i64,
    pub created_at: String,
}

/// A user-defined pronunciation override applied to TTS text before synthesis.
#[derive(Debug, Clone, Serialize)]
pub struct PronunciationOverride {
    pub id: i64,
    pub pattern: String,
    pub replacement: String,
    pub created_at: String,
}

/// A word looked up in a paper, with the sentence it was in; the latest lookup wins.
#[derive(Debug, Clone, Serialize)]
pub struct PaperWord {
    pub term: String,
    pub page: i64,
    pub sentence: String,
    pub meaning: String,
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
    pub book: BookKey,
    pub added_at: String,
    pub done_at: Option<String>,
}

/// Books are keyed by (library, Calibre id); see [`BookKey`].
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS imports(
  lib TEXT NOT NULL, book INTEGER NOT NULL, title TEXT NOT NULL, lang TEXT NOT NULL,
  source TEXT NOT NULL, source_size INTEGER NOT NULL, source_mtime INTEGER NOT NULL,
  cleaner INTEGER NOT NULL, total INTEGER NOT NULL, imported_at TEXT NOT NULL, PRIMARY KEY(lib, book));
CREATE TABLE IF NOT EXISTS chapters(
  lib TEXT NOT NULL, book INTEGER NOT NULL, idx INTEGER NOT NULL, title TEXT NOT NULL,
  first_seq INTEGER NOT NULL, count INTEGER NOT NULL, PRIMARY KEY(lib, book, idx)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS segments(
  lib TEXT NOT NULL, book INTEGER NOT NULL, seq INTEGER NOT NULL, chapter INTEGER NOT NULL, para INTEGER NOT NULL,
  kind TEXT NOT NULL, raw TEXT NOT NULL, tts TEXT NOT NULL, lang TEXT NOT NULL, line_end INTEGER NOT NULL,
  PRIMARY KEY(lib, book, seq)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS progress(
  lib TEXT NOT NULL, book INTEGER NOT NULL, seq INTEGER NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY(lib, book));
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS notes(
  id INTEGER PRIMARY KEY AUTOINCREMENT, book INTEGER NOT NULL, seq INTEGER NOT NULL,
  quote TEXT NOT NULL, note TEXT NOT NULL, created_at TEXT NOT NULL, lib TEXT NOT NULL DEFAULT 'main');
CREATE INDEX IF NOT EXISTS notes_lib_book ON notes(lib, book, seq);
CREATE TABLE IF NOT EXISTS translations(
  key TEXT PRIMARY KEY, book INTEGER, seq INTEGER, text TEXT NOT NULL,
  result TEXT NOT NULL, created_at TEXT NOT NULL, lib TEXT);
CREATE TABLE IF NOT EXISTS hp_pending(
  id INTEGER PRIMARY KEY AUTOINCREMENT, signal TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS pregen(
  lib TEXT NOT NULL, book INTEGER NOT NULL, added_at TEXT NOT NULL, done_at TEXT, PRIMARY KEY(lib, book));
CREATE TABLE IF NOT EXISTS book_rates(
  lib TEXT NOT NULL, book INTEGER NOT NULL, rate REAL NOT NULL, PRIMARY KEY(lib, book));
CREATE TABLE IF NOT EXISTS paper_progress(
  paper TEXT PRIMARY KEY, page INTEGER NOT NULL, updated_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS paper_notes(
  id INTEGER PRIMARY KEY AUTOINCREMENT, paper TEXT NOT NULL, page INTEGER NOT NULL,
  quote TEXT NOT NULL, note TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS paper_notes_paper ON paper_notes(paper, page);
CREATE TABLE IF NOT EXISTS sync_dirty(
  kind TEXT NOT NULL, lib TEXT NOT NULL, book INTEGER NOT NULL, ref TEXT NOT NULL, at TEXT NOT NULL,
  PRIMARY KEY(kind, lib, book, ref)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sync_kv(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS sync_books(
  lib TEXT NOT NULL, book INTEGER NOT NULL, rev TEXT NOT NULL DEFAULT '', wanted INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(lib, book));
CREATE TABLE IF NOT EXISTS listening(
  day TEXT NOT NULL, lib TEXT NOT NULL, book INTEGER NOT NULL, seconds INTEGER NOT NULL,
  PRIMARY KEY(day, lib, book)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS paper_words(
  paper TEXT NOT NULL, term TEXT NOT NULL, page INTEGER NOT NULL, sentence TEXT NOT NULL,
  meaning TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY(paper, term)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS vocab(
  id INTEGER PRIMARY KEY AUTOINCREMENT, term TEXT NOT NULL, lemma TEXT NOT NULL DEFAULT '',
  language TEXT NOT NULL DEFAULT 'en', reading TEXT NOT NULL DEFAULT '', meaning TEXT NOT NULL DEFAULT '',
  context TEXT NOT NULL DEFAULT '', lib TEXT NOT NULL DEFAULT '', book INTEGER NOT NULL DEFAULT 0,
  book_title TEXT NOT NULL DEFAULT '', seq INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL,
  UNIQUE(language, term));
CREATE TABLE IF NOT EXISTS overrides(
  id INTEGER PRIMARY KEY AUTOINCREMENT, pattern TEXT NOT NULL UNIQUE, replacement TEXT NOT NULL,
  created_at TEXT NOT NULL);
";

/// `PRAGMA user_version` once books are keyed by library.
const VERSION: i64 = 1;

/// The tables of version 0, when there was one library, that not every old
/// database has yet; created first so the migration can rely on them.
const SCHEMA_V0: &str = "
CREATE TABLE IF NOT EXISTS progress(book INTEGER PRIMARY KEY, seq INTEGER NOT NULL, updated_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS notes(
  id INTEGER PRIMARY KEY AUTOINCREMENT, book INTEGER NOT NULL, seq INTEGER NOT NULL,
  quote TEXT NOT NULL, note TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS translations(
  key TEXT PRIMARY KEY, book INTEGER, seq INTEGER, text TEXT NOT NULL,
  result TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS pregen(book INTEGER PRIMARY KEY, added_at TEXT NOT NULL, done_at TEXT);
";

/// Version 0 → 1, part one: set the old tables aside. Everything saved so far
/// belongs to the main library.
const MIGRATE_V1: &str = "
ALTER TABLE imports RENAME TO imports_v0;
ALTER TABLE chapters RENAME TO chapters_v0;
ALTER TABLE segments RENAME TO segments_v0;
ALTER TABLE progress RENAME TO progress_v0;
ALTER TABLE pregen RENAME TO pregen_v0;
DROP INDEX IF EXISTS notes_book;
ALTER TABLE notes ADD COLUMN lib TEXT NOT NULL DEFAULT 'main';
ALTER TABLE translations ADD COLUMN lib TEXT;
UPDATE translations SET lib = 'main' WHERE book IS NOT NULL;
";

/// Part two, once [`SCHEMA`] made the new tables: copy the rows over.
const COPY_V1: &str = "
INSERT INTO imports SELECT 'main', * FROM imports_v0;
INSERT INTO chapters SELECT 'main', * FROM chapters_v0;
INSERT INTO segments SELECT 'main', * FROM segments_v0;
INSERT INTO progress SELECT 'main', * FROM progress_v0;
INSERT INTO pregen SELECT 'main', * FROM pregen_v0;
DROP TABLE imports_v0;
DROP TABLE chapters_v0;
DROP TABLE segments_v0;
DROP TABLE progress_v0;
DROP TABLE pregen_v0;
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
    match s {
        "heading" => BlockKind::Heading,
        "image" => BlockKind::Image,
        _ => BlockKind::Para,
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let has_tables: bool =
            conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'imports')", [], |r| r.get(0))?;
        if version == 0 && has_tables {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(SCHEMA_V0)?;
            tx.execute_batch(MIGRATE_V1)?;
            tx.execute_batch(SCHEMA)?;
            tx.execute_batch(COPY_V1)?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
            tracing::info!("database migrated: existing books now belong to the main library");
        }
        conn.execute_batch(SCHEMA)?;
        // Added after version 1; older imports read as flat until re-imported.
        let has_level: bool =
            conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('chapters') WHERE name = 'level')", [], |r| r.get(0))?;
        if !has_level {
            conn.execute_batch("ALTER TABLE chapters ADD COLUMN level INTEGER NOT NULL DEFAULT 0")?;
        }
        // Added with syncing: a note's name on every device. Notes from before get
        // one now, and are marked for the next push.
        let has_uid: bool =
            conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('notes') WHERE name = 'uid')", [], |r| r.get(0))?;
        if !has_uid {
            conn.execute_batch(
                "ALTER TABLE notes ADD COLUMN uid TEXT;
                 UPDATE notes SET uid = lower(hex(randomblob(16)));
                 CREATE UNIQUE INDEX notes_uid ON notes(uid);
                 INSERT OR IGNORE INTO sync_dirty SELECT 'note', lib, book, uid, created_at FROM notes;",
            )?;
        }
        conn.pragma_update(None, "user_version", VERSION)?;
        Ok(Self { conn })
    }

    /// The source an import was made from, if it is current for this cleaner version.
    pub fn imported_source(&self, book: &BookKey) -> Result<Option<Source>> {
        Ok(self
            .conn
            .query_row(
                "SELECT source, source_size, source_mtime FROM imports WHERE lib = ?1 AND book = ?2 AND cleaner = ?3",
                params![book.lib, book.id, clean::VERSION],
                |r| Ok(Source { path: r.get(0)?, size: r.get(1)?, mtime: r.get(2)? }),
            )
            .optional()?)
    }

    pub fn save_import(&mut self, key: &BookKey, title: &str, lang: Lang, source: &Source, chapters: &[clean::Chapter]) -> Result<()> {
        let (lib, book) = (&key.lib, key.id);
        let tx = self.conn.transaction()?;
        // A re-import may number sentences differently (images now take a
        // place, say): remember the text that progress and notes point at.
        // `(note id, or None for the reading position; old seq; its text)`.
        let anchors: Vec<(Option<i64>, i64, String)> = tx
            .prepare(
                "SELECT NULL, p.seq, s.raw FROM progress p
                   JOIN segments s ON s.lib = p.lib AND s.book = p.book AND s.seq = p.seq WHERE p.lib = ?1 AND p.book = ?2
                 UNION ALL
                 SELECT n.id, n.seq, s.raw FROM notes n
                   JOIN segments s ON s.lib = n.lib AND s.book = n.book AND s.seq = n.seq WHERE n.lib = ?1 AND n.book = ?2",
            )?
            .query_map(params![lib, book], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute("DELETE FROM segments WHERE lib = ?1 AND book = ?2", params![lib, book])?;
        tx.execute("DELETE FROM chapters WHERE lib = ?1 AND book = ?2", params![lib, book])?;
        let mut seq: i64 = 0;
        {
            let mut ins_ch = tx.prepare(
                "INSERT INTO chapters (lib, book, idx, title, first_seq, count, level) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut ins_seg = tx.prepare("INSERT INTO segments VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)")?;
            for (ci, ch) in chapters.iter().enumerate() {
                let first = seq;
                for (pi, p) in ch.paras.iter().enumerate() {
                    let kind = match p.kind {
                        BlockKind::Heading => "heading",
                        BlockKind::Para => "para",
                        BlockKind::Image => "image",
                    };
                    for s in &p.sentences {
                        ins_seg.execute(params![lib, book, seq, ci as i64, pi as i64, kind, s.raw, s.tts, s.lang.code(), s.line_end])?;
                        seq += 1;
                    }
                }
                ins_ch.execute(params![lib, book, ci as i64, ch.title, first, seq - first, ch.level])?;
            }
        }
        {
            // The same sentence nearest the old place; left alone if it is gone.
            let mut find = tx.prepare(
                "SELECT seq FROM segments WHERE lib = ?1 AND book = ?2 AND raw = ?3 ORDER BY abs(seq - ?4) LIMIT 1",
            )?;
            for (note, old, raw) in &anchors {
                let Some(new) = find.query_row(params![lib, book, raw, old], |r| r.get::<_, i64>(0)).optional()? else {
                    continue;
                };
                match note {
                    Some(id) => tx.execute("UPDATE notes SET seq = ?1 WHERE id = ?2", params![new, id])?,
                    None => tx.execute("UPDATE progress SET seq = ?1 WHERE lib = ?2 AND book = ?3", params![new, lib, book])?,
                };
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO imports VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![lib, book, title, lang.code(), source.path, source.size, source.mtime, clean::VERSION, seq, now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn outline(&self, book: &BookKey) -> Result<Vec<ChapterInfo>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT idx, title, first_seq, count, level FROM chapters WHERE lib = ?1 AND book = ?2 ORDER BY idx")?;
        let rows = stmt.query_map(params![book.lib, book.id], |r| {
            Ok(ChapterInfo { idx: r.get(0)?, title: r.get(1)?, first_seq: r.get(2)?, count: r.get(3)?, level: r.get(4)?, chars: 0 })
        })?;
        let mut chapters: Vec<ChapterInfo> = rows.collect::<rusqlite::Result<_>>()?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT chapter, SUM(length(tts)) FROM segments WHERE lib = ?1 AND book = ?2 GROUP BY chapter",
        )?;
        let lengths: std::collections::HashMap<i64, i64> = stmt
            .query_map(params![book.lib, book.id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0))))?
            .collect::<rusqlite::Result<_>>()?;
        for c in &mut chapters {
            c.chars = lengths.get(&c.idx).copied().unwrap_or(0);
        }
        Ok(chapters)
    }

    // --- Listening record ---

    /// Adds listening time to a book's total for a day.
    pub fn add_listening(&self, day: &str, book: &BookKey, seconds: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO listening VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(day, lib, book) DO UPDATE SET seconds = seconds + excluded.seconds",
            params![day, book.lib, book.id, seconds],
        )?;
        Ok(())
    }

    /// Seconds listened on each day that has any, oldest first.
    pub fn listening_days(&self) -> Result<Vec<ListenDay>> {
        let mut stmt = self.conn.prepare_cached("SELECT day, SUM(seconds) FROM listening GROUP BY day ORDER BY day")?;
        let rows = stmt.query_map([], |r| Ok(ListenDay { day: r.get(0)?, seconds: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Minutes a day the listener means to listen.
    pub fn listening_goal(&self) -> Result<i64> {
        let v: Option<String> =
            self.conn.query_row("SELECT value FROM settings WHERE key = 'listen_goal'", [], |r| r.get(0)).optional()?;
        Ok(v.and_then(|v| v.parse().ok()).unwrap_or(30))
    }

    pub fn set_listening_goal(&self, minutes: i64) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO settings VALUES ('listen_goal', ?1)", [minutes.to_string()])?;
        Ok(())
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
    pub fn spoken_texts(&self, book: &BookKey) -> Result<Vec<String>> {
        let mut stmt =
            self.conn.prepare_cached("SELECT tts FROM segments WHERE lib = ?1 AND book = ?2 AND tts <> '' ORDER BY seq")?;
        let rows = stmt.query_map(params![book.lib, book.id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Rows in the translation cache.
    /// Queues a Happy Path signal (JSON) that could not be delivered.
    pub fn add_hp_pending(&self, signal: &str) -> Result<()> {
        self.conn.execute("INSERT INTO hp_pending (signal, created_at) VALUES (?1, ?2)", params![signal, now()])?;
        Ok(())
    }

    /// The oldest undelivered signals, as (id, JSON).
    pub fn hp_pending(&self, limit: usize) -> Result<Vec<(i64, String)>> {
        let mut stmt = self.conn.prepare_cached("SELECT id, signal FROM hp_pending ORDER BY id LIMIT ?1")?;
        let rows = stmt.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn hp_pending_count(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM hp_pending", [], |r| r.get(0))?)
    }

    pub fn remove_hp_pending(&self, ids: &[i64]) -> Result<()> {
        let mut stmt = self.conn.prepare_cached("DELETE FROM hp_pending WHERE id = ?1")?;
        for id in ids {
            stmt.execute([id])?;
        }
        Ok(())
    }

    pub fn translation_count(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM translations", [], |r| r.get(0))?)
    }

    pub fn chapter(&self, book: &BookKey, idx: i64) -> Result<Vec<Segment>> {
        self.segments_where("lib = ?1 AND book = ?2 AND chapter = ?3 ORDER BY seq", params![book.lib, book.id, idx])
    }

    pub fn segment(&self, book: &BookKey, seq: i64) -> Result<Option<Segment>> {
        Ok(self.segments_where("lib = ?1 AND book = ?2 AND seq = ?3", params![book.lib, book.id, seq])?.into_iter().next())
    }

    /// The sentences that have something to say, as `(seq, tts text)`.
    pub fn speakable(&self, book: &BookKey) -> Result<Vec<(i64, String)>> {
        let mut stmt =
            self.conn.prepare_cached("SELECT seq, tts FROM segments WHERE lib = ?1 AND book = ?2 AND tts <> '' ORDER BY seq")?;
        let rows = stmt.query_map(params![book.lib, book.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Queued books, oldest first.
    pub fn pregen_queue(&self) -> Result<Vec<Pregen>> {
        let mut stmt = self.conn.prepare_cached("SELECT lib, book, added_at, done_at FROM pregen ORDER BY added_at, lib, book")?;
        let rows = stmt.query_map([], |r| {
            Ok(Pregen { book: BookKey::new(r.get::<_, String>(0)?, r.get(1)?), added_at: r.get(2)?, done_at: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn pregen(&self, book: &BookKey) -> Result<Option<Pregen>> {
        Ok(self.pregen_queue()?.into_iter().find(|p| &p.book == book))
    }

    pub fn add_pregen(&self, book: &BookKey) -> Result<()> {
        self.conn.execute("INSERT OR IGNORE INTO pregen VALUES (?1, ?2, ?3, NULL)", params![book.lib, book.id, now()])?;
        Ok(())
    }

    pub fn remove_pregen(&self, book: &BookKey) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM pregen WHERE lib = ?1 AND book = ?2", params![book.lib, book.id])? > 0)
    }

    pub fn set_pregen_done(&self, book: &BookKey, done: bool) -> Result<()> {
        let at = done.then(now);
        self.conn.execute("UPDATE pregen SET done_at = ?3 WHERE lib = ?1 AND book = ?2", params![book.lib, book.id, at])?;
        Ok(())
    }

    pub fn progress(&self, book: &BookKey) -> Result<Option<Progress>> {
        Ok(self.progress_where(Some(book))?.into_iter().next())
    }

    /// Every book's progress, most recently listened first.
    pub fn all_progress(&self) -> Result<Vec<Progress>> {
        self.progress_where(None)
    }

    fn progress_where(&self, book: Option<&BookKey>) -> Result<Vec<Progress>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.lib, p.book, p.seq, COALESCE(s.chapter, 0), COALESCE(i.total, 0), p.updated_at
             FROM progress p
             LEFT JOIN segments s ON s.lib = p.lib AND s.book = p.book AND s.seq = p.seq
             LEFT JOIN imports i ON i.lib = p.lib AND i.book = p.book
             WHERE ?1 IS NULL OR (p.lib = ?1 AND p.book = ?2)
             ORDER BY p.updated_at DESC",
        )?;
        let rows = stmt.query_map(params![book.map(|b| &b.lib), book.map(|b| b.id)], |r| {
            Ok(Progress {
                book: BookKey::new(r.get::<_, String>(0)?, r.get(1)?),
                seq: r.get(2)?,
                chapter: r.get(3)?,
                total: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_progress(&self, book: &BookKey, seq: i64) -> Result<()> {
        let at = now();
        self.write_progress(book, seq, &at)?;
        self.mark(Dirty::Progress, book, "", &at)
    }

    fn write_progress(&self, book: &BookKey, seq: i64, at: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO progress VALUES (?1, ?2, ?3, ?4) ON CONFLICT(lib, book) DO UPDATE SET seq = ?3, updated_at = ?4",
            params![book.lib, book.id, seq, at],
        )?;
        Ok(())
    }

    /// The book's own speaking rate; `None` follows [`Settings::rate`].
    pub fn book_rate(&self, book: &BookKey) -> Result<Option<f64>> {
        Ok(self
            .conn
            .query_row("SELECT rate FROM book_rates WHERE lib = ?1 AND book = ?2", params![book.lib, book.id], |r| r.get(0))
            .optional()?)
    }

    pub fn set_book_rate(&self, book: &BookKey, rate: Option<f64>) -> Result<()> {
        self.write_book_rate(book, rate)?;
        self.mark(Dirty::Rate, book, "", &now())
    }

    fn write_book_rate(&self, book: &BookKey, rate: Option<f64>) -> Result<()> {
        match rate {
            Some(rate) => self.conn.execute(
                "INSERT INTO book_rates VALUES (?1, ?2, ?3) ON CONFLICT(lib, book) DO UPDATE SET rate = ?3",
                params![book.lib, book.id, rate],
            )?,
            None => self.conn.execute("DELETE FROM book_rates WHERE lib = ?1 AND book = ?2", params![book.lib, book.id])?,
        };
        Ok(())
    }

    pub fn notes(&self, book: &BookKey) -> Result<Vec<Note>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, seq, quote, note, created_at FROM notes WHERE lib = ?1 AND book = ?2 ORDER BY seq, id",
        )?;
        let rows = stmt.query_map(params![book.lib, book.id], |r| {
            Ok(Note { id: r.get(0)?, book: book.clone(), seq: r.get(1)?, quote: r.get(2)?, note: r.get(3)?, created_at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_note(&self, book: &BookKey, seq: i64, quote: &str, note: &str) -> Result<Note> {
        let created_at = now();
        let uid: String = self.conn.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        self.conn.execute(
            "INSERT INTO notes (lib, book, seq, quote, note, created_at, uid) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![book.lib, book.id, seq, quote, note, created_at, uid],
        )?;
        let id = self.conn.last_insert_rowid();
        self.mark(Dirty::Note, book, &uid, &created_at)?;
        Ok(Note { id, book: book.clone(), seq, quote: quote.into(), note: note.into(), created_at })
    }

    /// The note's book and uid, for marking it changed.
    fn note_ref(&self, id: i64) -> Result<Option<(BookKey, String)>> {
        Ok(self
            .conn
            .query_row("SELECT lib, book, uid FROM notes WHERE id = ?1", [id], |r| {
                Ok((BookKey::new(r.get::<_, String>(0)?, r.get(1)?), r.get(2)?))
            })
            .optional()?)
    }

    pub fn update_note(&self, id: i64, note: &str) -> Result<bool> {
        let Some((book, uid)) = self.note_ref(id)? else { return Ok(false) };
        self.conn.execute("UPDATE notes SET note = ?2 WHERE id = ?1", params![id, note])?;
        self.mark(Dirty::Note, &book, &uid, &now())?;
        Ok(true)
    }

    /// Gone for good here; the mark tells the other devices (a note that is
    /// missing when pushed is pushed as deleted).
    pub fn delete_note(&self, id: i64) -> Result<bool> {
        let Some((book, uid)) = self.note_ref(id)? else { return Ok(false) };
        self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        self.mark(Dirty::Note, &book, &uid, &now())?;
        Ok(true)
    }

    /// Paper key → the page last read.
    pub fn paper_progress(&self) -> Result<std::collections::HashMap<String, (i64, String)>> {
        let mut stmt = self.conn.prepare_cached("SELECT paper, page, updated_at FROM paper_progress")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_paper_progress(&self, paper: &str, page: i64) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO paper_progress (paper, page, updated_at) VALUES (?1, ?2, ?3)",
            params![paper, page, now()],
        )?;
        Ok(())
    }

    pub fn paper_notes(&self, paper: &str) -> Result<Vec<PaperNote>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, page, quote, note, created_at FROM paper_notes WHERE paper = ?1 ORDER BY page, id",
        )?;
        let rows = stmt.query_map([paper], |r| {
            Ok(PaperNote { id: r.get(0)?, paper: paper.into(), page: r.get(1)?, quote: r.get(2)?, note: r.get(3)?, created_at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_paper_note(&self, paper: &str, page: i64, quote: &str, note: &str) -> Result<PaperNote> {
        let created_at = now();
        self.conn.execute(
            "INSERT INTO paper_notes (paper, page, quote, note, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![paper, page, quote, note, created_at],
        )?;
        Ok(PaperNote { id: self.conn.last_insert_rowid(), paper: paper.into(), page, quote: quote.into(), note: note.into(), created_at })
    }

    /// The paper the note belongs to, if the note exists.
    pub fn paper_of_note(&self, id: i64) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT paper FROM paper_notes WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }

    pub fn update_paper_note(&self, id: i64, note: &str) -> Result<bool> {
        Ok(self.conn.execute("UPDATE paper_notes SET note = ?2 WHERE id = ?1", params![id, note])? > 0)
    }

    pub fn delete_paper_note(&self, id: i64) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM paper_notes WHERE id = ?1", [id])? > 0)
    }

    pub fn paper_words(&self, paper: &str) -> Result<Vec<PaperWord>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT term, page, sentence, meaning, created_at FROM paper_words WHERE paper = ?1 ORDER BY page, created_at",
        )?;
        let rows = stmt.query_map([paper], |r| {
            Ok(PaperWord { term: r.get(0)?, page: r.get(1)?, sentence: r.get(2)?, meaning: r.get(3)?, created_at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_paper_word(&self, paper: &str, term: &str, page: i64, sentence: &str, meaning: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO paper_words (paper, term, page, sentence, meaning, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![paper, term, page, sentence, meaning, now()],
        )?;
        Ok(())
    }

    pub fn delete_paper_word(&self, paper: &str, term: &str) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM paper_words WHERE paper = ?1 AND term = ?2", params![paper, term])? > 0)
    }

    /// A cached translation (JSON as returned to the client), keyed by [`crate::translate::cache_key`].
    pub fn translation(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT result FROM translations WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn save_translation(&self, key: &str, book: Option<&BookKey>, seq: Option<i64>, text: &str, result: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO translations (key, lib, book, seq, text, result, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![key, book.map(|b| &b.lib), book.map(|b| b.id), seq, text, result, now()],
        )?;
        Ok(())
    }

    pub fn settings(&self) -> Result<Settings> {
        let json: Option<String> =
            self.conn.query_row("SELECT value FROM settings WHERE key = 'settings'", [], |r| r.get(0)).optional()?;
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    pub fn set_settings(&self, s: &Settings) -> Result<()> {
        self.write_settings(s)?;
        self.mark(Dirty::Settings, &no_book(), "", &now())
    }

    fn write_settings(&self, s: &Settings) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO settings VALUES ('settings', ?1)",
            [serde_json::to_string(s)?],
        )?;
        Ok(())
    }

    // --- Syncing (crates/server/src/sync.rs) ---
    //
    // A change made here marks what changed (`sync_dirty`); the next push sends
    // its current state and clears the mark. Changes from other devices are
    // written with the `apply_*` functions, which leave no mark and lose to a
    // mark newer than they are.

    fn mark(&self, kind: Dirty, book: &BookKey, reference: &str, at: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_dirty VALUES (?1, ?2, ?3, ?4, ?5)",
            params![kind.as_str(), book.lib, book.id, reference, at],
        )?;
        Ok(())
    }

    /// Everything changed here since the last push, oldest first.
    pub fn dirty(&self) -> Result<Vec<DirtyMark>> {
        let mut stmt = self.conn.prepare_cached("SELECT kind, lib, book, ref, at FROM sync_dirty ORDER BY at")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, BookKey::new(r.get::<_, String>(1)?, r.get(2)?), r.get::<_, String>(3)?, r.get(4)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, book, reference, at) = row?;
            if let Some(kind) = Dirty::parse(&kind) {
                out.push(DirtyMark { kind, book, reference, at });
            }
        }
        Ok(out)
    }

    /// Marks everything there is as changed, for a cloud (or an account) that
    /// has never seen it: positions, notes, the books' own rates and the settings.
    pub fn mark_all_dirty(&self) -> Result<()> {
        self.conn.execute_batch(
            "INSERT OR IGNORE INTO sync_dirty SELECT 'progress', lib, book, '', updated_at FROM progress;
             INSERT OR IGNORE INTO sync_dirty SELECT 'note', lib, book, uid, created_at FROM notes;
             INSERT OR IGNORE INTO sync_dirty SELECT 'rate', lib, book, '', '1970-01-01T00:00:00Z' FROM book_rates;
             INSERT OR IGNORE INTO sync_dirty SELECT 'settings', '', 0, '', '1970-01-01T00:00:00Z' FROM settings;",
        )?;
        Ok(())
    }

    /// Clears a mark once pushed, unless it changed again meanwhile.
    pub fn clear_dirty(&self, m: &DirtyMark) -> Result<()> {
        self.conn.execute(
            "DELETE FROM sync_dirty WHERE kind = ?1 AND lib = ?2 AND book = ?3 AND ref = ?4 AND at = ?5",
            params![m.kind.as_str(), m.book.lib, m.book.id, m.reference, m.at],
        )?;
        Ok(())
    }

    /// Whether a change from elsewhere made at `at` beats what is here: there
    /// is no unpushed change here, or it is older.
    fn remote_wins(&self, kind: Dirty, book: &BookKey, reference: &str, at: &str) -> Result<bool> {
        let mine: Option<String> = self
            .conn
            .query_row(
                "SELECT at FROM sync_dirty WHERE kind = ?1 AND lib = ?2 AND book = ?3 AND ref = ?4",
                params![kind.as_str(), book.lib, book.id, reference],
                |r| r.get(0),
            )
            .optional()?;
        Ok(mine.is_none_or(|mine| at > mine.as_str()))
    }

    pub fn sync_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM sync_kv WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_sync_value(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO sync_kv VALUES (?1, ?2)", params![key, value])?;
        Ok(())
    }

    /// The reading position as stored, with when it was set: `(seq, at)`.
    pub fn raw_progress(&self, book: &BookKey) -> Result<Option<(i64, String)>> {
        Ok(self
            .conn
            .query_row("SELECT seq, updated_at FROM progress WHERE lib = ?1 AND book = ?2", params![book.lib, book.id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    /// A position listened to on another device; kept only if it is newer.
    pub fn apply_progress(&self, book: &BookKey, seq: i64, at: &str) -> Result<bool> {
        if !self.remote_wins(Dirty::Progress, book, "", at)?
            || self.raw_progress(book)?.is_some_and(|(_, mine)| mine.as_str() >= at)
        {
            return Ok(false);
        }
        self.write_progress(book, seq, at)?;
        Ok(true)
    }

    pub fn apply_book_rate(&self, book: &BookKey, rate: Option<f64>, at: &str) -> Result<bool> {
        if !self.remote_wins(Dirty::Rate, book, "", at)? {
            return Ok(false);
        }
        self.write_book_rate(book, rate)?;
        Ok(true)
    }

    pub fn apply_settings(&self, s: &Settings, at: &str) -> Result<bool> {
        if !self.remote_wins(Dirty::Settings, &no_book(), "", at)? {
            return Ok(false);
        }
        self.write_settings(s)?;
        Ok(true)
    }

    pub fn note_by_uid(&self, uid: &str) -> Result<Option<Note>> {
        Ok(self
            .conn
            .query_row("SELECT id, lib, book, seq, quote, note, created_at FROM notes WHERE uid = ?1", [uid], |r| {
                Ok(Note {
                    id: r.get(0)?,
                    book: BookKey::new(r.get::<_, String>(1)?, r.get(2)?),
                    seq: r.get(3)?,
                    quote: r.get(4)?,
                    note: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })
            .optional()?)
    }

    /// Writes (or, deleted, removes) a note made or changed on another device.
    pub fn apply_note(&self, book: &BookKey, uid: &str, n: &RemoteNote) -> Result<bool> {
        if !self.remote_wins(Dirty::Note, book, uid, &n.at)? {
            return Ok(false);
        }
        if n.deleted {
            self.conn.execute("DELETE FROM notes WHERE uid = ?1", [uid])?;
        } else {
            self.conn.execute(
                "INSERT INTO notes (lib, book, seq, quote, note, created_at, uid) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(uid) DO UPDATE SET seq = ?3, quote = ?4, note = ?5",
                params![book.lib, book.id, n.seq, n.quote, n.note, n.created_at, uid],
            )?;
        }
        Ok(true)
    }

    /// Every sentence of a book, in order.
    pub fn segments(&self, book: &BookKey) -> Result<Vec<Segment>> {
        self.segments_where("lib = ?1 AND book = ?2 ORDER BY seq", params![book.lib, book.id])
    }

    /// The sentence nearest `near` whose text is `raw`: a place found again in
    /// text that was cleaned differently.
    pub fn find_sentence(&self, book: &BookKey, raw: &str, near: i64) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT seq FROM segments WHERE lib = ?1 AND book = ?2 AND raw = ?3 ORDER BY abs(seq - ?4) LIMIT 1",
                params![book.lib, book.id, raw, near],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Every book that was put on the cloud shelf by hand or published:
    /// `(book, rev last published or "", put there by hand)`.
    pub fn sync_books(&self) -> Result<Vec<(BookKey, String, bool)>> {
        let mut stmt = self.conn.prepare_cached("SELECT lib, book, rev, wanted FROM sync_books")?;
        let rows = stmt.query_map([], |r| Ok((BookKey::new(r.get::<_, String>(0)?, r.get(1)?), r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_cloud_wanted(&self, book: &BookKey, wanted: bool) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_books (lib, book, wanted) VALUES (?1, ?2, ?3) ON CONFLICT(lib, book) DO UPDATE SET wanted = ?3",
            params![book.lib, book.id, wanted],
        )?;
        Ok(())
    }

    pub fn set_published_rev(&self, book: &BookKey, rev: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_books (lib, book, rev) VALUES (?1, ?2, ?3) ON CONFLICT(lib, book) DO UPDATE SET rev = ?3",
            params![book.lib, book.id, rev],
        )?;
        Ok(())
    }

    pub fn list_vocab(&self) -> Result<Vec<VocabEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, term, lemma, language, reading, meaning, context, lib, book, book_title, seq, created_at
             FROM vocab ORDER BY created_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let lib: String = r.get(7)?;
            let book_id: i64 = r.get(8)?;
            Ok(VocabEntry {
                id: r.get(0)?,
                term: r.get(1)?,
                lemma: r.get(2)?,
                language: r.get(3)?,
                reading: r.get(4)?,
                meaning: r.get(5)?,
                context: r.get(6)?,
                book: (!lib.is_empty() && book_id > 0).then(|| BookKey::new(lib, book_id)),
                book_title: r.get(9)?,
                seq: r.get(10)?,
                created_at: r.get(11)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_vocab(
        &self,
        term: &str,
        lemma: &str,
        language: &str,
        reading: &str,
        meaning: &str,
        context: &str,
        book: Option<&BookKey>,
        book_title: &str,
        seq: i64,
    ) -> Result<VocabEntry> {
        let at = now();
        let (lib, book_id) = book.map(|b| (b.lib.as_str(), b.id)).unwrap_or(("", 0));
        self.conn.execute(
            "INSERT INTO vocab (term, lemma, language, reading, meaning, context, lib, book, book_title, seq, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(language, term) DO UPDATE SET
               lemma = CASE WHEN excluded.lemma != '' THEN excluded.lemma ELSE vocab.lemma END,
               reading = CASE WHEN excluded.reading != '' THEN excluded.reading ELSE vocab.reading END,
               meaning = CASE WHEN excluded.meaning != '' THEN excluded.meaning ELSE vocab.meaning END,
               context = CASE WHEN excluded.context != '' THEN excluded.context ELSE vocab.context END,
               lib = CASE WHEN excluded.lib != '' THEN excluded.lib ELSE vocab.lib END,
               book = CASE WHEN excluded.book > 0 THEN excluded.book ELSE vocab.book END,
               book_title = CASE WHEN excluded.book_title != '' THEN excluded.book_title ELSE vocab.book_title END,
               seq = CASE WHEN excluded.book > 0 THEN excluded.seq ELSE vocab.seq END,
               created_at = excluded.created_at",
            params![term, lemma, language, reading, meaning, context, lib, book_id, book_title, seq, at],
        )?;
        let entry = self.conn.query_row(
            "SELECT id, term, lemma, language, reading, meaning, context, lib, book, book_title, seq, created_at
             FROM vocab WHERE language = ?1 AND term = ?2",
            params![language, term],
            |r| {
                let lib: String = r.get(7)?;
                let book_id: i64 = r.get(8)?;
                Ok(VocabEntry {
                    id: r.get(0)?,
                    term: r.get(1)?,
                    lemma: r.get(2)?,
                    language: r.get(3)?,
                    reading: r.get(4)?,
                    meaning: r.get(5)?,
                    context: r.get(6)?,
                    book: (!lib.is_empty() && book_id > 0).then(|| BookKey::new(lib, book_id)),
                    book_title: r.get(9)?,
                    seq: r.get(10)?,
                    created_at: r.get(11)?,
                })
            },
        )?;
        Ok(entry)
    }

    pub fn delete_vocab(&self, id: i64) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM vocab WHERE id = ?1", [id])? > 0)
    }

    pub fn list_overrides(&self) -> Result<Vec<PronunciationOverride>> {
        let mut stmt = self.conn.prepare("SELECT id, pattern, replacement, created_at FROM overrides ORDER BY length(pattern) DESC, id DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok(PronunciationOverride { id: r.get(0)?, pattern: r.get(1)?, replacement: r.get(2)?, created_at: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn upsert_override(&self, pattern: &str, replacement: &str) -> Result<PronunciationOverride> {
        let at = now();
        self.conn.execute(
            "INSERT INTO overrides (pattern, replacement, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(pattern) DO UPDATE SET replacement = excluded.replacement, created_at = excluded.created_at",
            params![pattern, replacement, at],
        )?;
        let row = self.conn.query_row(
            "SELECT id, pattern, replacement, created_at FROM overrides WHERE pattern = ?1",
            [pattern],
            |r| Ok(PronunciationOverride { id: r.get(0)?, pattern: r.get(1)?, replacement: r.get(2)?, created_at: r.get(3)? }),
        )?;
        Ok(row)
    }

    pub fn delete_override(&self, id: i64) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM overrides WHERE id = ?1", [id])? > 0)
    }

    pub fn apply_overrides(&self, text: &str) -> Result<String> {
        let rules = self.list_overrides()?;
        let mut out = text.to_string();
        for r in rules {
            if !r.pattern.is_empty() {
                out = out.replace(&r.pattern, &r.replacement);
            }
        }
        Ok(out)
    }
}

/// A name for this exact text of a book: the same sentences give the same rev
/// on every device, and any change in them gives another.
pub fn text_rev(segments: &[Segment]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for s in segments {
        h.update(format!("{}\u{1}{}\u{1}{:?}\u{1}{}\u{1}{}\u{1}{}\u{2}", s.chapter, s.para, s.kind, s.lang.code(), s.raw, s.tts));
    }
    hex::encode(&h.finalize()[..8])
}

/// The current time as the store writes it (RFC 3339, UTC, whole seconds).
pub fn timestamp() -> String {
    now()
}

/// Where marks that belong to no book (the settings) are filed.
fn no_book() -> BookKey {
    BookKey::new("", 0)
}

/// What a [`DirtyMark`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dirty {
    Progress,
    Rate,
    /// `reference` is the note's uid.
    Note,
    Settings,
}

impl Dirty {
    fn as_str(self) -> &'static str {
        match self {
            Dirty::Progress => "progress",
            Dirty::Rate => "rate",
            Dirty::Note => "note",
            Dirty::Settings => "settings",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "progress" => Dirty::Progress,
            "rate" => Dirty::Rate,
            "note" => Dirty::Note,
            "settings" => Dirty::Settings,
            _ => return None,
        })
    }
}

/// Something changed here that the other devices have not been told about.
#[derive(Debug, Clone)]
pub struct DirtyMark {
    pub kind: Dirty,
    pub book: BookKey,
    pub reference: String,
    pub at: String,
}

/// A note as another device has it.
#[derive(Debug, Clone)]
pub struct RemoteNote {
    pub seq: i64,
    pub quote: String,
    pub note: String,
    pub created_at: String,
    pub at: String,
    pub deleted: bool,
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
        let k = BookKey::new("main", 7);
        let other = BookKey::new("en", 7);
        let chapters = vec![clean::Chapter {
            title: "第一章".into(),
            level: 0,
            paras: vec![clean::Para { kind: BlockKind::Para, sentences: clean::split_block("你好。世界！", Lang::Zh) }],
        }];
        let src = Source { path: "a.epub".into(), size: 1, mtime: 2 };
        store.save_import(&k, "书", Lang::Zh, &src, &chapters).unwrap();
        assert_eq!(store.imported_source(&k).unwrap(), Some(src.clone()));
        assert_eq!(store.outline(&k).unwrap()[0].count, 2);
        assert_eq!(store.segment(&k, 1).unwrap().unwrap().raw, "世界！");
        store.set_progress(&k, 1).unwrap();
        let p = store.progress(&k).unwrap().unwrap();
        assert_eq!((p.seq, p.total), (1, 2));
        // The same Calibre id in another library is another book.
        assert!(store.progress(&other).unwrap().is_none());
        assert!(store.outline(&other).unwrap().is_empty());
        store.set_book_rate(&k, Some(1.3)).unwrap();
        store.set_book_rate(&k, Some(1.5)).unwrap();
        assert_eq!(store.book_rate(&k).unwrap(), Some(1.5));
        assert_eq!(store.book_rate(&other).unwrap(), None);
        store.set_book_rate(&k, None).unwrap();
        assert_eq!(store.book_rate(&k).unwrap(), None);
        let n = store.add_note(&k, 1, "世界！", "好句").unwrap();
        assert!(store.update_note(n.id, "改过").unwrap());
        assert_eq!(store.notes(&k).unwrap()[0].note, "改过");
        // Re-imported with a picture in front: position and note follow the sentence.
        let picture = clean::Sentence { raw: "images/a.jpg".into(), tts: String::new(), lang: Lang::Zh, line_end: false };
        let mut again = chapters.clone();
        again[0].paras.insert(0, clean::Para { kind: BlockKind::Image, sentences: vec![picture] });
        store.save_import(&k, "书", Lang::Zh, &src, &again).unwrap();
        assert_eq!(store.progress(&k).unwrap().unwrap().seq, 2);
        assert_eq!(store.notes(&k).unwrap()[0].seq, 2);
        assert_eq!(store.chapter(&k, 0).unwrap()[0].kind, BlockKind::Image);
        store.save_import(&k, "书", Lang::Zh, &src, &chapters).unwrap();
        assert!(store.delete_note(n.id).unwrap());
        assert!(store.notes(&k).unwrap().is_empty());
        assert_eq!(store.speakable(&k).unwrap().len(), 2);
        store.add_pregen(&k).unwrap();
        store.add_pregen(&k).unwrap();
        assert_eq!(store.pregen_queue().unwrap().len(), 1);
        store.set_pregen_done(&k, true).unwrap();
        assert!(store.pregen(&k).unwrap().unwrap().done_at.is_some());
        assert!(store.remove_pregen(&k).unwrap());
        assert!(store.pregen(&k).unwrap().is_none());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn listening_record_and_chapter_lengths() {
        let dir = std::env::temp_dir().join(format!("auris-test-listen-{}", std::process::id()));
        let mut store = Store::open(&dir.join("t.db")).unwrap();
        let k = BookKey::new("main", 5);
        let chapters = vec![
            clean::Chapter {
                title: "一".into(),
                level: 0,
                paras: vec![clean::Para { kind: BlockKind::Para, sentences: clean::split_block("甲乙丙。丁戊。", Lang::Zh) }],
            },
            clean::Chapter {
                title: "二".into(),
                level: 0,
                paras: vec![clean::Para { kind: BlockKind::Para, sentences: clean::split_block("己。", Lang::Zh) }],
            },
        ];
        store.save_import(&k, "书", Lang::Zh, &Source { path: "a.epub".into(), size: 1, mtime: 2 }, &chapters).unwrap();
        let chars: Vec<i64> = store.outline(&k).unwrap().iter().map(|c| c.chars).collect();
        assert!(chars[0] > chars[1] && chars[1] > 0, "{chars:?}");

        store.add_listening("2026-11-06", &k, 600).unwrap();
        store.add_listening("2026-11-07", &k, 120).unwrap();
        store.add_listening("2026-11-07", &BookKey::new("en", 1), 60).unwrap();
        store.add_listening("2026-11-07", &k, 30).unwrap();
        let days: Vec<(String, i64)> = store.listening_days().unwrap().into_iter().map(|d| (d.day, d.seconds)).collect();
        assert_eq!(days, [("2026-11-06".to_string(), 600), ("2026-11-07".to_string(), 210)]);
        assert_eq!(store.listening_goal().unwrap(), 30);
        store.set_listening_goal(45).unwrap();
        assert_eq!(store.listening_goal().unwrap(), 45);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sync_marks() {
        let dir = std::env::temp_dir().join(format!("auris-test-sync-{}", std::process::id()));
        let mut store = Store::open(&dir.join("t.db")).unwrap();
        let k = BookKey::new("main", 3);
        let chapters = vec![clean::Chapter {
            title: "一".into(),
            level: 0,
            paras: vec![clean::Para { kind: BlockKind::Para, sentences: clean::split_block("甲。乙。丙。", Lang::Zh) }],
        }];
        store.save_import(&k, "书", Lang::Zh, &Source { path: "a.epub".into(), size: 1, mtime: 2 }, &chapters).unwrap();
        store.set_progress(&k, 1).unwrap();
        let n = store.add_note(&k, 2, "丙。", "").unwrap();
        let marks = store.dirty().unwrap();
        assert_eq!(marks.len(), 2);
        assert!([Dirty::Progress, Dirty::Note].iter().all(|k| marks.iter().any(|m| m.kind == *k)));
        // An older change from elsewhere loses to the one here that is not pushed yet.
        assert!(!store.apply_progress(&k, 0, "2000-01-01T00:00:00Z").unwrap());
        for m in &marks {
            store.clear_dirty(m).unwrap();
        }
        assert!(store.dirty().unwrap().is_empty());
        assert!(store.apply_progress(&k, 2, "2999-01-01T00:00:00Z").unwrap());
        assert_eq!(store.progress(&k).unwrap().unwrap().seq, 2);
        let remote = RemoteNote {
            seq: 0,
            quote: "甲。".into(),
            note: "新".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            at: "2999-01-01T00:00:00Z".into(),
            deleted: false,
        };
        assert!(store.apply_note(&k, "abc", &remote).unwrap());
        assert_eq!(store.notes(&k).unwrap().len(), 2);
        assert!(store.dirty().unwrap().is_empty(), "applying leaves no mark");
        assert!(store.delete_note(n.id).unwrap());
        assert_eq!(store.dirty().unwrap()[0].kind, Dirty::Note);
        assert_eq!(store.find_sentence(&k, "乙。", 0).unwrap(), Some(1));
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn migrates_single_library_database() {
        let dir = std::env::temp_dir().join(format!("auris-test-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE imports(book INTEGER PRIMARY KEY, title TEXT NOT NULL, lang TEXT NOT NULL,
                   source TEXT NOT NULL, source_size INTEGER NOT NULL, source_mtime INTEGER NOT NULL,
                   cleaner INTEGER NOT NULL, total INTEGER NOT NULL, imported_at TEXT NOT NULL);
                 CREATE TABLE chapters(book INTEGER NOT NULL, idx INTEGER NOT NULL, title TEXT NOT NULL,
                   first_seq INTEGER NOT NULL, count INTEGER NOT NULL, PRIMARY KEY(book, idx)) WITHOUT ROWID;
                 CREATE TABLE segments(book INTEGER NOT NULL, seq INTEGER NOT NULL, chapter INTEGER NOT NULL,
                   para INTEGER NOT NULL, kind TEXT NOT NULL, raw TEXT NOT NULL, tts TEXT NOT NULL, lang TEXT NOT NULL,
                   line_end INTEGER NOT NULL, PRIMARY KEY(book, seq)) WITHOUT ROWID;
                 CREATE TABLE progress(book INTEGER PRIMARY KEY, seq INTEGER NOT NULL, updated_at TEXT NOT NULL);
                 CREATE TABLE notes(id INTEGER PRIMARY KEY AUTOINCREMENT, book INTEGER NOT NULL, seq INTEGER NOT NULL,
                   quote TEXT NOT NULL, note TEXT NOT NULL, created_at TEXT NOT NULL);
                 CREATE INDEX notes_book ON notes(book, seq);
                 INSERT INTO imports VALUES (5, '书', 'zh', 'a.epub', 1, 2, 1, 1, 'x');
                 INSERT INTO chapters VALUES (5, 0, '一', 0, 1);
                 INSERT INTO segments VALUES (5, 0, 0, 0, 'para', '你好。', '你好。', 'zh', 0);
                 INSERT INTO progress VALUES (5, 0, '2026-01-01T00:00:00Z');
                 INSERT INTO notes (book, seq, quote, note, created_at) VALUES (5, 0, '你好。', '', 'x');",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let k = BookKey::new("main", 5);
        assert_eq!(store.progress(&k).unwrap().unwrap().total, 1);
        assert_eq!(store.notes(&k).unwrap().len(), 1);
        assert_eq!(store.segment(&k, 0).unwrap().unwrap().raw, "你好。");
        assert!(store.pregen_queue().unwrap().is_empty());
        drop(store);
        // Opening again does not migrate twice.
        Store::open(&path).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}

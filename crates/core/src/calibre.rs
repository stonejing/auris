//! Read-only access to a book library: either a Calibre library (`metadata.db`
//! + book folders, always opened with `mode=ro`) or a plain folder of `.epub`
//! files (no Calibre required).

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

/// A book across libraries: Calibre ids are only unique within one library.
/// Written `<library>/<id>`, in URLs and JSON alike.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BookKey {
    pub lib: String,
    pub id: i64,
}

impl BookKey {
    pub fn new(lib: impl Into<String>, id: i64) -> Self {
        Self { lib: lib.into(), id }
    }
}

impl fmt::Display for BookKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.lib, self.id)
    }
}

impl FromStr for BookKey {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let (lib, id) = s.rsplit_once('/').with_context(|| format!("bad book key {s:?}"))?;
        Ok(Self::new(lib, id.parse().with_context(|| format!("bad book key {s:?}"))?))
    }
}

impl Serialize for BookKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for BookKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Book {
    /// The library this book is in.
    pub lib: String,
    pub id: i64,
    /// Calibre's own id for the book, the same in every copy of the library:
    /// what other devices know the book by.
    pub uuid: String,
    pub title: String,
    pub authors: Vec<String>,
    pub languages: Vec<String>,
    pub formats: Vec<String>,
    pub tags: Vec<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub has_cover: bool,
    /// Calibre's "date added".
    pub added: String,
    #[serde(skip)]
    pub path: String,
    #[serde(skip)]
    files: HashMap<String, String>,
}

impl Book {
    pub fn key(&self) -> BookKey {
        BookKey::new(self.lib.clone(), self.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryKind {
    Calibre,
    Folder,
}

#[derive(Debug, Clone)]
pub struct Library {
    id: String,
    root: PathBuf,
    kind: LibraryKind,
}

impl Library {
    /// `id` is Auris's name for the library; it ends up in every [`BookKey`].
    /// Supports both Calibre libraries (`metadata.db`) and plain EPUB folders.
    pub fn open(id: impl Into<String>, root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        if root.join("metadata.db").is_file() {
            Ok(Self { id: id.into(), root, kind: LibraryKind::Calibre })
        } else if root.is_dir() {
            Ok(Self { id: id.into(), root, kind: LibraryKind::Folder })
        } else {
            bail!("library folder does not exist: {}", root.display());
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn kind(&self) -> LibraryKind {
        self.kind
    }

    fn conn(&self) -> Result<Connection> {
        let db = self.root.join("metadata.db");
        Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .with_context(|| format!("open {}", db.display()))
    }

    pub fn books(&self) -> Result<Vec<Book>> {
        match self.kind {
            LibraryKind::Calibre => self.calibre_books(),
            LibraryKind::Folder => self.folder_books(),
        }
    }

    fn folder_books(&self) -> Result<Vec<Book>> {
        let mut epubs = Vec::new();
        collect_epubs(&self.root, &self.root, 0, &mut epubs);
        let mut out = Vec::with_capacity(epubs.len());
        for (rel, abs) in epubs {
            let norm_rel = rel.replace('\\', "/");
            let id = folder_book_id(&norm_rel);
            let meta = crate::epub::read_metadata(&abs).ok();
            let fallback_title = abs
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| norm_rel.clone());
            let title = meta.as_ref().and_then(|m| m.title.clone()).unwrap_or(fallback_title);
            let authors = meta.as_ref().map(|m| m.authors.clone()).unwrap_or_default();
            let languages = meta.as_ref().map(|m| m.languages.clone()).unwrap_or_default();
            let cover_href = meta.as_ref().and_then(|m| m.cover_href.clone());
            let mut files = HashMap::new();
            files.insert("EPUB".into(), norm_rel.clone());
            if let Some(c) = &cover_href {
                files.insert("COVER".into(), c.clone());
            }
            let added = abs
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| format_utc(d.as_secs()))
                .unwrap_or_default();
            out.push(Book {
                lib: self.id.clone(),
                id,
                uuid: format!("folder-{id:016x}"),
                title,
                authors,
                languages,
                formats: vec!["EPUB".into()],
                tags: Vec::new(),
                series: None,
                series_index: None,
                has_cover: cover_href.is_some(),
                added,
                path: norm_rel,
                files,
            });
        }
        out.sort_by(|a, b| b.added.cmp(&a.added).then_with(|| a.title.cmp(&b.title)));
        Ok(out)
    }

    fn calibre_books(&self) -> Result<Vec<Book>> {
        let conn = self.conn()?;
        let authors = link_map(
            &conn,
            "SELECT l.book, a.name FROM books_authors_link l JOIN authors a ON a.id = l.author ORDER BY l.id",
        )?;
        let langs = link_map(
            &conn,
            "SELECT l.book, g.lang_code FROM books_languages_link l JOIN languages g ON g.id = l.lang_code ORDER BY l.item_order",
        )?;
        let tags = link_map(
            &conn,
            "SELECT l.book, t.name FROM books_tags_link l JOIN tags t ON t.id = l.tag ORDER BY t.name",
        )?;
        let series = link_map(
            &conn,
            "SELECT l.book, s.name FROM books_series_link l JOIN series s ON s.id = l.series",
        )?;
        let mut files: HashMap<i64, HashMap<String, String>> = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT book, format, name FROM data")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                let (book, fmt, name) = row?;
                files.entry(book).or_default().insert(fmt.to_uppercase(), name);
            }
        }

        let mut stmt = conn.prepare(
            "SELECT id, title, path, has_cover, series_index, timestamp, uuid FROM books ORDER BY timestamp DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, Option<f64>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, title, path, has_cover, series_index, added, uuid) = row?;
            let book_files = files.remove(&id).unwrap_or_default();
            let mut formats: Vec<String> = book_files.keys().cloned().collect();
            formats.sort();
            let series = series.get(&id).and_then(|s| s.first().cloned());
            out.push(Book {
                lib: self.id.clone(),
                id,
                uuid: uuid.unwrap_or_default(),
                title,
                authors: authors.get(&id).cloned().unwrap_or_default(),
                languages: langs.get(&id).cloned().unwrap_or_default(),
                formats,
                tags: tags.get(&id).cloned().unwrap_or_default(),
                series_index: series.as_ref().and(series_index),
                series,
                has_cover,
                added: added.unwrap_or_default(),
                path,
                files: book_files,
            });
        }
        Ok(out)
    }

    pub fn book(&self, id: i64) -> Result<Book> {
        self.books()?
            .into_iter()
            .find(|b| b.id == id)
            .with_context(|| format!("book {id} not found"))
    }

    /// The description as plain paragraphs (Calibre stores it as HTML; folder EPUBs use OPF dc:description).
    pub fn description(&self, id: i64) -> Result<Vec<String>> {
        if self.kind == LibraryKind::Folder {
            let book = self.book(id)?;
            let Some(path) = self.format_path(&book, "EPUB") else { return Ok(Vec::new()) };
            return Ok(crate::epub::read_metadata(&path).map(|m| m.description).unwrap_or_default());
        }
        let conn = self.conn()?;
        let mut stmt = conn.prepare("SELECT text FROM comments WHERE book = ?1")?;
        let mut rows = stmt.query([id])?;
        let Some(html) = rows.next()?.map(|r| r.get::<_, Option<String>>(0)).transpose()?.flatten() else {
            return Ok(Vec::new());
        };
        let doc = scraper::Html::parse_fragment(&html);
        let sel = scraper::Selector::parse("p, div, li").unwrap();
        let mut paras: Vec<String> = doc
            .select(&sel)
            .filter(|e| !e.children().any(|c| c.value().as_element().is_some_and(|e| matches!(e.name(), "p" | "div" | "li"))))
            .map(|e| e.text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty())
            .collect();
        if paras.is_empty() {
            let text: String = doc.root_element().text().collect();
            paras = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
        }
        Ok(paras)
    }

    pub fn format_path(&self, book: &Book, format: &str) -> Option<PathBuf> {
        let name = book.files.get(&format.to_uppercase())?;
        let p = match self.kind {
            LibraryKind::Calibre => self.root.join(&book.path).join(format!("{name}.{}", format.to_lowercase())),
            LibraryKind::Folder => self.root.join(name),
        };
        p.is_file().then_some(p)
    }

    pub fn cover_path(&self, book: &Book) -> Option<PathBuf> {
        if self.kind != LibraryKind::Calibre {
            return None;
        }
        let p = self.root.join(&book.path).join("cover.jpg");
        (book.has_cover && p.is_file()).then_some(p)
    }

    /// Reads the cover bytes and MIME type (works for both Calibre `cover.jpg` and folder EPUB covers).
    pub fn cover_bytes(&self, book: &Book) -> Option<(Vec<u8>, &'static str)> {
        match self.kind {
            LibraryKind::Calibre => {
                let p = self.cover_path(book)?;
                Some((std::fs::read(p).ok()?, "image/jpeg"))
            }
            LibraryKind::Folder => {
                let epub_path = self.format_path(book, "EPUB")?;
                let href = book.files.get("COVER")?;
                let bytes = crate::epub::resource(&epub_path, href).ok()?;
                let ext = href.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                let mime = match ext.as_str() {
                    "png" => "image/png",
                    "webp" => "image/webp",
                    "gif" => "image/gif",
                    "svg" => "image/svg+xml",
                    _ => "image/jpeg",
                };
                Some((bytes, mime))
            }
        }
    }
}

/// Stable positive JS-safe integer id (`1..2^52`) derived from the EPUB's relative path.
fn folder_book_id(rel_path: &str) -> i64 {
    let digest = Sha256::digest(rel_path.as_bytes());
    let raw = u64::from_be_bytes(digest[..8].try_into().unwrap()) & 0x000f_ffff_ffff_ffff;
    (raw as i64).max(1)
}

fn collect_epubs(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !entry.file_name().to_string_lossy().starts_with('.') {
                collect_epubs(root, &path, depth + 1, out);
            }
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("epub")) {
            if let Ok(rel) = path.strip_prefix(root) {
                out.push((rel.to_string_lossy().into_owned(), path));
            }
        }
    }
}

fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    let rem = secs % 86_400;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn link_map(conn: &Connection, sql: &str) -> Result<HashMap<i64, Vec<String>>> {
    let mut map: HashMap<i64, Vec<String>> = HashMap::new();
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (book, value) = row?;
        map.entry(book).or_default().push(value);
    }
    Ok(map)
}

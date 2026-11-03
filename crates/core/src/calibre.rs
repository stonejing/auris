//! Read-only access to a Calibre library (`metadata.db` + book folders).
//!
//! The database is always opened with `mode=ro`; Auris never writes to it.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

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

#[derive(Debug, Clone)]
pub struct Library {
    id: String,
    root: PathBuf,
}

impl Library {
    /// `id` is Auris's name for the library; it ends up in every [`BookKey`].
    pub fn open(id: impl Into<String>, root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        if !root.join("metadata.db").is_file() {
            bail!("no metadata.db in {}", root.display());
        }
        Ok(Self { id: id.into(), root })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn conn(&self) -> Result<Connection> {
        let db = self.root.join("metadata.db");
        Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .with_context(|| format!("open {}", db.display()))
    }

    pub fn books(&self) -> Result<Vec<Book>> {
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

    /// The description as plain paragraphs (Calibre stores it as HTML).
    pub fn description(&self, id: i64) -> Result<Vec<String>> {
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
        let p = self.root.join(&book.path).join(format!("{name}.{}", format.to_lowercase()));
        p.is_file().then_some(p)
    }

    pub fn cover_path(&self, book: &Book) -> Option<PathBuf> {
        let p = self.root.join(&book.path).join("cover.jpg");
        (book.has_cover && p.is_file()).then_some(p)
    }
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

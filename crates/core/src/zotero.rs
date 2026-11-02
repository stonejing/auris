//! Zotero, where the user keeps papers (read-only).
//!
//! Zotero holds `zotero.sqlite` locked while it runs, so Auris reads a copy it
//! refreshes whenever the original changes. PDFs are read where Zotero keeps
//! them: `storage\<attachment key>\<file>`, or the path of a linked file.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

/// A PDF attachment and the item it belongs to.
#[derive(Debug, Clone, Serialize)]
pub struct Paper {
    /// The attachment's key; what Auris names the paper by.
    pub key: String,
    /// The parent item's key (the paper's metadata), if the PDF has one.
    pub item_key: Option<String>,
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<String>,
    /// Journal or proceedings.
    pub venue: Option<String>,
    pub collections: Vec<String>,
    pub added: String,
    #[serde(skip)]
    pub path: PathBuf,
}

pub struct Zotero {
    root: PathBuf,
    /// Where the copy of `zotero.sqlite` lives.
    snapshot: PathBuf,
}

/// The data directory Zotero is set to use, else `%USERPROFILE%\Zotero`.
pub fn default_dir() -> Option<PathBuf> {
    from_prefs().or_else(|| dirs::home_dir().map(|h| h.join("Zotero"))).filter(|d| d.join("zotero.sqlite").is_file())
}

/// `extensions.zotero.dataDir` in the default profile's `prefs.js`.
fn from_prefs() -> Option<PathBuf> {
    let profiles = dirs::config_dir()?.join("Zotero").join("Zotero").join("Profiles");
    for entry in std::fs::read_dir(profiles).ok()?.flatten() {
        let Ok(prefs) = std::fs::read_to_string(entry.path().join("prefs.js")) else { continue };
        if let Some(dir) = pref_string(&prefs, "extensions.zotero.dataDir") {
            return Some(PathBuf::from(dir));
        }
    }
    None
}

/// `user_pref("<name>", "<value>");` → value, with JavaScript escapes undone.
fn pref_string(prefs: &str, name: &str) -> Option<String> {
    let needle = format!("user_pref(\"{name}\", \"");
    let start = prefs.find(&needle)? + needle.len();
    let mut out = String::new();
    let mut chars = prefs[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(chars.next()?),
            c => out.push(c),
        }
    }
    None
}

const PAPERS: &str = "
WITH field(itemID, name, value) AS (
  SELECT d.itemID, f.fieldName, v.value FROM itemData d JOIN fields f USING(fieldID) JOIN itemDataValues v USING(valueID))
SELECT att.key, parent.key, a.path, a.linkMode,
  COALESCE((SELECT value FROM field WHERE itemID = a.parentItemID AND name = 'title'),
           (SELECT value FROM field WHERE itemID = a.itemID AND name = 'title'), ''),
  (SELECT value FROM field WHERE itemID = a.parentItemID AND name = 'date'),
  (SELECT value FROM field WHERE itemID = a.parentItemID AND name IN ('publicationTitle', 'proceedingsTitle', 'conferenceName') LIMIT 1),
  (SELECT json_group_array(name) FROM (
     SELECT TRIM(c.firstName || ' ' || c.lastName) AS name FROM itemCreators ic JOIN creators c USING(creatorID)
     WHERE ic.itemID = a.parentItemID ORDER BY ic.orderIndex)),
  (SELECT json_group_array(co.collectionName) FROM collectionItems ci JOIN collections co USING(collectionID)
     WHERE ci.itemID = COALESCE(a.parentItemID, a.itemID)),
  COALESCE(parent.dateAdded, att.dateAdded)
FROM itemAttachments a
JOIN items att ON att.itemID = a.itemID
LEFT JOIN items parent ON parent.itemID = a.parentItemID
WHERE a.contentType = 'application/pdf'
  AND a.itemID NOT IN (SELECT itemID FROM deletedItems)
  AND (a.parentItemID IS NULL OR a.parentItemID NOT IN (SELECT itemID FROM deletedItems))
";

/// Zotero's link modes: imported file, imported URL, linked file, linked URL.
const LINKED_FILE: i64 = 2;

impl Zotero {
    pub fn new(root: PathBuf, cache_dir: &Path) -> Self {
        Self { root, snapshot: cache_dir.join("zotero.sqlite") }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Copies `zotero.sqlite` when it changed since the last copy.
    fn refresh(&self) -> Result<()> {
        let src = self.root.join("zotero.sqlite");
        let src_meta = std::fs::metadata(&src).with_context(|| format!("open {}", src.display()))?;
        if let Ok(copy) = std::fs::metadata(&self.snapshot) {
            if copy.len() == src_meta.len() && copy.modified()? >= src_meta.modified()? {
                return Ok(());
            }
        }
        if let Some(dir) = self.snapshot.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.snapshot.with_extension("sqlite.tmp");
        std::fs::copy(&src, &tmp).with_context(|| format!("copy {}", src.display()))?;
        std::fs::rename(&tmp, &self.snapshot)?;
        Ok(())
    }

    /// Every PDF in the library whose file is there.
    pub fn papers(&self) -> Result<Vec<Paper>> {
        self.refresh()?;
        let conn = Connection::open_with_flags(&self.snapshot, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let mut stmt = conn.prepare(PAPERS)?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, String>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (key, item_key, path, link_mode, title, date, venue, authors, collections, added) = row?;
            let Some(path) = path.and_then(|p| self.file_path(&key, &p, link_mode)) else { continue };
            if !path.is_file() {
                continue;
            }
            let list = |json: Option<String>| -> Vec<String> {
                let v: Vec<String> = json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
                v.into_iter().filter(|s| !s.trim().is_empty()).collect()
            };
            let title = if title.trim().is_empty() {
                path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            } else {
                title
            };
            let mut collections = list(collections);
            collections.sort();
            collections.dedup();
            out.push(Paper {
                key,
                item_key,
                title,
                authors: list(authors),
                year: date.and_then(|d| year_of(&d)),
                venue: venue.filter(|v| !v.trim().is_empty()),
                collections,
                added,
                path,
            });
        }
        Ok(out)
    }

    /// `storage:<file>` lives in the attachment's own folder; a linked file is an absolute path.
    fn file_path(&self, key: &str, path: &str, link_mode: i64) -> Option<PathBuf> {
        if let Some(name) = path.strip_prefix("storage:") {
            return Some(self.root.join("storage").join(key).join(name));
        }
        // `attachments:` is relative to a base folder set in Zotero; not supported.
        (link_mode == LINKED_FILE && Path::new(path).is_absolute()).then(|| PathBuf::from(path))
    }
}

/// The first four-digit year in a Zotero date ("2024-08-04 2024-08-04", "March 2017").
fn year_of(date: &str) -> Option<String> {
    let bytes = date.as_bytes();
    (0..bytes.len().saturating_sub(3))
        .find(|&i| {
            bytes[i..i + 4].iter().all(u8::is_ascii_digit)
                && !bytes.get(i + 4).is_some_and(u8::is_ascii_digit)
                && (i == 0 || !bytes[i - 1].is_ascii_digit())
        })
        .map(|i| date[i..i + 4].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs() {
        let js = r#"user_pref("extensions.zotero.dataDir", "C:\\Users\\me\\Zotero");"#;
        assert_eq!(pref_string(js, "extensions.zotero.dataDir").as_deref(), Some(r"C:\Users\me\Zotero"));
        assert_eq!(pref_string(js, "other"), None);
    }

    #[test]
    fn years() {
        assert_eq!(year_of("2024-08-04 2024-08-04").as_deref(), Some("2024"));
        assert_eq!(year_of("March 2017").as_deref(), Some("2017"));
        assert_eq!(year_of("n.d."), None);
        assert_eq!(year_of("12345"), None);
    }
}

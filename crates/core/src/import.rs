//! Calibre book → cleaned sentences in the store.

use std::sync::Mutex;

use anyhow::{Result, bail};

use crate::calibre::{Book, Library};
use crate::clean::{self, Lang};
use crate::epub;
use crate::store::{Source, Store};

/// Only EPUB is read. Other formats are converted in Calibre by the user;
/// Auris does not convert them itself.
pub fn can_import(book: &Book) -> bool {
    book.formats.iter().any(|f| f == "EPUB")
}

/// Imports (or re-imports, if the source or cleaner changed) a book. Returns
/// whether any work was done. The store is locked only to check and to save,
/// not while the book is parsed, so other requests are not held up by a big book.
pub fn ensure(store: &Mutex<Store>, lib: &Library, book: &Book) -> Result<bool> {
    let Some(path) = lib.format_path(book, "EPUB") else {
        bail!("没有 EPUB 格式（现有：{}），请先在 Calibre 里转换", book.formats.join(", "));
    };
    let meta = std::fs::metadata(&path)?;
    let mtime = meta.modified()?.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let source = Source { path: path.to_string_lossy().into_owned(), size: meta.len() as i64, mtime };
    let key = book.key();
    if store.lock().unwrap().imported_source(&key)?.as_ref() == Some(&source) {
        return Ok(false);
    }
    let doc = epub::read(&path)?;
    let lang = book
        .languages
        .iter()
        .find_map(|l| Lang::from_code(l))
        .or_else(|| doc.language.as_deref().and_then(Lang::from_code))
        .unwrap_or(Lang::Zh);
    let chapters = clean::process(&doc, lang);
    if chapters.is_empty() {
        bail!("这本书没有可朗读的文字（可能是扫描版或纯图片）");
    }
    store.lock().unwrap().save_import(&key, &book.title, lang, &source, &chapters)?;
    Ok(true)
}

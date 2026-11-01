//! Calibre book → cleaned sentences in the store.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use anyhow::{Context, Result, bail};

use crate::calibre::{Book, Library};
use crate::clean::{self, Lang};
use crate::config::Config;
use crate::epub;
use crate::store::{Source, Store};

/// Formats that `ebook-convert` can turn into EPUB for us.
const CONVERTIBLE: &[&str] = &["AZW3", "MOBI", "AZW", "KF8"];

pub fn can_import(book: &Book) -> bool {
    book.formats.iter().any(|f| f == "EPUB" || CONVERTIBLE.contains(&f.as_str()))
}

/// Imports (or re-imports, if the source or cleaner changed) a book. Returns
/// whether any work was done. The store is locked only to check and to save,
/// not while the book is parsed, so other requests are not held up by a big book.
pub fn ensure(store: &Mutex<Store>, lib: &Library, cfg: &Config, book: &Book) -> Result<bool> {
    let path = epub_for(lib, cfg, book)?;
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

fn epub_for(lib: &Library, cfg: &Config, book: &Book) -> Result<PathBuf> {
    if let Some(p) = lib.format_path(book, "EPUB") {
        return Ok(p);
    }
    let Some(src) = CONVERTIBLE.iter().find_map(|f| lib.format_path(book, f)) else {
        bail!("没有 EPUB/MOBI/AZW3 格式（现有：{}）", book.formats.join(", "));
    };
    let out = cfg.cache_dir.join("converted").join(format!("{}-{}.epub", book.lib, book.id));
    if is_newer(&out, &src) {
        return Ok(out);
    }
    let dir = cfg.calibre_dir.as_ref().context("需要 Calibre 的 ebook-convert 来转换此格式；请设置 AURIS_CALIBRE_DIR")?;
    std::fs::create_dir_all(out.parent().unwrap())?;
    let tmp = out.with_extension("tmp.epub");
    let status = Command::new(dir.join("ebook-convert"))
        .arg(&src)
        .arg(&tmp)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .context("run ebook-convert")?;
    if !status.success() {
        bail!("ebook-convert 转换失败（可能有 DRM）");
    }
    std::fs::rename(&tmp, &out)?;
    Ok(out)
}

fn is_newer(a: &Path, b: &Path) -> bool {
    let m = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    matches!((m(a), m(b)), (Some(a), Some(b)) if a >= b)
}

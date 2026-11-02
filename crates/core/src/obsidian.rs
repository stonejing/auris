//! Writes a paper's notes and looked-up words into the user's Obsidian vault,
//! one Markdown file per paper.
//!
//! Auris owns only the part between [`BEGIN`] and [`END`]; whatever the user
//! writes elsewhere in the file is kept.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::store::{PaperNote, PaperWord};
use crate::zotero::Paper;

pub const BEGIN: &str = "<!-- auris:begin -->";
pub const END: &str = "<!-- auris:end -->";

/// `<dir>\<paper title>.md`.
pub fn file_for(dir: &Path, paper: &Paper) -> PathBuf {
    dir.join(format!("{}.md", file_name(&paper.title)))
}

/// A title usable as a file name and as an Obsidian link target.
fn file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| if "\\/:*?\"<>|#^[]".contains(c) || c.is_control() { ' ' } else { c })
        .collect();
    let mut name = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > 120 {
        name = name.chars().take(120).collect::<String>().trim_end().to_string();
    }
    let name = name.trim_end_matches('.').to_string();
    if name.is_empty() { "Untitled paper".into() } else { name }
}

/// Opens the page in Zotero's own reader.
pub fn page_link(paper: &Paper, page: i64) -> String {
    format!("zotero://open-pdf/library/items/{}?page={page}", paper.key)
}

fn yaml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn frontmatter(paper: &Paper) -> String {
    let mut out = String::from("---\n");
    out += &format!("title: {}\n", yaml_str(&paper.title));
    if !paper.authors.is_empty() {
        out += "authors:\n";
        for a in &paper.authors {
            out += &format!("  - {}\n", yaml_str(a));
        }
    }
    if let Some(y) = &paper.year {
        out += &format!("year: {y}\n");
    }
    if let Some(v) = &paper.venue {
        out += &format!("venue: {}\n", yaml_str(v));
    }
    let item = paper.item_key.as_deref().unwrap_or(&paper.key);
    out += &format!("zotero: {}\n", yaml_str(&format!("zotero://select/library/items/{item}")));
    out += "tags:\n  - paper\n";
    out += "---\n";
    out
}

/// A table cell: one line, no column breaks.
fn cell(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").replace('|', "\\|")
}

/// The part of the file Auris writes.
pub fn block(paper: &Paper, notes: &[PaperNote], words: &[PaperWord]) -> String {
    let mut out = format!("{BEGIN}\n");
    out += "## 划线与笔记\n\n";
    if notes.is_empty() {
        out += "_还没有笔记。_\n\n";
    }
    for n in notes {
        for line in n.quote.lines().filter(|l| !l.trim().is_empty()) {
            out += &format!("> {}\n", line.trim());
        }
        out += &format!("> — [p.{}]({})\n\n", n.page, page_link(paper, n.page));
        if !n.note.trim().is_empty() {
            out += n.note.trim();
            out += "\n\n";
        }
    }
    out += "## 生词\n\n";
    if words.is_empty() {
        out += "_还没有查过词。_\n";
    } else {
        out += "| 词 | 释义 | 原句 | 页 |\n|---|---|---|---|\n";
        for w in words {
            out += &format!(
                "| **{}** | {} | {} | [{}]({}) |\n",
                cell(&w.term),
                cell(&w.meaning),
                cell(&w.sentence),
                w.page,
                page_link(paper, w.page)
            );
        }
    }
    out += &format!("{END}\n");
    out
}

/// The file with Auris's part replaced, or a new file around it.
pub fn merge(existing: Option<&str>, paper: &Paper, block: &str) -> String {
    match existing {
        None => format!("{}\n# {}\n\n{block}\n", frontmatter(paper), paper.title),
        Some(text) => match (text.find(BEGIN), text.find(END)) {
            (Some(a), Some(b)) if a < b => {
                let after = &text[b + END.len()..];
                let after = after.strip_prefix("\r\n").or_else(|| after.strip_prefix('\n')).unwrap_or(after);
                format!("{}{block}{after}", &text[..a])
            }
            // The markers were removed: add Auris's part again at the end.
            _ => format!("{}\n\n{block}", text.trim_end()),
        },
    }
}

/// Writes the paper's file in `dir`; returns its path.
pub fn write(dir: &Path, paper: &Paper, notes: &[PaperNote], words: &[PaperWord]) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let path = file_for(dir, paper);
    let existing = match std::fs::read_to_string(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
    };
    let text = merge(existing.as_deref(), paper, &block(paper, notes, words));
    if existing.as_deref() == Some(text.as_str()) {
        return Ok(path);
    }
    let tmp = path.with_extension("md.auris-tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path).with_context(|| format!("write {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper() -> Paper {
        Paper {
            key: "G56HECMF".into(),
            item_key: Some("ABCD1234".into()),
            title: "Attention: Is All you Need?".into(),
            authors: vec!["Ashish Vaswani".into()],
            year: Some("2017".into()),
            venue: None,
            collections: vec![],
            added: String::new(),
            path: PathBuf::new(),
        }
    }

    #[test]
    fn names() {
        assert_eq!(file_name("Attention: Is All you Need?"), "Attention Is All you Need");
        assert_eq!(file_name("  "), "Untitled paper");
    }

    #[test]
    fn keeps_the_users_text() {
        let p = paper();
        let first = merge(None, &p, &block(&p, &[], &[]));
        assert!(first.starts_with("---\ntitle: \"Attention: Is All you Need?\""));
        let edited = first.replace(END, &format!("{END}\n\nMy own thoughts."));
        let note = PaperNote { id: 1, paper: p.key.clone(), page: 3, quote: "We propose".into(), note: "key idea".into(), created_at: String::new() };
        let second = merge(Some(&edited), &p, &block(&p, &[note], &[]));
        assert!(second.contains("> We propose\n> — [p.3](zotero://open-pdf/library/items/G56HECMF?page=3)"));
        assert!(second.contains("My own thoughts."));
        assert_eq!(second.matches(BEGIN).count(), 1);
        assert!(!second.contains("还没有笔记"));
    }

    #[test]
    fn markers_removed() {
        let p = paper();
        let merged = merge(Some("my notes\n"), &p, &block(&p, &[], &[]));
        assert!(merged.starts_with("my notes\n\n<!-- auris:begin -->"));
    }
}

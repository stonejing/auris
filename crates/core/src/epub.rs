//! EPUB → chapters of plain-text blocks.
//!
//! Body text and images are kept: navigation, footnote references and notes,
//! ruby annotations and hidden elements are dropped here, before cleaning.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use scraper::{ElementRef, Html, Node};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockKind {
    Heading,
    Para,
    /// A picture; the block's text is its path inside the EPUB.
    Image,
}

#[derive(Debug, Clone)]
pub struct RawBlock {
    pub kind: BlockKind,
    /// Whitespace-collapsed text; `\n` marks an explicit `<br>`. For an image,
    /// its path inside the EPUB.
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct RawChapter {
    pub title: Option<String>,
    /// Depth in the table of contents (0: top level).
    pub level: i64,
    pub blocks: Vec<RawBlock>,
}

#[derive(Debug, Clone)]
pub struct Document {
    pub title: Option<String>,
    pub language: Option<String>,
    pub chapters: Vec<RawChapter>,
}

pub fn read(path: &Path) -> Result<Document> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip = Zip::new(zip::ZipArchive::new(BufReader::new(file))?);

    let container = zip.text("META-INF/container.xml")?;
    let container = roxmltree::Document::parse(&container)?;
    let opf_path = container
        .descendants()
        .find(|n| n.has_tag_name("rootfile"))
        .and_then(|n| n.attribute("full-path"))
        .ok_or_else(|| anyhow!("container.xml has no rootfile"))?
        .to_string();
    let opf_text = zip.text(&opf_path)?;
    let opf = roxmltree::Document::parse(&opf_text)?;
    let opf_dir = parent(&opf_path);

    let meta = |name: &str| {
        opf.descendants()
            .find(|n| n.tag_name().name() == name && n.parent().is_some_and(|p| p.tag_name().name() == "metadata"))
            .and_then(|n| n.text())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let title = meta("title");
    let language = meta("language");

    struct Item {
        href: String,
        media: String,
        props: String,
    }
    let mut manifest: HashMap<String, Item> = HashMap::new();
    for n in opf.descendants().filter(|n| n.tag_name().name() == "item") {
        let (Some(id), Some(href)) = (n.attribute("id"), n.attribute("href")) else { continue };
        manifest.insert(
            id.to_string(),
            Item {
                href: resolve(&opf_dir, href).0,
                media: n.attribute("media-type").unwrap_or("").to_string(),
                props: n.attribute("properties").unwrap_or("").to_string(),
            },
        );
    }
    let spine_node = opf.descendants().find(|n| n.tag_name().name() == "spine");
    let spine: Vec<&Item> = spine_node
        .map(|s| {
            s.children()
                .filter(|n| n.tag_name().name() == "itemref")
                .filter_map(|n| n.attribute("idref").and_then(|id| manifest.get(id)))
                .collect()
        })
        .unwrap_or_default();

    // Table of contents: EPUB 3 nav document, falling back to the EPUB 2 NCX.
    let nav_item = manifest.values().find(|i| i.props.split_whitespace().any(|p| p == "nav"));
    let mut toc: Vec<TocEntry> = Vec::new();
    if let Some(nav) = nav_item {
        if let Ok(text) = zip.text(&nav.href) {
            toc = parse_nav(&text, &parent(&nav.href));
        }
    }
    if toc.is_empty() {
        let ncx = spine_node
            .and_then(|s| s.attribute("toc"))
            .and_then(|id| manifest.get(id))
            .or_else(|| manifest.values().find(|i| i.media == "application/x-dtbncx+xml"));
        if let Some(ncx) = ncx {
            if let Ok(text) = zip.text(&ncx.href) {
                toc = parse_ncx(&text, &parent(&ncx.href));
            }
        }
    }
    // Several entries may share a target ("第二部分" and its first chapter
    // both pointing at one file): all are kept, in TOC order.
    let mut toc_map: HashMap<String, Vec<(String, i64)>> = HashMap::new();
    let mut toc_order: Vec<String> = Vec::new();
    let mut toc_labels: HashSet<String> = HashSet::new();
    for e in toc {
        toc_labels.insert(squash(&e.label));
        let entries = toc_map.entry(e.target.clone()).or_insert_with(|| {
            toc_order.push(e.target);
            Vec::new()
        });
        if !entries.iter().any(|(l, _)| *l == e.label) {
            entries.push((e.label, e.depth));
        }
    }

    let trust_toc = toc_map.len() >= 3;
    let nav_href = nav_item.map(|i| i.href.as_str());
    let mut chapters: Vec<RawChapter> = Vec::new();
    for item in spine {
        if !(item.media.contains("html") || item.href.ends_with(".html") || item.href.ends_with(".htm")) {
            continue;
        }
        if Some(item.href.as_str()) == nav_href {
            continue;
        }
        let Ok(html) = zip.text(&item.href) else { continue };
        let doc = Html::parse_document(&html);
        // Entries that start at the top of this file: those naming the file,
        // and those whose anchor is missing or is a footnote marker mid-text
        // (some converters point chapters at `#ch1-back`).
        let prefix = format!("{}#", item.href);
        let mut starts: Vec<(String, i64)> = toc_map.get(&item.href).cloned().unwrap_or_default();
        for key in toc_order.iter().filter(|k| k.starts_with(&prefix)) {
            if !is_body_anchor(&doc, &key[prefix.len()..]) {
                starts.extend(toc_map[key].iter().cloned());
            }
        }
        let mut walker = Walker::new(&item.href, &toc_map);
        for (title, _) in &starts {
            walker.seen_titles.insert(title.clone());
        }
        if let Some(body) = doc.root_element().children().filter_map(ElementRef::wrap).find(|e| e.value().name() == "body") {
            walker.walk(*body);
        }
        walker.flush();
        let toc_page = walker.is_toc_page();
        let mut events = walker.events;
        if toc_page {
            // Mostly links: not read. The TOC entries it holds stay, as titles
            // over what follows (a play's title page with its scene list).
            events.retain(|e| matches!(e, Event::Chapter(..)));
            if events.is_empty() && starts.is_empty() {
                continue;
            }
        }
        // A part's title page left out of the TOC, when the TOC names that
        // part elsewhere: its title is read there.
        if trust_toc
            && starts.is_empty()
            && !events.is_empty()
            && events.iter().all(|e| matches!(e, Event::Block(b) if b.kind == BlockKind::Heading && toc_labels.contains(&squash(&b.text))))
        {
            continue;
        }
        events.splice(0..0, starts.into_iter().map(|(title, depth)| Event::Chapter(title, depth)));
        if !trust_toc {
            // No usable TOC: headings and "第三章" / "Chapter 3" lines start chapters.
            let mut with_heads = Vec::with_capacity(events.len());
            let mut prev_chapter = false;
            for ev in events {
                if let Event::Block(b) = &ev {
                    let short = b.text.chars().count() <= 30;
                    if !prev_chapter && short && (b.kind == BlockKind::Heading || CHAPTER_LINE.is_match(&b.text)) {
                        with_heads.push(Event::Chapter(b.text.replace('\n', " "), 0));
                    }
                }
                prev_chapter = matches!(ev, Event::Chapter(..));
                with_heads.push(ev);
            }
            events = with_heads;
        }
        for ev in events {
            match ev {
                Event::Chapter(title, level) => chapters.push(RawChapter { title: Some(title), level, blocks: Vec::new() }),
                Event::Block(b) => match chapters.last_mut() {
                    Some(ch) => ch.blocks.push(b),
                    None => chapters.push(RawChapter { title: None, level: 0, blocks: vec![b] }),
                },
            }
        }
    }
    // A chapter holding nothing but its own title is a line of an in-book TOC,
    // unless entries nested under it follow ("ACT I" before its scenes): then
    // it stays, as its heading, to hold them in the table of contents.
    // A "Contents" entry counts as one too: its list is not for reading aloud.
    let empty: Vec<bool> = chapters
        .iter()
        .map(|c| match c.blocks.as_slice() {
            [] => true,
            [only] => c.title.as_deref() == Some(only.text.replace('\n', " ").as_str()),
            _ => is_contents(c.title.as_deref().unwrap_or("")),
        })
        .collect();
    let parent = |i: usize| chapters.get(i + 1).is_some_and(|next| next.level > chapters[i].level);
    // A title alone at its own level, with full entries after it, heads them
    // when a book has several such: the plays of a complete works, whose TOC
    // lists "THE TRAGEDY OF HAMLET" beside its acts rather than above them.
    // Title-only entries right after it at its level (the play's own
    // "Contents") are part of it, and are dropped. So is a title holding its
    // own "Contents" beneath it, with its acts again beside it.
    let lone = |i: usize| empty[i] && !parent(i);
    let titled_contents = |i: usize| chapters.get(i).is_some_and(|c| is_contents(c.title.as_deref().unwrap_or("")));
    let group = |i: usize| {
        let level = chapters[i].level;
        if titled_contents(i) {
            return false;
        }
        let mut j = i + 1;
        if lone(i) {
            if i > 0 && lone(i - 1) && chapters[i - 1].level == level {
                return false;
            }
            while j < chapters.len() && lone(j) && chapters[j].level == level {
                j += 1;
            }
        } else if parent(i) && titled_contents(i + 1) {
            while j < chapters.len() && chapters[j].level > level {
                j += 1;
            }
        } else {
            return false;
        }
        // Heading at least two entries at its level ("SCENE: England" before
        // a lone prologue is a line of the play, not a heading over it).
        // It ends where the next lone title at its level starts the next one,
        // and what it heads has parts of its own (acts holding scenes).
        let span: Vec<&RawChapter> = chapters[j..]
            .iter()
            .enumerate()
            .take_while(|&(k, n)| n.level > level || (n.level == level && !lone(j + k)))
            .map(|(_, n)| n)
            .collect();
        span.iter().filter(|n| n.level == level).count() >= 2 && span.iter().any(|n| n.level > level)
    };
    let mut groups: HashMap<i64, usize> = HashMap::new();
    for i in (0..chapters.len()).filter(|&i| group(i)) {
        *groups.entry(chapters[i].level).or_default() += 1;
    }
    let is_group = |i: usize| group(i) && groups[&chapters[i].level] >= 2;
    let mut kept: Vec<RawChapter> = Vec::with_capacity(chapters.len());
    // Open groups: (level, still inside the heading's own subtree).
    let mut open: Vec<(i64, bool)> = Vec::new();
    for i in 0..chapters.len() {
        let c = &chapters[i];
        // A group ends at an entry above it, or at the next group beside it.
        open.retain(|&(l, _)| c.level > l || (c.level == l && !is_group(i)));
        for g in open.iter_mut().filter(|g| g.0 == c.level) {
            g.1 = false;
        }
        let level = c.level + open.iter().filter(|&&(l, own)| c.level == l || !own).count() as i64;
        if is_group(i) {
            open.push((c.level, true));
        }
        if !empty[i] {
            kept.push(RawChapter { level, ..c.clone() });
        } else if (parent(i) || is_group(i)) && let Some(title) = &c.title {
            let heading = RawBlock { kind: BlockKind::Heading, text: title.clone() };
            kept.push(RawChapter { title: c.title.clone(), level, blocks: vec![heading] });
        }
    }
    let mut chapters = kept;
    nest_chapters(&mut chapters);

    Ok(Document { title, language, chapters })
}

/// Lightweight metadata extracted from an EPUB's OPF without parsing chapters.
#[derive(Debug, Clone)]
pub struct Metadata {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub languages: Vec<String>,
    pub description: Vec<String>,
    pub cover_href: Option<String>,
}

/// Reads only `container.xml` and the OPF metadata (fast enough for scanning a folder of EPUBs).
pub fn read_metadata(path: &Path) -> Result<Metadata> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip = Zip::new(zip::ZipArchive::new(BufReader::new(file))?);

    let container = zip.text("META-INF/container.xml")?;
    let container = roxmltree::Document::parse(&container)?;
    let opf_path = container
        .descendants()
        .find(|n| n.has_tag_name("rootfile"))
        .and_then(|n| n.attribute("full-path"))
        .ok_or_else(|| anyhow!("container.xml has no rootfile"))?
        .to_string();
    let opf_text = zip.text(&opf_path)?;
    let opf = roxmltree::Document::parse(&opf_text)?;
    let opf_dir = parent(&opf_path);

    let meta_all = |name: &str| -> Vec<String> {
        opf.descendants()
            .filter(|n| n.tag_name().name() == name && n.parent().is_some_and(|p| p.tag_name().name() == "metadata"))
            .filter_map(|n| n.text())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };
    let title = meta_all("title").into_iter().next();
    let authors = meta_all("creator");
    let languages = meta_all("language");
    let description = meta_all("description")
        .into_iter()
        .flat_map(|html| {
            let doc = Html::parse_fragment(&html);
            let text: String = doc.root_element().text().collect();
            text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect::<Vec<_>>()
        })
        .collect();

    let epub2_cover_id = opf
        .descendants()
        .find(|n| {
            n.tag_name().name() == "meta"
                && n.attribute("name").is_some_and(|v| v.eq_ignore_ascii_case("cover"))
        })
        .and_then(|n| n.attribute("content"))
        .map(str::to_string);

    let mut cover_href = None;
    let mut fallback_cover = None;
    for n in opf.descendants().filter(|n| n.tag_name().name() == "item") {
        let (Some(id), Some(href)) = (n.attribute("id"), n.attribute("href")) else { continue };
        let media = n.attribute("media-type").unwrap_or("");
        let props = n.attribute("properties").unwrap_or("");
        if props.split_whitespace().any(|p| p == "cover-image") || epub2_cover_id.as_deref() == Some(id) {
            if media.starts_with("image/") {
                cover_href = Some(resolve(&opf_dir, href).0);
                break;
            }
        }
        if fallback_cover.is_none()
            && media.starts_with("image/")
            && (id.to_ascii_lowercase().contains("cover") || href.to_ascii_lowercase().contains("cover"))
        {
            fallback_cover = Some(resolve(&opf_dir, href).0);
        }
    }

    Ok(Metadata { title, authors, languages, description, cover_href: cover_href.or(fallback_cover) })
}

/// A file inside the EPUB, such as an image a block names.
pub fn resource(path: &Path, name: &str) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    Zip::new(zip::ZipArchive::new(BufReader::new(file))?).bytes(name)
}

struct Zip {
    archive: zip::ZipArchive<BufReader<File>>,
    names: HashMap<String, String>,
}

impl Zip {
    fn new(archive: zip::ZipArchive<BufReader<File>>) -> Self {
        let names = (0..archive.len())
            .filter_map(|i| archive.name_for_index(i).and_then(|n| n.ok()).map(|n| n.to_string()))
            .map(|n| (n.to_lowercase(), n))
            .collect();
        Self { archive, names }
    }

    fn text(&mut self, name: &str) -> Result<String> {
        Ok(decode(&self.bytes(name)?))
    }

    fn bytes(&mut self, name: &str) -> Result<Vec<u8>> {
        let actual = self
            .names
            .get(&name.to_lowercase())
            .cloned()
            .ok_or_else(|| anyhow!("{name} not in epub"))?;
        let mut bytes = Vec::new();
        self.archive.by_name(&actual)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

/// UTF-8 unless the XML declaration or a meta charset says otherwise (older
/// Chinese EPUBs are sometimes GBK).
fn decode(bytes: &[u8]) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_lowercase();
    let label = ["encoding=\"", "encoding='", "charset="]
        .iter()
        .find_map(|key| {
            let start = head.find(key)? + key.len();
            let rest = &head[start..];
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))?;
            Some(rest[..end].to_string())
        });
    let encoding = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    let (text, _, _) = encoding.decode(bytes);
    text.into_owned()
}

fn parent(path: &str) -> String {
    match path.rfind('/') {
        Some(i) => path[..i].to_string(),
        None => String::new(),
    }
}

/// Resolve `href` against `base_dir`; returns (path, fragment).
fn resolve(base_dir: &str, href: &str) -> (String, Option<String>) {
    let href = percent_encoding::percent_decode_str(href).decode_utf8_lossy().to_string();
    let (path, frag) = match href.split_once('#') {
        Some((p, f)) => (p.to_string(), Some(f.to_string())),
        None => (href, None),
    };
    let mut parts: Vec<&str> = if base_dir.is_empty() { Vec::new() } else { base_dir.split('/').collect() };
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    (parts.join("/"), frag)
}

fn toc_key(base_dir: &str, href: &str) -> String {
    match resolve(base_dir, href) {
        (p, Some(f)) if !f.is_empty() => format!("{p}#{f}"),
        (p, _) => p,
    }
}

/// A line of the book's table of contents: where it points, what it says,
/// and how deeply it is nested (0: top level).
struct TocEntry {
    target: String,
    label: String,
    depth: i64,
}

/// Levels relative to the shallowest chapter; and when the table of contents
/// is flat, chapters following a "第一部分" / "Part One" line go inside it.
fn nest_chapters(chapters: &mut [RawChapter]) {
    let min = chapters.iter().map(|c| c.level).min().unwrap_or(0);
    for c in chapters.iter_mut() {
        c.level -= min;
    }
    if chapters.iter().any(|c| c.level > 0) {
        return;
    }
    let mut in_part = false;
    for c in chapters.iter_mut() {
        let title = c.title.as_deref().unwrap_or("");
        if PART_LINE.is_match(title) {
            in_part = true;
        } else if in_part && CHAPTER_IN_PART.is_match(title) {
            c.level = 1;
        } else {
            // An afterword or appendix after the last part's chapters.
            in_part = false;
        }
    }
}

static PART_LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)^\s*(第\s*[0-9零〇一二三四五六七八九十百千两]+\s*[部编卷篇]|(part|book|volume)\s+([0-9]+|[ivxlc]+|one|two|three|four|five|six|seven|eight|nine|ten)\b)").unwrap()
});

static CHAPTER_IN_PART: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)^\s*(第\s*[0-9零〇一二三四五六七八九十百千两]+\s*[章节回讲课]|chapter\s|[0-9]+[\s.、　])").unwrap()
});

fn parse_nav(text: &str, base_dir: &str) -> Vec<TocEntry> {
    let doc = Html::parse_document(text);
    let nav = doc
        .root_element()
        .descendants()
        .filter_map(ElementRef::wrap)
        .filter(|e| e.value().name() == "nav")
        .find(|e| e.value().attrs().any(|(k, v)| k.ends_with("type") && v.contains("toc")))
        .or_else(|| doc.root_element().descendants().filter_map(ElementRef::wrap).find(|e| e.value().name() == "nav"));
    let Some(nav) = nav else { return Vec::new() };
    nav.descendants()
        .filter_map(ElementRef::wrap)
        .filter(|e| e.value().name() == "a")
        .filter_map(|a| {
            let href = a.value().attr("href")?;
            let label = toc_label(&a.text().collect::<String>());
            let lists = a
                .ancestors()
                .take_while(|n| n.id() != nav.id())
                .filter(|n| matches!(n.value(), Node::Element(e) if matches!(e.name(), "ol" | "ul")))
                .count() as i64;
            (!label.is_empty()).then(|| TocEntry { target: toc_key(base_dir, href), label, depth: (lists - 1).max(0) })
        })
        .collect()
}

fn parse_ncx(text: &str, base_dir: &str) -> Vec<TocEntry> {
    let Ok(doc) = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() },
    ) else {
        return Vec::new();
    };
    doc.descendants()
        .filter(|n| n.tag_name().name() == "navPoint")
        .filter_map(|np| {
            let label = np
                .children()
                .find(|c| c.tag_name().name() == "navLabel")?
                .descendants()
                .find(|c| c.tag_name().name() == "text")?
                .text()?;
            let src = np.children().find(|c| c.tag_name().name() == "content")?.attribute("src")?;
            let label = toc_label(label);
            let depth = np.ancestors().filter(|n| n.tag_name().name() == "navPoint").count() as i64 - 1;
            (!label.is_empty()).then(|| TocEntry { target: toc_key(base_dir, src), label, depth })
        })
        .collect()
}

static CHAPTER_LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)^\s*(第\s*[0-9零〇一二三四五六七八九十百千两]+\s*[章节回部篇卷幕讲课]|序\s*[言章]?$|前言|后记|尾声|引子|楔子|(chapter|part|book)\s+([0-9]+|[ivxlc]+|one|two|three|four|five|six|seven|eight|nine|ten)\b|prologue|epilogue)").unwrap()
});

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A TOC line as shown. Some carry the caption of the picture set before the
/// heading ("He rode a black horse. CHAPTER III."): the heading is kept.
fn toc_label(s: &str) -> String {
    let s = collapse(s);
    match CAPTIONED_HEADING.captures(&s) {
        Some(c) => c[1].to_string(),
        None => s,
    }
}

static CAPTIONED_HEADING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^.+?[.!?’”]\s+((?:CHAPTER|Chapter|BOOK|Book|PART|Part|STAVE|Stave|LETTER|Letter)\s+(?:[0-9]+|[IVXLC]+)\b.{0,60})$").unwrap()
});

fn is_contents(title: &str) -> bool {
    let t = squash(title).to_lowercase();
    matches!(t.as_str(), "contents" | "tableofcontents" | "目录" | "目錄")
}

/// Text without any whitespace, for comparing titles set on one or two lines.
fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Whether `#id` in this page marks a place in the reading text: the element
/// exists and is not a footnote marker or a note (both skipped when read).
fn is_body_anchor(doc: &Html, id: &str) -> bool {
    let Some(el) = doc.root_element().descendants().filter_map(ElementRef::wrap).find(|e| e.value().id() == Some(id)) else {
        return false;
    };
    !std::iter::once(*el).chain(el.ancestors()).any(|n| match n.value() {
        Node::Element(e) => {
            is_note(e)
                || ((e.name() == "sup" || e.name() == "sub") && is_note_ref(n))
                || (e.name() == "a" && e.attr("href").is_some_and(|h| h.contains('#')) && is_note_ref_text(n))
        }
        _ => false,
    })
}

enum Event {
    /// A chapter starts: its title and depth in the table of contents.
    Chapter(String, i64),
    Block(RawBlock),
}

/// Stands in for `<br>` while text nodes are whitespace-collapsed.
const BR: char = '\u{2028}';

const SKIP: &[&str] = &[
    "head", "script", "style", "nav", "rt", "rp", "math", "audio", "video", "object", "iframe", "noscript",
    "title", "template",
];
const BLOCKS: &[&str] = &[
    "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "blockquote", "section", "article", "header", "footer", "aside",
    "figure", "figcaption", "table", "tr", "td", "th", "dd", "dt", "dl", "ul", "ol", "pre", "hr", "center", "main",
];

struct Walker<'a> {
    path: &'a str,
    toc: &'a HashMap<String, Vec<(String, i64)>>,
    events: Vec<Event>,
    buf: String,
    heading: bool,
    /// Depth of `<b>`/`<strong>`, and the characters of the pending block
    /// inside them: a short line all in bold is a subheading.
    in_bold: u32,
    bold_chars: usize,
    block_chars: usize,
    in_link: u32,
    link_chars: usize,
    total_chars: usize,
    seen_titles: HashSet<String>,
}

impl<'a> Walker<'a> {
    fn new(path: &'a str, toc: &'a HashMap<String, Vec<(String, i64)>>) -> Self {
        Self {
            path,
            toc,
            events: Vec::new(),
            buf: String::new(),
            heading: false,
            in_bold: 0,
            bold_chars: 0,
            block_chars: 0,
            in_link: 0,
            link_chars: 0,
            total_chars: 0,
            seen_titles: HashSet::new(),
        }
    }

    fn walk(&mut self, node: ego_tree::NodeRef<'_, Node>) {
        match node.value() {
            Node::Text(t) => {
                let n = t.chars().filter(|c| !c.is_whitespace()).count();
                self.total_chars += n;
                self.block_chars += n;
                if self.in_link > 0 {
                    self.link_chars += n;
                }
                if self.in_bold > 0 {
                    self.bold_chars += n;
                }
                self.buf.push_str(t);
            }
            Node::Element(e) => {
                let name = e.name();
                if SKIP.contains(&name) || is_note(e) || is_hidden(e) || is_boilerplate(e) {
                    return;
                }
                if (name == "sup" || name == "sub") && is_note_ref(node) {
                    return;
                }
                // `<a href="notes.html#n1">1</a>` without a <sup> wrapper.
                if name == "a" && e.attr("href").is_some_and(|h| h.contains('#')) && is_note_ref_text(node) {
                    return;
                }
                if let Some(id) = e.id() {
                    for (title, depth) in self.toc.get(&format!("{}#{}", self.path, id)).into_iter().flatten() {
                        if self.seen_titles.insert(title.clone()) {
                            self.flush();
                            self.events.push(Event::Chapter(title.clone(), *depth));
                        }
                    }
                }
                if name == "br" {
                    self.buf.push(BR);
                    return;
                }
                // `<img src>`, or `<svg><image xlink:href>` (common for covers).
                if matches!(name, "img" | "image") {
                    let src = e.attr("src").or_else(|| e.attrs().find(|(k, _)| k.ends_with("href")).map(|(_, v)| v));
                    if let Some(src) = src.filter(|s| !s.starts_with("data:")) {
                        self.flush();
                        let (path, _) = resolve(&parent(self.path), src);
                        self.events.push(Event::Block(RawBlock { kind: BlockKind::Image, text: path }));
                    }
                    return;
                }
                let block = BLOCKS.contains(&name);
                if block {
                    self.flush();
                    if matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                        self.heading = true;
                    }
                }
                let link = name == "a" && e.attr("href").is_some();
                if link {
                    self.in_link += 1;
                }
                let bold = matches!(name, "b" | "strong");
                if bold {
                    self.in_bold += 1;
                }
                for child in node.children() {
                    self.walk(child);
                }
                if link {
                    self.in_link -= 1;
                }
                if bold {
                    self.in_bold -= 1;
                }
                if block {
                    self.flush();
                }
            }
            _ => {}
        }
    }

    fn flush(&mut self) {
        let text = self
            .buf
            .split(BR)
            .map(collapse)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        self.buf.clear();
        let bold_line = self.block_chars > 0
            && self.bold_chars == self.block_chars
            && self.block_chars <= 30
            && !text.contains('\n')
            && !text.trim_end().ends_with(['。', '！', '？', '：', '!', '?', ':', '.', '…']);
        let kind = if (self.heading || bold_line) && !is_heading_misuse(&text) { BlockKind::Heading } else { BlockKind::Para };
        self.heading = false;
        self.bold_chars = 0;
        self.block_chars = 0;
        if !text.is_empty() {
            self.events.push(Event::Block(RawBlock { kind, text }));
        }
    }

    /// A page that is mostly links (an in-book table of contents) is not worth reading aloud.
    fn is_toc_page(&self) -> bool {
        let blocks = self.events.iter().filter(|e| matches!(e, Event::Block(_))).count();
        blocks >= 5 && self.link_chars * 10 > self.total_chars * 6
    }
}

/// Some books set footnotes (`<h6>①…</h6>`) or whole paragraphs in heading
/// tags for their look; those read as text, not as headings.
fn is_heading_misuse(text: &str) -> bool {
    text.starts_with(|c| ('①'..='⑳').contains(&c) || ('❶'..='❿').contains(&c)) || text.chars().count() > 60
}

fn epub_type(e: &scraper::node::Element) -> String {
    e.attrs()
        .filter(|(k, _)| *k == "epub:type" || *k == "role" || k.ends_with(":type"))
        .map(|(_, v)| v.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_note(e: &scraper::node::Element) -> bool {
    let t = epub_type(e);
    ["noteref", "footnote", "endnote", "rearnote"].iter().any(|k| t.contains(k))
}

/// Project Gutenberg's notice at the start and licence at the end of every
/// book (`<header id="pg-header">`, `<footer id="pg-footer">`, or `<div>`s in
/// older files), all marked `pg-boilerplate`.
fn is_boilerplate(e: &scraper::node::Element) -> bool {
    e.has_class("pg-boilerplate", scraper::CaseSensitivity::AsciiCaseInsensitive)
        || matches!(e.id(), Some("pg-header" | "pg-footer"))
}

fn is_hidden(e: &scraper::node::Element) -> bool {
    e.attr("hidden").is_some()
        || e.attr("style").is_some_and(|s| s.replace(' ', "").to_lowercase().contains("display:none"))
}

/// `<sup>[3]</sup>`, `<sup><a href="#n3">3</a></sup>`, `<sup>*</sup>` …
fn is_note_ref(node: ego_tree::NodeRef<'_, Node>) -> bool {
    let has_link = node.descendants().any(|n| matches!(n.value(), Node::Element(e) if e.name() == "a"));
    has_link || is_note_ref_text(node)
}

fn is_note_ref_text(node: ego_tree::NodeRef<'_, Node>) -> bool {
    let text: String = node
        .descendants()
        .filter_map(|n| match n.value() {
            Node::Text(t) => Some(t.to_string()),
            _ => None,
        })
        .collect();
    let core = text.trim().trim_matches(|c| "[]()（）〔〕【】".contains(c));
    !core.is_empty() && core.chars().count() <= 4 && core.chars().all(|c| c.is_ascii_digit() || "*†‡#注".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(html: &str) -> Vec<(BlockKind, String)> {
        let toc = HashMap::new();
        let mut w = Walker::new("a.html", &toc);
        let doc = Html::parse_document(html);
        let body = doc.root_element().children().filter_map(ElementRef::wrap).find(|e| e.value().name() == "body").unwrap();
        w.walk(*body);
        w.flush();
        w.events
            .into_iter()
            .filter_map(|e| match e {
                Event::Block(b) => Some((b.kind, b.text)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn drops_project_gutenberg_boilerplate() {
        let blocks = walk(
            r##"<html><body><header class="pg-boilerplate pgheader" id="pg-header">
              <h2 id="pg-header-heading">The Project Gutenberg eBook of Alice</h2>
              <div>This eBook is for the use of anyone anywhere.</div></header>
            <h1>Alice's Adventures in Wonderland</h1><p>Alice was beginning to get very tired.</p>
            <div class="pg-boilerplate pgheader footer" id="pg-footer"><h2>THE FULL PROJECT GUTENBERG LICENSE</h2>
              <p>To protect the Project Gutenberg mission…</p></div></body></html>"##,
        );
        let text: Vec<&str> = blocks.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(text, ["Alice's Adventures in Wonderland", "Alice was beginning to get very tired."]);
    }

    #[test]
    fn drops_notes_ruby_and_keeps_breaks() {
        let blocks = walk(
            r##"<html><body><h1>第一章</h1>
            <p>他说<sup><a href="n.html#1">[1]</a></sup>：<ruby>汉<rt>hàn</rt></ruby>字
              很好。</p>
            <p>床前明月光<br/>疑是地上霜</p>
            <p>He took the pass.<a href="notes.html#n1">1</a> See <a href="#ch2">Chapter 2</a>.</p>
            <aside epub:type="footnote"><p>注释内容</p></aside></body></html>"##,
        );
        assert_eq!(
            blocks,
            vec![
                (BlockKind::Heading, "第一章".into()),
                (BlockKind::Para, "他说：汉字 很好。".into()),
                (BlockKind::Para, "床前明月光\n疑是地上霜".into()),
                (BlockKind::Para, "He took the pass. See Chapter 2.".into()),
            ]
        );
    }

    #[test]
    fn keeps_images_and_demotes_notes_set_as_headings() {
        let blocks = walk(
            r##"<html><body><h2>第2章</h2><p>正文<img src="images/fig.jpg"/>继续</p>
            <h6>①在这一点上，价值网的概念与多西的技术范式理论之间有异曲同工之妙。</h6>
            <br/><u><b>价值的衡量标准</b></u><p><b>注意！</b></p><p>在<b>不同</b>的价值网</p>
            <svg><image xlink:href="../cover.jpg"/></svg></body></html>"##,
        );
        assert_eq!(
            blocks,
            vec![
                (BlockKind::Heading, "第2章".into()),
                (BlockKind::Para, "正文".into()),
                (BlockKind::Image, "images/fig.jpg".into()),
                (BlockKind::Para, "继续".into()),
                (BlockKind::Para, "①在这一点上，价值网的概念与多西的技术范式理论之间有异曲同工之妙。".into()),
                (BlockKind::Heading, "价值的衡量标准".into()),
                (BlockKind::Para, "注意！".into()),
                (BlockKind::Para, "在不同的价值网".into()),
                (BlockKind::Image, "cover.jpg".into()),
            ]
        );
    }

    fn chapters(titles: &[(&str, i64)]) -> Vec<RawChapter> {
        titles.iter().map(|(t, l)| RawChapter { title: Some(t.to_string()), level: *l, blocks: Vec::new() }).collect()
    }

    fn levels(chs: &[RawChapter]) -> Vec<i64> {
        chs.iter().map(|c| c.level).collect()
    }

    #[test]
    fn chapters_go_inside_parts_of_a_flat_toc() {
        let mut chs = chapters(&[
            ("引言", 0),
            ("第一部分 为什么大企业会失败", 0),
            ("第1章 大企业为什么会失败", 0),
            ("第2章 价值网和创新推动力", 0),
            ("第二部分 管理破坏性技术变革", 0),
            ("第5章 把开发破坏性技术的职责", 0),
            ("致谢", 0),
        ]);
        nest_chapters(&mut chs);
        assert_eq!(levels(&chs), [0, 0, 1, 1, 0, 1, 0]);
        // A nested TOC is taken as it is, counted from its shallowest entry.
        let mut chs = chapters(&[("Part One", 1), ("Chapter 1", 2), ("Notes", 1)]);
        nest_chapters(&mut chs);
        assert_eq!(levels(&chs), [0, 1, 0]);
    }

    #[test]
    fn reads_toc_depth() {
        let ncx = r#"<ncx><navMap>
            <navPoint><navLabel><text>Part One</text></navLabel><content src="p1.html"/>
              <navPoint><navLabel><text>Chapter 1</text></navLabel><content src="c1.html"/></navPoint></navPoint>
            </navMap></ncx>"#;
        let d: Vec<_> = parse_ncx(ncx, "").into_iter().map(|e| (e.label, e.depth)).collect();
        assert_eq!(d, [("Part One".to_string(), 0), ("Chapter 1".to_string(), 1)]);
        let nav = r#"<html><body><nav epub:type="toc"><ol>
            <li><a href="p1.html">Part One</a><ol><li><a href="c1.html">Chapter 1</a></li></ol></li>
            </ol></nav></body></html>"#;
        let d: Vec<_> = parse_nav(nav, "").into_iter().map(|e| (e.label, e.depth)).collect();
        assert_eq!(d, [("Part One".to_string(), 0), ("Chapter 1".to_string(), 1)]);
    }

    #[test]
    fn footnote_markers_are_not_chapter_anchors() {
        let doc = Html::parse_document(
            r##"<html><body><h1 id="top">第1章</h1><p>八年级<a id="ch1-back" href="a.html#ch1"><sup>(1)</sup></a>都没能念完。</p>
            <p>正文<sup id="r2"><a href="#n2">2</a></sup></p><aside epub:type="footnote" id="n2">注</aside></body></html>"##,
        );
        assert!(is_body_anchor(&doc, "top"));
        assert!(!is_body_anchor(&doc, "ch1-back"));
        assert!(!is_body_anchor(&doc, "r2"));
        assert!(!is_body_anchor(&doc, "n2"));
        assert!(!is_body_anchor(&doc, "missing"));
    }

    #[test]
    fn drops_picture_captions_from_toc_labels() {
        assert_eq!(toc_label("He rode a black horse. CHAPTER III."), "CHAPTER III.");
        assert_eq!(toc_label("I hope Mr. Bingley will like it.  CHAPTER II."), "CHAPTER II.");
        assert_eq!(toc_label("Chapter I. The Beginning"), "Chapter I. The Beginning");
        assert_eq!(toc_label("Mr. Darcy"), "Mr. Darcy");
        assert!(is_contents("Table of Contents") && is_contents("目 录") && !is_contents("Contents of the Dead Man's Pocket"));
    }

    #[test]
    fn resolves_relative_hrefs() {
        assert_eq!(resolve("OEBPS/Text", "../Text/ch%201.xhtml#a"), ("OEBPS/Text/ch 1.xhtml".into(), Some("a".into())));
        assert_eq!(resolve("", "a.html"), ("a.html".into(), None));
    }
}

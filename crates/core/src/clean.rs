//! Turns raw EPUB blocks into sentences fit for display and for TTS.
//!
//! Every sentence keeps two texts: `raw` (shown and highlighted) and `tts`
//! (sent to the voice). A sentence whose `tts` is empty is displayed but
//! skipped during playback.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::epub::{BlockKind, Document, RawBlock, RawChapter};

/// Bump when the output of this module changes, so imported books get re-processed.
pub const VERSION: u32 = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Zh,
    En,
    Ja,
}

impl Lang {
    /// Accepts Calibre/ISO codes such as `zho`, `zh-CN`, `eng`, `jpn`.
    pub fn from_code(code: &str) -> Option<Lang> {
        let c = code.to_lowercase();
        let c = c.split(['-', '_']).next().unwrap_or("");
        match c {
            "zh" | "zho" | "chi" | "cmn" => Some(Lang::Zh),
            "en" | "eng" => Some(Lang::En),
            "ja" | "jpn" => Some(Lang::Ja),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
            Lang::Ja => "ja",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sentence {
    pub raw: String,
    pub tts: String,
    pub lang: Lang,
    /// The source had a line break (`<br>`) after this sentence.
    pub line_end: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Para {
    pub kind: BlockKind,
    pub sentences: Vec<Sentence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub paras: Vec<Para>,
    /// Depth in the table of contents (0: top level).
    pub level: i64,
}

pub fn process(doc: &Document, book_lang: Lang) -> Vec<Chapter> {
    let unwrapped;
    let doc = match line_width(doc) {
        Some(width) => {
            unwrapped = unwrap_lines(doc, width);
            &unwrapped
        }
        None => doc,
    };
    let boilerplate = repeated_lines(doc);
    // Sentence splitting is most of an import's time, and blocks are independent
    // (per block rather than per chapter: some books are a few huge volumes).
    let blocks: Vec<_> = doc.chapters.iter().flat_map(|ch| &ch.blocks).collect();
    let mut split = par_map(&blocks, |block| {
        if block.kind == BlockKind::Image {
            // Shown, never spoken: the path stands in for the text.
            let picture = Sentence { raw: block.text.clone(), tts: String::new(), lang: book_lang, line_end: false };
            return Some(Para { kind: BlockKind::Image, sentences: vec![picture] });
        }
        if block.kind == BlockKind::Para && boilerplate.contains(block.text.trim()) {
            return None;
        }
        let sentences = split_block(&block.text, book_lang);
        (!sentences.is_empty()).then(|| Para { kind: block.kind, sentences })
    })
    .into_iter();
    let mut out = Vec::new();
    for (i, ch) in doc.chapters.iter().enumerate() {
        let paras: Vec<Para> = split.by_ref().take(ch.blocks.len()).flatten().collect();
        if paras.is_empty() {
            continue;
        }
        let title = ch
            .title
            .clone()
            .or_else(|| paras.iter().find(|p| p.kind == BlockKind::Heading).map(|p| joined(p)))
            .unwrap_or_else(|| {
                let Some(text) = paras.iter().find(|p| p.kind != BlockKind::Image) else {
                    return if i == 0 { "封面" } else { "插图" }.to_string();
                };
                let first: String = joined(text).chars().take(16).collect();
                if i == 0 { format!("开头 · {first}") } else { first }
            });
        split_huge(fix_cjk_spaces(&title), ch.level, paras, &mut out);
    }
    out
}

/// Ends a paragraph: terminal punctuation, optionally followed by closing quotes.
fn ends_paragraph(text: &str) -> bool {
    let t = text.trim_end().trim_end_matches(|c| CLOSERS.contains(c));
    t.ends_with(['。', '！', '？', '!', '?', '…', '.'])
}

/// EPUBs converted from PDF often keep every printed line as its own `<p>`, so
/// each line would end a sentence. Returns the typical line width when most
/// paragraphs of the book stop mid-sentence like that.
fn line_width(doc: &Document) -> Option<usize> {
    let mut lens: Vec<usize> = Vec::new();
    let mut open = 0;
    for b in doc.chapters.iter().flat_map(|c| &c.blocks) {
        let n = b.text.chars().count();
        if b.kind == BlockKind::Para && n >= 8 {
            lens.push(n);
            open += usize::from(!ends_paragraph(&b.text));
        }
    }
    if lens.len() < 50 || open * 2 < lens.len() {
        return None;
    }
    lens.sort_unstable();
    Some(lens[lens.len() / 2])
}

/// Joins each full-width line that stops mid-sentence with the line after it.
/// Short lines (headings, the last line of a paragraph) are left alone.
fn unwrap_lines(doc: &Document, width: usize) -> Document {
    let chapters = doc
        .chapters
        .iter()
        .map(|ch| {
            let mut blocks: Vec<RawBlock> = Vec::with_capacity(ch.blocks.len());
            let mut open = false;
            for b in &ch.blocks {
                match blocks.last_mut() {
                    Some(prev) if open && b.kind == BlockKind::Para => {
                        if prev.text.ends_with('-') && b.text.starts_with(|c: char| c.is_lowercase()) {
                            prev.text.pop();
                        } else {
                            prev.text.push(' ');
                        }
                        prev.text.push_str(&b.text);
                    }
                    _ => blocks.push(b.clone()),
                }
                open = b.kind == BlockKind::Para
                    && b.text.chars().count() * 10 >= width * 7
                    && !ends_paragraph(&b.text);
            }
            RawChapter { title: ch.title.clone(), level: ch.level, blocks }
        })
        .collect();
    Document { title: doc.title.clone(), language: doc.language.clone(), chapters }
}

/// `items.iter().map(f)` over all cores, in order. Workers take one item at a
/// time, so a run of slow items does not leave the others idle.
fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(items.len());
    if threads <= 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        mine.push((i, f(item)));
                    }
                    mine
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

const PART_SOFT: usize = 300;
const PART_HARD: usize = 2000;

/// Whole-volume "chapters" (thousands of paragraphs) are split at their inner
/// headings so a chapter stays a sensible unit to load and navigate.
fn split_huge(title: String, level: i64, paras: Vec<Para>, out: &mut Vec<Chapter>) {
    let total: usize = paras.iter().map(|p| p.sentences.len()).sum();
    if total <= PART_HARD {
        out.push(Chapter { title, paras, level });
        return;
    }
    let mut part: Vec<Para> = Vec::new();
    let mut part_title = title.clone();
    let mut count = 0;
    let mut n = 1;
    for p in paras {
        let at_heading = p.kind == BlockKind::Heading && count >= PART_SOFT;
        if at_heading || count >= PART_HARD {
            out.push(Chapter { title: std::mem::take(&mut part_title), paras: std::mem::take(&mut part), level });
            n += 1;
            part_title = if at_heading { format!("{title} · {}", joined(&p)) } else { format!("{title}（{n}）") };
            count = 0;
        }
        count += p.sentences.len();
        part.push(p);
    }
    if !part.is_empty() {
        out.push(Chapter { title: part_title, paras: part, level });
    }
}

fn joined(p: &Para) -> String {
    p.sentences.iter().map(|s| s.raw.as_str()).collect::<Vec<_>>().join("")
}

/// Short lines repeated across many chapters are running headers, watermarks or ads.
fn repeated_lines(doc: &Document) -> HashSet<String> {
    let n = doc.chapters.len();
    if n < 4 {
        return HashSet::new();
    }
    let mut seen: HashMap<&str, HashSet<usize>> = HashMap::new();
    for (i, ch) in doc.chapters.iter().enumerate() {
        for b in &ch.blocks {
            let t = b.text.trim();
            if b.kind == BlockKind::Para && t.chars().count() <= 40 {
                seen.entry(t).or_default().insert(i);
            }
        }
    }
    seen.into_iter()
        .filter(|(_, chs)| chs.len() >= 3 && chs.len() * 4 >= n)
        .map(|(t, _)| t.to_string())
        .collect()
}

pub fn split_block(text: &str, book_lang: Lang) -> Vec<Sentence> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.split('\n').collect();
    // "1:1 In the beginning…": a paragraph of numbered verses (or one that
    // starts mid-verse, with a verse run on after a clause). The numbers stay
    // on screen but are not read out.
    let verses = VERSE_NUMBER.find(text).is_some_and(|m| text[..m.start()].trim().is_empty()) || VERSE_RUN_ON.is_match(text);
    for (li, line) in lines.iter().enumerate() {
        let line = fix_cjk_spaces(line);
        let pieces = split_sentences(&line);
        let count = pieces.len();
        for (pi, raw) in pieces.into_iter().enumerate() {
            let lang = detect_lang(&raw).unwrap_or(book_lang);
            let mut tts = to_tts(&raw, lang);
            if verses {
                tts = VERSE_NUMBER.replace_all(&tts, "$1$2").trim_start().to_string();
            }
            // Verses run on after a clause ("…and years: 1:15 And let them be…"),
            // also in a paragraph that starts mid-verse.
            if VERSE_RUN_ON.is_match(&tts) {
                tts = VERSE_RUN_ON.replace_all(&tts, "$1 $2").to_string();
            }
            out.push(Sentence { raw, tts, lang, line_end: pi + 1 == count && li + 1 < lines.len() });
        }
    }
    out
}

pub fn is_han(c: char) -> bool {
    matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{2FA1F}')
}

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}') && c != '・' && c != 'ー'
}

/// CJK characters plus CJK punctuation: no spaces belong between two of these.
fn is_cjk_like(c: char) -> bool {
    is_han(c) || is_kana(c) || matches!(c, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FF65}' | '“' | '”' | '‘' | '’' | '…' | '—' | '·')
}

/// Returns `None` when there is nothing to judge by (digits, symbols).
pub fn detect_lang(s: &str) -> Option<Lang> {
    let (mut han, mut kana) = (0usize, 0usize);
    for c in s.chars() {
        if is_han(c) {
            han += 1;
        } else if is_kana(c) {
            kana += 1;
        }
    }
    let words = LATIN_WORD.find_iter(s).count();
    if kana >= 2 || (kana > 0 && han == 0) {
        Some(Lang::Ja)
    } else if han > 0 && han * 2 >= words {
        Some(Lang::Zh)
    } else if words > 0 {
        Some(Lang::En)
    } else if han > 0 {
        Some(Lang::Zh)
    } else {
        None
    }
}

/// Collapses whitespace and removes spaces between CJK characters, which
/// conversions and hand-made EPUBs often leave behind.
pub fn fix_cjk_spaces(s: &str) -> String {
    let chars: Vec<char> = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == ' ' {
            let prev = chars[..i].last().copied();
            let next = chars.get(i + 1).copied();
            if prev.is_some_and(is_cjk_like) && next.is_some_and(is_cjk_like) {
                continue;
            }
        }
        out.push(c);
    }
    out
}

const CLOSERS: &str = "”’」』）)】》〉\"'";
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "st", "jr", "sr", "prof", "vs", "etc", "e.g", "i.e", "no", "fig", "inc", "ltd", "mt", "co",
    "gen", "col", "lt", "sgt", "capt", "rev", "vol", "ch", "pp", "p", "u.s", "u.k", "a.m", "p.m", "approx", "dept",
];

fn split_sentences(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let terminal = match c {
            '。' | '！' | '？' | '!' | '?' | '；' => true,
            '…' => {
                // "……" ends a sentence only when CJK text follows or the line ends.
                let mut j = i;
                while j < chars.len() && chars[j] == '…' {
                    j += 1;
                }
                i = j - 1;
                chars[j..].iter().find(|c| !CLOSERS.contains(**c) && !c.is_whitespace()).is_none_or(|c| is_cjk_like(*c))
            }
            '.' => is_period_end(&chars, i),
            _ => false,
        };
        i += 1;
        if terminal {
            while i < chars.len() && (CLOSERS.contains(chars[i]) || "。！？!?…".contains(chars[i])) {
                i += 1;
            }
            // `"Really?" she asked.` — a lowercase continuation keeps the sentence going.
            if chars[i..].iter().find(|c| !c.is_whitespace()).is_some_and(|c| c.is_lowercase()) {
                continue;
            }
            push_piece(&mut out, &chars[start..i]);
            start = i;
        }
    }
    push_piece(&mut out, &chars[start..]);
    out.into_iter().flat_map(|s| split_long(&s)).collect()
}

fn push_piece(out: &mut Vec<String>, piece: &[char]) {
    let s: String = piece.iter().collect::<String>().trim().to_string();
    if s.is_empty() {
        return;
    }
    // A fragment of only closing marks belongs to the previous sentence.
    if s.chars().all(|c| CLOSERS.contains(c) || c.is_ascii_punctuation()) {
        if let Some(last) = out.last_mut() {
            last.push_str(&s);
            return;
        }
    }
    out.push(s);
}

fn is_period_end(chars: &[char], i: usize) -> bool {
    // Must be followed by whitespace/closer/end, not part of "3.5" or "a.b".
    let next = chars.get(i + 1).copied();
    if !next.is_none_or(|c| c.is_whitespace() || CLOSERS.contains(c)) {
        return false;
    }
    // The word before the period.
    let mut j = i;
    while j > 0 && (chars[j - 1].is_alphanumeric() || chars[j - 1] == '.') {
        j -= 1;
    }
    let word: String = chars[j..i].iter().collect::<String>().to_lowercase();
    if ABBREVIATIONS.contains(&word.as_str()) {
        return false;
    }
    // Initials: "J. K. Rowling".
    if word.chars().count() == 1 && word.chars().all(|c| c.is_alphabetic()) && chars[i - 1].is_uppercase() {
        return false;
    }
    // A lowercase continuation means the period did not end the sentence.
    let following = chars[i + 1..].iter().find(|c| !c.is_whitespace() && !CLOSERS.contains(**c));
    !following.is_some_and(|c| c.is_lowercase())
}

/// Very long sentences hurt both TTS latency and click-to-seek; break them at commas.
fn split_long(s: &str) -> Vec<String> {
    let cjk = s.chars().filter(|c| is_han(*c)).count() * 2 > s.chars().count();
    let limit = if cjk { 120 } else { 280 };
    if s.chars().count() <= limit {
        return vec![s.to_string()];
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        cur.push(c);
        let soft = matches!(c, '，' | '、' | '：' | ',' | ':' | '—') && cur.chars().count() >= limit / 2;
        if soft || cur.chars().count() >= limit * 3 / 2 {
            out.push(std::mem::take(&mut cur).trim().to_string());
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

static LATIN_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z]+(?:['’][A-Za-z]+)?").unwrap());
static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:https?://|www\.)[^\s，。）)\]】]+|[\w.+-]+@[\w-]+\.[\w.-]+").unwrap());
static NOTE_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\d{1,3}\]|［\d{1,3}］|〔\d{1,3}〕|【\d{1,3}】|\[注\d*\]|[\u{2460}-\u{2473}\u{3251}-\u{325F}\u{32B1}-\u{32BF}¹²³\u{2070}-\u{2079}]").unwrap()
});
static DECOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\u{2190}-\u{21FF}\u{2500}-\u{27BF}\u{2B00}-\u{2BFF}\u{1F000}-\u{1FAFF}\u{FE0F}\u{200B}-\u{200D}\u{2060}\u{FEFF}•▪▫◦※§¶†‡]").unwrap()
});
static RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[-=_~*#.·。]{3,}|-{2,}|(?:\*\s*){3,}").unwrap());
static MARKDOWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*|__|`|^#{1,6}\s+").unwrap());
static EMPTY_BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s*\)|（\s*）|\[\s*\]|【\s*】|《\s*》").unwrap());
static RANGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d)\s*[~～–—-]\s*(\d)").unwrap());
/// A chapter:verse number before a verse's first word, at the start or after a
/// space; group 1 is that space, group 2 where the verse's text begins.
static VERSE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(^|\s)\d{1,3}:\d{1,3}\s+(["“‘'(]?\p{L})"#).unwrap());
/// A chapter:verse number after a clause's punctuation, before a capitalized
/// word: a verse run on into the same paragraph. A time ("at 10:30 the") has
/// no punctuation before it.
static VERSE_RUN_ON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"([:;,.!?])\s+\d{1,3}:\d{1,3}\s+(["“‘'(]?\p{Lu})"#).unwrap());
static EN_NOTE_NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([A-Za-z][.,;:!?"”’)])\d{1,3}\b"#).unwrap());
static ZH_DASH:LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[—─]{1,2}").unwrap());

/// Normalizes a sentence for the voice: drops what should not be read and
/// rewrites what a voice tends to read wrong.
pub fn to_tts(raw: &str, lang: Lang) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| match c {
            // Full-width ASCII letters and digits → half-width.
            'Ａ'..='Ｚ' | 'ａ'..='ｚ' | '０'..='９' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            _ => c,
        })
        .collect();
    s = URL.replace_all(&s, " ").into_owned();
    s = NOTE_MARK.replace_all(&s, "").into_owned();
    s = MARKDOWN.replace_all(&s, "").into_owned();
    s = RULE.replace_all(&s, " ").into_owned();
    s = DECOR.replace_all(&s, " ").into_owned();
    s = EMPTY_BRACKETS.replace_all(&s, "").into_owned();

    match lang {
        Lang::Zh | Lang::Ja => {
            // Readings printed after the kanji (口笛(くちぶえ)) would be read twice.
            s = crate::furigana::strip_readings(&s);
            s = RANGE.replace_all(&s, "${1}到${2}").into_owned();
            s = ZH_DASH.replace_all(&s, "，").into_owned();
            s = s.replace('&', "和");
        }
        Lang::En => {
            // Note numbers glued to punctuation: "the mountains.1" / "fled,12".
            s = EN_NOTE_NUM.replace_all(&s, "$1").into_owned();
            s = RANGE.replace_all(&s, "$1 to $2").into_owned();
            for (from, to) in [
                ("e.g.", "for example"),
                ("i.e.", "that is"),
                ("etc.", "et cetera"),
                ("vs.", "versus"),
                (" & ", " and "),
            ] {
                s = s.replace(from, to);
            }
            s = ZH_DASH.replace_all(&s, ", ").into_owned();
        }
    }

    let s = fix_cjk_spaces(&s);
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '，' || c == ',').to_string();
    if s.chars().any(|c| c.is_alphanumeric()) { s } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raws(text: &str) -> Vec<String> {
        split_block(text, Lang::Zh).into_iter().map(|s| s.raw).collect()
    }

    #[test]
    fn splits_chinese_with_quotes() {
        assert_eq!(
            raws("他说：“你好！”她笑了。真的吗？……是的"),
            vec!["他说：“你好！”", "她笑了。", "真的吗？……", "是的"]
        );
    }

    #[test]
    fn splits_english_but_not_abbreviations() {
        assert_eq!(
            raws("Mr. Smith met J. K. Rowling at 3.5 p.m. today. It was fine! \"Really?\" she asked."),
            vec!["Mr. Smith met J. K. Rowling at 3.5 p.m. today.", "It was fine!", "\"Really?\" she asked."]
        );
    }

    #[test]
    fn line_breaks_become_sentence_boundaries() {
        let s = split_block("床前明月光\n疑是地上霜", Lang::Zh);
        assert_eq!(s.len(), 2);
        assert!(s[0].line_end);
        assert!(!s[1].line_end);
    }

    #[test]
    fn removes_spaces_between_cjk() {
        assert_eq!(fix_cjk_spaces("汉字 很好 ， 用 Rust 写"), "汉字很好，用 Rust 写");
    }

    #[test]
    fn detects_language() {
        assert_eq!(detect_lang("我用 JavaScript 写的"), Some(Lang::Zh));
        assert_eq!(detect_lang("The concept of 道 is central."), Some(Lang::En));
        assert_eq!(detect_lang("これは日本語です"), Some(Lang::Ja));
        assert_eq!(detect_lang("1998"), None);
    }

    #[test]
    fn tts_strips_noise() {
        assert_eq!(to_tts("这是一个例子[1]，详见 https://example.com/a?b=1 。", Lang::Zh), "这是一个例子，详见。");
        assert_eq!(to_tts("★★★ 第一章 ★★★", Lang::Zh), "第一章");
        assert_eq!(to_tts("* * *", Lang::Zh), "");
        assert_eq!(to_tts("———", Lang::Zh), "");
        assert_eq!(to_tts("他①说②：**重点**😀", Lang::Zh), "他说：重点");
        assert_eq!(to_tts("１９９８～２００１年", Lang::Zh), "1998到2001年");
        assert_eq!(to_tts("我们——至少是我——不同意", Lang::Zh), "我们，至少是我，不同意");
        assert_eq!(to_tts("口笛(くちぶえ)を吹( ふ )いている（ぼくは）", Lang::Ja), "口笛を吹いている（ぼくは）");
    }

    #[test]
    fn verse_numbers_are_not_read_out() {
        let s = split_block("1:2 And the earth was without form. And darkness was upon the deep.", Lang::En);
        assert_eq!(s[0].raw, "1:2 And the earth was without form.");
        assert_eq!(s[0].tts, "And the earth was without form.");
        assert_eq!(s[1].tts, "And darkness was upon the deep.");
        assert_eq!(split_block("50:10 “Behold,” he said.", Lang::En)[0].tts, "“Behold,” he said.");
        assert_eq!(split_block("1:1 起初，神创造天地。", Lang::Zh)[0].tts, "起初，神创造天地。");
        // A ratio or time with nothing after it is left alone.
        assert_eq!(split_block("3:2", Lang::En)[0].tts, "3:2");
        // Verses run on in one paragraph lose their numbers too.
        let s = split_block("1:14 And God said, Let there be lights: 1:15 And let them be for lights: and it was so.", Lang::En);
        assert_eq!(s[0].tts, "And God said, Let there be lights: And let them be for lights: and it was so.");
        // A paragraph that starts mid-verse.
        let s = split_block("Therefore was the name of it called Galeed; 31:49 And Mizpah.", Lang::En);
        assert_eq!(s[0].tts, "Therefore was the name of it called Galeed; And Mizpah.");
        // Outside a numbered paragraph, a time is read as it is.
        assert_eq!(split_block("We met at 10:30 and talked.", Lang::En)[0].tts, "We met at 10:30 and talked.");
    }

    #[test]
    fn tts_english_rewrites() {
        assert_eq!(to_tts("Fruits, e.g. apples & pears, 1990–1995.", Lang::En), "Fruits, for example apples and pears, 1990 to 1995.");
        assert_eq!(to_tts("He took the mountains.1", Lang::En), "He took the mountains.");
        assert_eq!(to_tts("In 1457 BCE, 3 men.", Lang::En), "In 1457 BCE, 3 men.");
    }

    fn doc(texts: &[(BlockKind, &str)]) -> Document {
        let blocks = texts.iter().map(|(kind, t)| RawBlock { kind: *kind, text: t.to_string() }).collect();
        Document { title: None, language: None, chapters: vec![RawChapter { title: None, level: 0, blocks }] }
    }

    #[test]
    fn joins_lines_of_pdf_conversions() {
        let mut lines = vec![(BlockKind::Heading, "第1章 源源不断的猴子")];
        for _ in 0..30 {
            lines.extend([
                (BlockKind::Para, "我坐在桌上，注意到公文包已经打开，所有的"),
                (BlockKind::Para, "猴子全部跑了出来。我一共有60只猴子。桌面摆不"),
                (BlockKind::Para, "下这些猴子。"),
                (BlockKind::Para, "谁是“你知道的那些人”？他们就是任何可以"),
                (BlockKind::Para, "造就或打断我工作重要领域的人，“门户紧闭策略”"),
                (BlockKind::Para, "只是空中楼阁"),
            ]);
        }
        let chapters = process(&doc(&lines), Lang::Zh);
        let paras: Vec<String> = chapters[0].paras.iter().map(joined).collect();
        assert_eq!(paras[0], "第1章源源不断的猴子");
        assert_eq!(paras[1], "我坐在桌上，注意到公文包已经打开，所有的猴子全部跑了出来。我一共有60只猴子。桌面摆不下这些猴子。");
        assert_eq!(paras[2], "谁是“你知道的那些人”？他们就是任何可以造就或打断我工作重要领域的人，“门户紧闭策略”只是空中楼阁");
        assert_eq!(paras.len(), 1 + 30 * 2);
    }

    #[test]
    fn keeps_normal_paragraphs() {
        let lines: Vec<_> = (0..60).map(|_| (BlockKind::Para, "一个正常的段落，以句号结尾。")).collect();
        assert!(line_width(&doc(&lines)).is_none());
    }

    /// `AURIS_EPUB=path cargo test -p auris-core dump_epub -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn dump_epub() {
        let path = std::env::var("AURIS_EPUB").unwrap();
        let doc = crate::epub::read(path.as_ref()).unwrap();
        println!("hard-wrapped line width: {:?}", line_width(&doc));
        let chapters = process(&doc, Lang::Zh);
        for ch in chapters.iter().take(12) {
            println!("## {} ({} paras)", ch.title, ch.paras.len());
        }
        for p in chapters.iter().flat_map(|c| &c.paras).skip(150).take(12) {
            println!("¶ {}", p.sentences.iter().map(|s| s.raw.as_str()).collect::<Vec<_>>().join(" | "));
        }
    }

    #[test]
    fn long_sentences_are_split() {
        let long = "这是很长的一句话，".repeat(20);
        let s = raws(&long);
        assert!(s.len() > 1);
        assert!(s.iter().all(|x| x.chars().count() <= 180));
    }
}

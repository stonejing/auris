//! Kana readings over the kanji of Japanese sentences, for display as ruby.
//!
//! Readings come from a morphological analyzer with an embedded IPADIC, so they
//! are a dictionary's best guess: right for ordinary prose, sometimes wrong for
//! names and rare words. Readings the book already gives in brackets win.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;

use crate::clean::is_han;

/// Field of an IPADIC token's details that holds its reading, in katakana.
const READING: usize = 7;

static SEGMENTER: LazyLock<Option<Segmenter>> = LazyLock::new(|| match load_dictionary("embedded://ipadic") {
    Ok(dict) => Some(Segmenter::new(Mode::Normal, dict, None).keep_whitespace(true)),
    Err(e) => {
        tracing::warn!("furigana unavailable: {e}");
        None
    }
});

/// A piece of a sentence. The texts of a sentence's parts, hidden ones
/// included, add up to the sentence, so offsets into it still line up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub text: String,
    /// The reading in kana over this text; empty for text shown as is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rt: String,
    /// A reading the book itself gives in brackets after the kanji, as in
    /// 口笛(くちぶえ): not shown, since the kanji before it carries it as `rt`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// Kanji followed by its reading in brackets, the way plain-text editions
/// (Aozora Bunko among them) keep ruby: 口笛(くちぶえ), 吹( ふ ).
static INLINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([\p{Han}々〆ヶ]+)([(（]\s*([\p{Hiragana}\p{Katakana}ー]+)\s*[)）])").unwrap());

/// Splits `text` into parts with a reading over each run of kanji: the
/// book's own where it gives one in brackets, the dictionary's elsewhere.
/// `None` when there is nothing to read, so the caller can show the text plainly.
pub fn annotate(text: &str) -> Option<Vec<Part>> {
    if !text.chars().any(is_han) {
        return None;
    }
    let mut parts = Parts::default();
    let mut at = 0;
    for m in INLINE.captures_iter(text) {
        let (base, bracket) = (m.get(1).unwrap(), m.get(2).unwrap());
        parts.read(&text[at..base.start()]);
        parts.push(base.as_str(), to_hiragana(&m[3]));
        parts.0.push(Part { text: bracket.as_str().to_string(), rt: String::new(), hidden: true });
        at = bracket.end();
    }
    parts.read(&text[at..]);
    parts.0.iter().any(|p| !p.rt.is_empty()).then_some(parts.0)
}

#[derive(Default)]
struct Parts(Vec<Part>);

impl Parts {
    /// Adds a part, running plain text together.
    fn push(&mut self, text: &str, rt: String) {
        if text.is_empty() {
            return;
        }
        match self.0.last_mut() {
            Some(prev) if rt.is_empty() && prev.rt.is_empty() && !prev.hidden => prev.text.push_str(text),
            _ => self.0.push(Part { text: text.to_string(), rt, hidden: false }),
        }
    }

    /// Adds `text` with the dictionary's readings over its kanji.
    fn read(&mut self, text: &str) {
        let tokens = match SEGMENTER.as_ref() {
            Some(segmenter) if text.chars().any(is_han) => segmenter.segment(text.into()).ok(),
            _ => None,
        };
        let Some(mut tokens) = tokens else {
            return self.push(text, String::new());
        };
        let mut at = 0;
        for token in tokens.iter_mut() {
            // Anything the analyzer skipped stays in the text, unread.
            if token.byte_start > at {
                self.push(&text[at..token.byte_start], String::new());
            }
            at = at.max(token.byte_end);
            let surface = token.surface.to_string();
            match token.get_detail(READING).filter(|r| *r != "*").map(to_hiragana) {
                Some(reading) if surface.chars().any(is_han) => {
                    for (base, rt) in align(&surface, &reading) {
                        self.push(&base, rt);
                    }
                }
                _ => self.push(&surface, String::new()),
            }
        }
        self.push(&text[at..], String::new());
    }
}

/// The text without the readings the book gives in brackets: 口笛(くちぶえ) → 口笛.
pub fn strip_readings(text: &str) -> String {
    INLINE.replace_all(text, "$1").into_owned()
}

/// Where the readings the book gives in brackets are, as byte ranges of `text`.
pub fn reading_spans(text: &str) -> Vec<std::ops::Range<usize>> {
    INLINE.captures_iter(text).map(|m| m.get(2).unwrap().range()).collect()
}

/// A word of a Japanese sentence that can be looked up, by its place in the
/// sentence's text in UTF-16 units (what the browser counts in).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Word {
    pub from: usize,
    pub to: usize,
    /// The dictionary form: 吹く for 吹い, 美しい for 美しく.
    pub lemma: String,
}

/// Field of an IPADIC token's details that holds its part of speech.
const POS: usize = 0;
/// Field of an IPADIC token's details that holds its dictionary form.
const BASE: usize = 6;

/// The words of `text` worth looking up: content words, not particles,
/// auxiliaries, symbols or numbers. Readings the book gives in brackets are
/// left out of the analysis (and out of every word), as if they were ruby.
pub fn words(text: &str) -> Vec<Word> {
    let Some(segmenter) = SEGMENTER.as_ref() else { return Vec::new() };
    // The text without bracketed readings, and for each byte of it where that
    // byte sits in `text`.
    let mut plain = String::with_capacity(text.len());
    let mut origin: Vec<usize> = Vec::with_capacity(text.len() + 1);
    let mut at = 0;
    let mut keep = |from: usize, to: usize, plain: &mut String| {
        plain.push_str(&text[from..to]);
        origin.extend(from..to);
    };
    for m in INLINE.captures_iter(text) {
        let bracket = m.get(2).unwrap();
        keep(at, bracket.start(), &mut plain);
        at = bracket.end();
    }
    keep(at, text.len(), &mut plain);
    let Ok(mut tokens) = segmenter.segment(plain.as_str().into()) else { return Vec::new() };
    let utf16 = |byte: usize| text[..byte].encode_utf16().count();
    let mut out = Vec::new();
    for token in tokens.iter_mut() {
        let pos = token.get_detail(POS).unwrap_or("").to_string();
        let sub = token.get_detail(POS + 1).unwrap_or("").to_string();
        let lookable = matches!(pos.as_str(), "名詞" | "動詞" | "形容詞" | "副詞" | "連体詞" | "感動詞" | "接頭詞")
            && !matches!(sub.as_str(), "数" | "非自立" | "代名詞" | "接尾");
        if !lookable || token.surface.trim().is_empty() {
            continue;
        }
        let lemma = match token.get_detail(BASE) {
            Some(base) if base != "*" => base.to_string(),
            _ => token.surface.to_string(),
        };
        // The last byte of the token, mapped back, ends the word, so a reading
        // in brackets after it is left out (one inside it, unshown, stays in).
        let from = origin[token.byte_start];
        let to = text.ceil_char_boundary(origin[token.byte_end - 1] + 1);
        out.push(Word { from: utf16(from), to: utf16(to), lemma });
    }
    out
}

/// Lays a word's reading over its surface, keeping kana the two share at
/// either end (okurigana such as the る in 食べる) out of the ruby.
fn align(surface: &str, reading: &str) -> Vec<(String, String)> {
    let s: Vec<char> = surface.chars().collect();
    let r: Vec<char> = reading.chars().collect();
    let same = |a: char, b: char| to_hiragana_char(a) == b;
    let mut head = 0;
    while head < s.len() && head < r.len() && !is_han(s[head]) && same(s[head], r[head]) {
        head += 1;
    }
    let mut tail = 0;
    while tail < s.len() - head
        && tail < r.len() - head
        && !is_han(s[s.len() - 1 - tail])
        && same(s[s.len() - 1 - tail], r[r.len() - 1 - tail])
    {
        tail += 1;
    }
    let core: String = s[head..s.len() - tail].iter().collect();
    let core_rt: String = r[head..r.len() - tail].iter().collect();
    if core_rt.is_empty() || core == core_rt {
        // The reading does not fit the surface (or adds nothing): show it plain.
        return vec![(surface.to_string(), String::new())];
    }
    let mut out = Vec::new();
    out.push((s[..head].iter().collect(), String::new()));
    out.push((core, core_rt));
    out.push((s[s.len() - tail..].iter().collect(), String::new()));
    out.retain(|(b, _): &(String, String)| !b.is_empty());
    out
}

fn to_hiragana_char(c: char) -> char {
    match c {
        'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        _ => c,
    }
}

fn to_hiragana(s: &str) -> String {
    s.chars().map(to_hiragana_char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ruby(text: &str) -> String {
        annotate(text)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| !p.hidden)
            .map(|p| if p.rt.is_empty() { p.text } else { format!("{}[{}]", p.text, p.rt) })
            .collect()
    }

    #[test]
    fn reads_kanji_and_keeps_okurigana_out() {
        assert_eq!(ruby("今日は寿司を食べる。"), "今日[きょう]は寿司[すし]を食[た]べる。");
        assert_eq!(ruby("美しい花"), "美[うつく]しい花[はな]");
    }

    #[test]
    fn leaves_kana_only_text_alone() {
        assert_eq!(annotate("これはペンです"), None);
    }

    #[test]
    fn parts_rebuild_the_text() {
        let text = "吾輩は猫である。名前はまだ無い。";
        let joined: String = annotate(text).unwrap().into_iter().map(|p| p.text).collect();
        assert_eq!(joined, text);
        let text = "口笛(くちぶえ)を吹( ふ )いている";
        let joined: String = annotate(text).unwrap().into_iter().map(|p| p.text).collect();
        assert_eq!(joined, text);
    }

    #[test]
    fn prefers_the_books_own_readings() {
        assert_eq!(ruby("ケンタウル祭(さい)の夜"), "ケンタウル祭[さい]の夜[よる]");
        assert_eq!(ruby("口笛(くちぶえ)を吹( ふ )いて"), "口笛[くちぶえ]を吹[ふ]いて");
    }

    fn looked_up(text: &str) -> Vec<(String, String)> {
        let units: Vec<u16> = text.encode_utf16().collect();
        words(text).into_iter().map(|w| (String::from_utf16(&units[w.from..w.to]).unwrap(), w.lemma)).collect()
    }

    #[test]
    fn finds_words_and_their_dictionary_forms() {
        let w = looked_up("口笛(くちぶえ)を吹( ふ )いている");
        assert_eq!(w[0], ("口笛".to_string(), "口笛".to_string()));
        assert_eq!(w[1], ("吹( ふ )い".to_string(), "吹く".to_string()));
        assert!(looked_up("美しく咲いた花だ").contains(&("美しく".to_string(), "美しい".to_string())));
        // Particles and auxiliaries are not words to look up.
        assert!(!looked_up("猫がいる").iter().any(|(s, _)| s == "が"));
    }

    #[test]
    fn strips_bracketed_readings() {
        assert_eq!(strip_readings("口笛(くちぶえ)を吹( ふ )いて（ぼくは）"), "口笛を吹いて（ぼくは）");
    }

    #[test]
    fn aligns_readings() {
        assert_eq!(align("食べる", "たべる"), vec![("食".into(), "た".into()), ("べる".into(), String::new())]);
        assert_eq!(align("お茶", "おちゃ"), vec![("お".into(), String::new()), ("茶".into(), "ちゃ".into())]);
        assert_eq!(align("ABC", "えーびーしー"), vec![("ABC".into(), "えーびーしー".into())]);
    }
}

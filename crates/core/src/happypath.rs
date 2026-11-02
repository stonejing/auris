//! Client for Happy Path, the user's spaced-repetition language-learning service.
//!
//! Happy Path is the single source of truth for what the user knows: Auris sends
//! a word and the one sentence it came from, and asks for the status of words
//! in a chapter; it never stores mastery itself. Only the Auris backend talks to
//! it, so the key never reaches a browser.

use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::calibre::BookKey;
use crate::config::MAIN_LIBRARY;

#[derive(Clone, Deserialize)]
pub struct HappyPathConfig {
    /// Base URL including `/api/v1`, e.g. `https://retroword.forgotway.com/api/v1`.
    pub url: String,
    /// `hp_…`, created in Happy Path under 设置 → 连接插件与桌面宠物.
    pub key: String,
}

impl std::fmt::Debug for HappyPathConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HappyPathConfig").field("url", &self.url).finish_non_exhaustive()
    }
}

impl HappyPathConfig {
    pub fn from_env() -> Option<Self> {
        let url = std::env::var("AURIS_HAPPYPATH_URL").ok().filter(|s| !s.is_empty())?;
        let key = std::env::var("AURIS_HAPPYPATH_KEY").ok().filter(|s| !s.is_empty())?;
        Some(Self { url, key })
    }
}

/// Happy Path's limit for one `lexicon/status` call.
pub const STATUS_BATCH: usize = 500;
/// The contract allows at most this much context per word.
pub const CONTEXT_MAX_CHARS: usize = 1000;

/// An error from Happy Path itself, with the HTTP status it answered.
#[derive(Debug)]
pub struct HpError {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for HpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for HpError {}

pub struct HappyPath {
    cfg: HappyPathConfig,
    http: reqwest::Client,
}

impl HappyPath {
    pub fn new(cfg: HappyPathConfig) -> Self {
        Self { cfg, http: reqwest::Client::new() }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.cfg.url.trim_end_matches('/'), path.trim_start_matches('/'))
    }

    /// `GET /health` next to the API root; needs no key.
    pub async fn health(&self) -> Result<()> {
        let root = self.cfg.url.trim_end_matches('/');
        let root = root.strip_suffix("/api/v1").unwrap_or(root);
        let resp = self
            .http
            .get(format!("{root}/health"))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|e| anyhow!("连不上 Happy Path（{}）。检查地址是否正确、网络是否通", short(&e)))?;
        if !resp.status().is_success() {
            bail!("Happy Path 的健康检查返回 HTTP {}", resp.status());
        }
        Ok(())
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let resp = req
            .bearer_auth(&self.cfg.key)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| anyhow!("连不上 Happy Path（{}）", short(&e)))?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        if status.is_success() {
            return Ok(serde_json::from_slice(&bytes).unwrap_or(Value::Null));
        }
        let detail = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str().map(String::from).or_else(|| e.get("message")?.as_str().map(String::from))))
            .unwrap_or_else(|| String::from_utf8_lossy(&bytes).chars().take(200).collect());
        let message = match status.as_u16() {
            401 | 403 => "Happy Path 密钥无效或已被吊销，请在设置里换一把新的".to_string(),
            429 => "Happy Path 请求太频繁（每分钟上限 120 次），稍后再试".to_string(),
            code => format!("Happy Path 返回 HTTP {code}：{detail}"),
        };
        Err(HpError { status: status.as_u16(), message }.into())
    }

    /// `POST /lookup`: the word's meaning and the user's status *before* this
    /// lookup; with `record` it also queues the word for review.
    pub async fn lookup(&self, body: &LookupRequest<'_>) -> Result<Value> {
        let mut payload = body.signal();
        // `kind` belongs to the signals endpoint only.
        if let Some(obj) = payload.as_object_mut() {
            obj.remove("kind");
        }
        payload["record"] = json!(body.record);
        self.send(self.http.post(self.url("lookup")).json(&payload)).await
    }

    /// `POST /lexicon/known`: the user knows (or, with `known: false`, takes back
    /// knowing) this word. Happy Path takes it out of review and stops counting
    /// it as unlearned.
    pub async fn mark_known(&self, body: &LookupRequest<'_>, known: bool) -> Result<Value> {
        let mut payload = body.signal();
        if let Some(obj) = payload.as_object_mut() {
            obj.remove("kind");
            obj.remove("topics");
        }
        payload["known"] = json!(known);
        self.send(self.http.post(self.url("lexicon/known")).json(&payload)).await
    }

    /// `POST /lexicon/status` for up to [`STATUS_BATCH`] distinct terms; records nothing.
    pub async fn lexicon_status(&self, language: &str, terms: &[String]) -> Result<Value> {
        self.send(self.http.post(self.url("lexicon/status")).json(&json!({ "language": language, "terms": terms }))).await
    }

    /// `GET /source/words`: words the user looked up in sources whose ref starts with `prefix`.
    pub async fn source_words(&self, language: &str, prefix: &str) -> Result<Value> {
        let req = self.http.get(self.url("source/words")).query(&[("language", language), ("type", "book"), ("refPrefix", prefix)]);
        self.send(req).await
    }

    /// `POST /signals`: resends up to 50 queued lookups; the whole batch is rejected if one is invalid.
    pub async fn signals(&self, signals: &[Value]) -> Result<Value> {
        self.send(self.http.post(self.url("signals")).json(&json!({ "signals": signals }))).await
    }

    /// `GET /insights`: level and interests.
    pub async fn insights(&self, language: &str) -> Result<Value> {
        self.send(self.http.get(self.url("insights")).query(&[("language", language)])).await
    }
}

pub struct LookupRequest<'a> {
    pub language: &'a str,
    pub term: &'a str,
    pub context: &'a str,
    pub title: &'a str,
    pub reference: &'a str,
    pub topics: &'a [String],
    pub record: bool,
}

impl LookupRequest<'_> {
    /// The lookup as a `signals` entry (`kind: "lookup"`), for queuing and resending.
    pub fn signal(&self) -> Value {
        let context: String = self.context.chars().take(CONTEXT_MAX_CHARS).collect();
        json!({
            "kind": "lookup",
            "language": self.language,
            "term": self.term,
            "context": context,
            "source": { "type": "book", "title": self.title, "ref": self.reference },
            "topics": self.topics,
        })
    }
}

/// Whether a failed call is worth retrying later (network, rate limit, server
/// trouble) rather than a request Happy Path will never accept.
pub fn is_transient(e: &anyhow::Error) -> bool {
    match e.downcast_ref::<HpError>() {
        Some(hp) => hp.status == 429 || hp.status >= 500,
        None => true,
    }
}

/// `calibre:<book>/c<chapter>#s<seq>` — how Happy Path points back at a sentence.
pub fn sentence_ref(book: &BookKey, chapter: i64, seq: i64) -> String {
    format!("{}{seq}", chapter_ref_prefix(book, chapter))
}

/// The prefix matching every sentence of one chapter. The `#` keeps chapter 3
/// from also matching chapters 30–39. Books outside the main library carry it
/// as `calibre:<library>/<book>/…`; the main library keeps the shorter form it
/// had before there were others, so words looked up back then still match.
pub fn chapter_ref_prefix(book: &BookKey, chapter: i64) -> String {
    if book.lib == MAIN_LIBRARY {
        format!("calibre:{}/c{chapter}#s", book.id)
    } else {
        format!("calibre:{}/{}/c{chapter}#s", book.lib, book.id)
    }
}

/// reqwest errors embed the full URL; keep the message short and readable.
fn short(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "超时".into()
    } else if e.is_connect() {
        "无法建立连接".into()
    } else {
        "请求失败".into()
    }
}

/// Very common English words that are not worth asking about or marking.
const STOPWORDS: &str = "a about above after again against all am an and any are as at be because been before being below \
between both but by can could did do does doing down during each few for from further had has have having he her here \
hers herself him himself his how i if in into is it its itself just me more most my myself no nor not now of off on once \
only or other our ours ourselves out over own same she should so some such than that the their theirs them themselves \
then there these they this those through to too under until up very was we were what when where which while who whom \
why will with would you your yours yourself yourselves also one two three first said like time year years people way \
day man men new old get got go went make made know see say take come could us may much many even back well upon";

/// Distinct lowercase English words worth checking, in first-seen order.
pub fn english_terms<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let stop: std::collections::HashSet<&str> = STOPWORDS.split_whitespace().collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for text in texts {
        for word in text.split(|c: char| !(c.is_ascii_alphabetic() || c == '\'' || c == '’' || c == '-')) {
            let w = word.trim_matches(|c: char| !c.is_ascii_alphabetic()).replace('’', "'");
            // Possessives and contractions: "Thutmose's" → "thutmose".
            let w = w.split('\'').next().unwrap_or("").to_lowercase();
            if w.len() < 3 || stop.contains(w.as_str()) || w.chars().all(|c| c == '-') {
                continue;
            }
            if seen.insert(w.clone()) {
                out.push(w);
            }
        }
    }
    out
}

/// Guesses at the dictionary form of an inflected English word: "cities" →
/// "city", "marched" → "march", "running" → "run", "larger" → "large", and of
/// regular -ly adverbs: "quickly" → "quick", "gently" → "gentle". Happy Path
/// judges words as written and rates "cities" as harder than "city", so the
/// guesses are asked about too; ones that are not words come back unlisted and
/// are ignored. Other derivations ("happiness") are left to Happy Path.
pub fn base_forms(word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(base) = IRREGULAR.split_whitespace().find_map(|pair| {
        let (forms, base) = pair.split_once('=')?;
        forms.split(',').any(|f| f == word).then_some(base)
    }) {
        out.push(base.to_string());
    }
    let mut push = |stem: &str, tail: &str| {
        // Short stems make real but unrelated words ("thing" → "th" + "e").
        if stem.len() >= 3 {
            let w = format!("{stem}{tail}");
            if w != word && !out.contains(&w) {
                out.push(w);
            }
        }
    };
    let undouble = |stem: &str| -> Option<String> {
        let b = stem.as_bytes();
        let n = b.len();
        (n >= 4 && b[n - 1] == b[n - 2] && !b"aeiouls".contains(&b[n - 1])).then(|| stem[..n - 1].to_string())
    };
    if let Some(stem) = word.strip_suffix("ies") {
        push(stem, "y");
    } else if let Some(stem) = word.strip_suffix("es") {
        push(stem, "");
        push(stem, "e");
    } else if let Some(stem) = word.strip_suffix('s').filter(|s| !s.ends_with('s') && !s.ends_with('u') && !s.ends_with('i')) {
        push(stem, "");
    }
    if let Some(stem) = word.strip_suffix("ied") {
        push(stem, "y");
    } else if let Some(stem) = word.strip_suffix("ed") {
        push(stem, "");
        push(stem, "e");
        if let Some(u) = undouble(stem) {
            push(&u, "");
        }
    }
    if let Some(stem) = word.strip_suffix("ing") {
        push(stem, "");
        push(stem, "e");
        if let Some(u) = undouble(stem) {
            push(&u, "");
        }
    }
    // Comparatives: "larger", "easier", "biggest".
    if let Some(stem) = word.strip_suffix("ier").or_else(|| word.strip_suffix("iest")) {
        push(stem, "y");
    } else if let Some(stem) = word.strip_suffix("est") {
        push(stem, "");
        push(stem, "e");
        if let Some(u) = undouble(stem) {
            push(&u, "");
        }
    } else if let Some(stem) = word.strip_suffix("er") {
        push(stem, "");
        push(stem, "e");
    }
    // Adverbs: "quickly", "happily", "basically", "gently".
    if let Some(stem) = word.strip_suffix("ily") {
        push(stem, "y");
    } else if let Some(stem) = word.strip_suffix("ally") {
        push(stem, "");
        push(stem, "al");
    } else if let Some(stem) = word.strip_suffix("ly") {
        push(stem, "");
        push(stem, "le");
    }
    out
}

/// Past forms of common irregular verbs, `forms=base`. Happy Path reads "saw"
/// as the tool and "left" as the direction, so the verb is asked about too.
const IRREGULAR: &str = "was,were,been=be had=have did,done=do went,gone=go saw,seen=see took,taken=take made=make came=come knew,known=know thought=think told=tell found=find gave,given=give left=leave felt=feel brought=bring began,begun=begin kept=keep held=hold stood=stand heard=hear led=lead ran=run wrote,written=write spoke,spoken=speak broke,broken=break chose,chosen=choose fell,fallen=fall fought=fight drove,driven=drive rose,risen=rise built=build sent=send spent=spend lost=lose met=meet paid=pay sold=sell taught=teach caught=catch won=win understood=understand became=become forgot,forgotten=forget hid,hidden=hide laid=lay struck=strike threw,thrown=throw wore,worn=wear fled=flee fed=feed grew,grown=grow hung=hang meant=mean rode,ridden=ride sang,sung=sing sat=sit slept=sleep sought=seek stole,stolen=steal swam,swum=swim tore,torn=tear woke,woken=wake ate,eaten=eat drew,drawn=draw flew,flown=fly showed,shown=show bought=buy dealt=deal dug=dig lent=lend shook,shaken=shake shone=shine stuck=stick swept=sweep swung=swing wept=weep bent=bend bit,bitten=bite blew,blown=blow froze,frozen=freeze forbade,forbidden=forbid forgave,forgiven=forgive overcame=overcome withdrew,withdrawn=withdraw";

/// What Happy Path said about one form of a word.
#[derive(Debug, Clone, Copy)]
pub struct FormStatus<'a> {
    pub status: &'a str,
    /// Happy Path's guess, from the user's level, that they know an unseen or new word.
    pub likely_known: bool,
}

/// How to mark a word in the text, given what Happy Path says about it and its
/// base forms; `None` leaves it unmarked. Something being learned is always
/// shown; a word known, or likely known at the user's level, in any form is
/// not, even if it sits in the review queue.
pub fn mark_for(forms: &[FormStatus]) -> Option<&'static str> {
    let listed: Vec<&FormStatus> = forms.iter().filter(|f| f.status != "unlisted").collect();
    if listed.iter().any(|f| f.status == "learning") {
        return Some("learning");
    }
    if listed.iter().any(|f| f.status == "known" || f.likely_known) {
        return None;
    }
    if listed.iter().any(|f| f.status == "new") {
        return Some("new");
    }
    listed.iter().any(|f| f.status == "unseen").then_some("unseen")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs() {
        let main = BookKey::new("main", 2841);
        let other = BookKey::new("en", 2841);
        assert_eq!(sentence_ref(&main, 3, 63), "calibre:2841/c3#s63");
        assert_eq!(sentence_ref(&other, 3, 63), "calibre:en/2841/c3#s63");
        assert!(!sentence_ref(&main, 30, 1).starts_with(&chapter_ref_prefix(&main, 3)));
        assert!(sentence_ref(&main, 3, 1).starts_with(&chapter_ref_prefix(&main, 3)));
        assert!(!sentence_ref(&other, 3, 1).starts_with(&chapter_ref_prefix(&main, 3)));
    }

    #[test]
    fn base_forms_of_inflections() {
        assert_eq!(base_forms("cities"), ["city"]);
        assert!(base_forms("horses").contains(&"horse".to_string()));
        assert!(base_forms("marches").contains(&"march".to_string()));
        assert_eq!(base_forms("groups"), ["group"]);
        assert!(base_forms("marched").contains(&"march".to_string()));
        assert!(base_forms("moved").contains(&"move".to_string()));
        assert!(base_forms("stopped").contains(&"stop".to_string()));
        assert!(base_forms("running").contains(&"run".to_string()));
        assert!(base_forms("making").contains(&"make".to_string()));
        assert_eq!(base_forms("carried"), ["carry"]);
        assert_eq!(base_forms("saw"), ["see"]);
        assert!(base_forms("larger").contains(&"large".to_string()));
        assert!(base_forms("easier").contains(&"easy".to_string()));
        assert!(base_forms("biggest").contains(&"big".to_string()));
        assert!(base_forms("quickly").contains(&"quick".to_string()));
        assert_eq!(base_forms("happily"), ["happy"]);
        assert!(base_forms("basically").contains(&"basic".to_string()));
        assert!(base_forms("gently").contains(&"gentle".to_string()));
        assert_eq!(base_forms("written"), ["write"]);
        // Not inflections, or stems too short to trust.
        assert!(base_forms("pass").is_empty());
        assert!(base_forms("thing").is_empty());
        assert!(base_forms("bus").is_empty());
        assert!(!base_forms("falling").contains(&"fal".to_string()));
    }

    #[test]
    fn marks_respect_what_the_user_knows() {
        let f = |status, likely_known| FormStatus { status, likely_known };
        // In the review queue, but basic at the user's level.
        assert_eq!(mark_for(&[f("new", true)]), None);
        assert_eq!(mark_for(&[f("new", false)]), Some("new"));
        // "cities" judged hard, "city" known.
        assert_eq!(mark_for(&[f("unseen", false), f("unseen", true)]), None);
        assert_eq!(mark_for(&[f("unseen", false), f("known", false)]), None);
        // Being learned wins, in any form.
        assert_eq!(mark_for(&[f("unseen", false), f("learning", true)]), Some("learning"));
        assert_eq!(mark_for(&[f("unseen", false), f("unlisted", false)]), Some("unseen"));
        assert_eq!(mark_for(&[f("unlisted", false)]), None);
    }

    #[test]
    fn english_terms_skip_common_words_and_dedupe() {
        let terms = english_terms(["The treacherous pass was Thutmose's choice.", "A treacherous, well-known route."]);
        assert_eq!(terms, vec!["treacherous", "pass", "thutmose", "choice", "well-known", "route"]);
    }
}

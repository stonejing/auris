//! In-context translation and word explanations via Gemini or any OpenAI-compatible Chat API.

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::clean::Lang;

#[derive(Clone, Deserialize)]
pub struct GeminiConfig {
    pub key: String,
    #[serde(default = "default_model")]
    pub model: String,
}

fn default_model() -> String {
    "gemini-3.1-flash-lite".into()
}

// Keep the key out of logs and error messages.
impl std::fmt::Debug for GeminiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiConfig").field("model", &self.model).finish_non_exhaustive()
    }
}

impl GeminiConfig {
    pub fn from_env() -> Option<Self> {
        let key = std::env::var("AURIS_GEMINI_KEY").ok().filter(|s| !s.is_empty())?;
        let model = std::env::var("AURIS_GEMINI_MODEL").ok().filter(|s| !s.is_empty()).unwrap_or_else(default_model);
        Some(Self { key, model })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Word {
    pub term: String,
    /// IPA for English, kana for Japanese, pinyin for Chinese.
    #[serde(default)]
    pub reading: String,
    pub meaning: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Translation {
    pub translation: String,
    /// Meaning in context, idioms, grammar — in the reader's language.
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub words: Vec<Word>,
}

/// Chinese text is explained in English (for practice); everything else in Chinese.
pub fn target_for(source: Lang) -> Lang {
    if source == Lang::Zh { Lang::En } else { Lang::Zh }
}

fn lang_name(l: Lang) -> &'static str {
    match l {
        Lang::Zh => "Simplified Chinese",
        Lang::En => "English",
        Lang::Ja => "Japanese",
    }
}

pub fn cache_key(model: &str, text: &str, context: &str, target: Lang) -> String {
    let digest = Sha256::digest(format!("{model}|{}|{text}|{context}", target.code()));
    hex::encode(&digest[..16])
}

#[derive(Clone, Deserialize)]
pub struct OpenAiTranslateConfig {
    /// Base URL, e.g. `https://api.openai.com/v1`, `https://api.deepseek.com/v1`, `http://127.0.0.1:11434/v1`.
    pub url: String,
    #[serde(default)]
    pub key: String,
    #[serde(default = "default_openai_model")]
    pub model: String,
}

fn default_openai_model() -> String {
    "gpt-4o-mini".into()
}

impl std::fmt::Debug for OpenAiTranslateConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiTranslateConfig").field("url", &self.url).field("model", &self.model).finish_non_exhaustive()
    }
}

impl OpenAiTranslateConfig {
    pub fn from_env() -> Option<Self> {
        let url = std::env::var("AURIS_LLM_URL").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())?;
        let key = std::env::var("AURIS_LLM_KEY").unwrap_or_default().trim().to_string();
        let model = std::env::var("AURIS_LLM_MODEL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(default_openai_model);
        Some(Self { url, key, model })
    }

    pub fn chat_url(&self) -> String {
        let base = self.url.trim().trim_end_matches('/');
        if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        }
    }
}

pub enum Translator {
    Gemini(Gemini),
    OpenAi(OpenAiTranslator),
}

impl Translator {
    pub fn model(&self) -> &str {
        match self {
            Self::Gemini(g) => g.model(),
            Self::OpenAi(o) => o.model(),
        }
    }

    pub async fn translate(&self, text: &str, context: &str, source: Lang, target: Lang) -> Result<Translation> {
        match self {
            Self::Gemini(g) => g.translate(text, context, source, target).await,
            Self::OpenAi(o) => o.translate(text, context, source, target).await,
        }
    }
}

pub struct OpenAiTranslator {
    cfg: OpenAiTranslateConfig,
    http: reqwest::Client,
}

impl OpenAiTranslator {
    pub fn new(cfg: OpenAiTranslateConfig) -> Self {
        Self { cfg, http: reqwest::Client::new() }
    }

    pub fn model(&self) -> &str {
        &self.cfg.model
    }

    pub async fn translate(&self, text: &str, context: &str, source: Lang, target: Lang) -> Result<Translation> {
        let single_term = text.split_whitespace().count() <= 3 && text.chars().count() <= 24;
        let task = if single_term {
            "The TEXT is a word or short phrase. Give its meaning *as used in the CONTEXT* as `translation`. \
             Put exactly one entry in `words` for it: its dictionary form, reading, part of speech and meaning. \
             Use `notes` for usage, collocations or nuance worth knowing (one or two sentences)."
        } else {
            "Translate the TEXT faithfully and naturally as `translation`. \
             In `words`, list up to 5 words or idioms from the TEXT that a learner would most likely look up, \
             each with reading and meaning in context. Use `notes` only for grammar or cultural points that \
             are genuinely useful; otherwise leave it empty."
        };
        let prompt = format!(
            "You help a language learner inside a reading app. Return ONLY a JSON object with keys \
             `translation` (string), `notes` (string), and `words` (array of {{term, reading, meaning}}).\n\
             Source language: {}. Write `translation`, `meaning` and `notes` in {}.\n\
             Readings: IPA for English, kana for Japanese, pinyin for Chinese.\n{task}\n\n\
             CONTEXT (the surrounding passage, for disambiguation only):\n{context}\n\nTEXT:\n{text}",
            lang_name(source),
            lang_name(target),
        );
        let body = serde_json::json!({
            "model": self.cfg.model,
            "temperature": 0.2,
            "response_format": { "type": "json_object" },
            "messages": [
                { "role": "system", "content": "You are a concise dictionary and translator that replies strictly with valid JSON." },
                { "role": "user", "content": prompt }
            ]
        });
        let mut req = self.http.post(self.cfg.chat_url()).json(&body);
        if !self.cfg.key.trim().is_empty() {
            req = req.bearer_auth(self.cfg.key.trim());
        }
        let resp = req.send().await.context("OpenAI-compatible LLM request")?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        if !status.is_success() {
            let msg = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(String::from))
                .unwrap_or_else(|| String::from_utf8_lossy(&bytes).chars().take(300).collect());
            bail!("LLM HTTP {status}: {msg}");
        }
        let json: serde_json::Value = serde_json::from_slice(&bytes)?;
        let raw = json["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow!("LLM returned no message content"))?;
        let cleaned = raw.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
        serde_json::from_str(cleaned).with_context(|| format!("LLM returned malformed JSON: {raw}"))
    }
}

pub struct Gemini {
    cfg: GeminiConfig,
    http: reqwest::Client,
}

impl Gemini {
    pub fn new(cfg: GeminiConfig) -> Self {
        Self { cfg, http: reqwest::Client::new() }
    }

    pub fn model(&self) -> &str {
        &self.cfg.model
    }

    pub async fn translate(&self, text: &str, context: &str, source: Lang, target: Lang) -> Result<Translation> {
        let single_term = text.split_whitespace().count() <= 3 && text.chars().count() <= 24;
        let task = if single_term {
            "The TEXT is a word or short phrase. Give its meaning *as used in the CONTEXT* as `translation`. \
             Put exactly one entry in `words` for it: its dictionary form, reading, part of speech and meaning. \
             Use `notes` for usage, collocations or nuance worth knowing (one or two sentences)."
        } else {
            "Translate the TEXT faithfully and naturally as `translation`. \
             In `words`, list up to 5 words or idioms from the TEXT that a learner would most likely look up, \
             each with reading and meaning in context. Use `notes` only for grammar or cultural points that \
             are genuinely useful; otherwise leave it empty."
        };
        let prompt = format!(
            "You help a native Chinese speaker who is learning English and Japanese, inside a reading app.\n\
             Source language: {}. Write `translation`, `meaning` and `notes` in {}.\n\
             Readings: IPA for English, kana for Japanese, pinyin for Chinese.\n{task}\n\n\
             CONTEXT (the surrounding passage, for disambiguation only):\n{context}\n\nTEXT:\n{text}",
            lang_name(source),
            lang_name(target),
        );
        let body = serde_json::json!({
            "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
            "generationConfig": {
                "temperature": 0.2,
                "responseMimeType": "application/json",
                "responseSchema": {
                    "type": "OBJECT",
                    "properties": {
                        "translation": { "type": "STRING" },
                        "notes": { "type": "STRING" },
                        "words": {
                            "type": "ARRAY",
                            "items": {
                                "type": "OBJECT",
                                "properties": {
                                    "term": { "type": "STRING" },
                                    "reading": { "type": "STRING" },
                                    "meaning": { "type": "STRING" }
                                },
                                "required": ["term", "meaning"]
                            }
                        }
                    },
                    "required": ["translation"]
                }
            }
        });
        let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent", self.cfg.model);
        let resp = self
            .http
            .post(url)
            .header("x-goog-api-key", &self.cfg.key)
            .header("Content-Type", "application/json")
            .body(serde_json::to_vec(&body)?)
            .send()
            .await
            .context("Gemini request")?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        if !status.is_success() {
            let msg = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(String::from))
                .unwrap_or_else(|| String::from_utf8_lossy(&bytes).chars().take(300).collect());
            bail!("Gemini HTTP {status}: {msg}");
        }
        let json: serde_json::Value = serde_json::from_slice(&bytes)?;
        let out = json["candidates"][0]["content"]["parts"]
            .as_array()
            .map(|parts| parts.iter().filter_map(|p| p["text"].as_str()).collect::<String>())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                let reason = json["candidates"][0]["finishReason"].as_str().unwrap_or("no candidates");
                anyhow!("Gemini returned no text ({reason})")
            })?;
        serde_json::from_str(out.trim()).with_context(|| format!("Gemini returned malformed JSON: {out}"))
    }
}

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::happypath::HappyPathConfig;
use crate::translate::{GeminiConfig, OpenAiTranslateConfig};
use crate::tts::{LarkConfig, OpenAiTtsConfig};

#[derive(Debug, Clone)]
pub struct Config {
    /// Calibre libraries, in the order the user added them.
    pub libraries: Vec<LibraryConfig>,
    /// Auris's own database: `%APPDATA%\auris`.
    pub data_dir: PathBuf,
    /// Audio: `%LOCALAPPDATA%\auris`.
    pub cache_dir: PathBuf,
    pub bind: IpAddr,
    pub port: u16,
    pub gemini: Option<GeminiConfig>,
    /// OpenAI-compatible Chat API for in-context translation (OpenAI, DeepSeek, Ollama, etc.).
    pub openai_translate: Option<OpenAiTranslateConfig>,
    /// Preferred translation provider: `"gemini"` or `"openai"`.
    pub translate_provider: Option<String>,
    /// Lark, the local speech service that speaks every voice.
    pub lark: LarkConfig,
    /// OpenAI-compatible TTS API (OpenAI, SiliconFlow, Kokoro-FastAPI, Fish Audio, etc.).
    pub openai_tts: Option<OpenAiTtsConfig>,
    /// Happy Path, where looked-up words go for review.
    pub happypath: Option<HappyPathConfig>,
    /// Zotero's data directory (holding `zotero.sqlite`), where papers come from.
    pub zotero: Option<PathBuf>,
    /// The folder in the Obsidian vault that paper notes are written to.
    pub obsidian: Option<PathBuf>,
    /// Auris Cloud, which this device syncs with.
    pub cloud: Option<CloudConfig>,
}

/// Where Auris Cloud is and this device's token for it (from logging in in settings).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct CloudConfig {
    pub url: String,
    pub token: String,
    /// The account this device is logged in as.
    #[serde(default)]
    pub user: String,
}

impl std::fmt::Debug for CloudConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudConfig").field("url", &self.url).finish_non_exhaustive()
    }
}

/// The id of the library from before Auris knew more than one; data saved
/// back then belongs to it.
pub const MAIN_LIBRARY: &str = "main";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryConfig {
    /// Stable and URL-safe (`[a-z0-9-]`); progress and notes are keyed by it.
    pub id: String,
    pub name: String,
    /// The folder holding `metadata.db`.
    pub path: PathBuf,
}

impl LibraryConfig {
    pub fn main(path: PathBuf) -> Self {
        Self { id: MAIN_LIBRARY.into(), name: folder_name(&path), path }
    }
}

/// A library's default display name: its folder's name.
pub fn folder_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Calibre 书库".into())
}

/// An id for a new library, from its name, that none of `taken` has.
pub fn new_library_id(name: &str, taken: &[LibraryConfig]) -> String {
    let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let mut base = slug.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    base.truncate(24);
    let base = match base.trim_matches('-') {
        "" => "lib".to_string(),
        b => b.to_string(),
    };
    let free = |id: &str| !taken.iter().any(|l| l.id == id);
    if free(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}-{n}")).find(|id| free(id)).unwrap()
}

/// `%APPDATA%\auris\config.json`. Secrets live here, never in the repository.
#[derive(Debug, Default, Deserialize)]
struct FileConfig {
    #[serde(default)]
    libraries: Vec<LibraryConfig>,
    /// The single library of older versions; read, never written.
    library: Option<PathBuf>,
    gemini: Option<GeminiConfig>,
    openai_translate: Option<OpenAiTranslateConfig>,
    translate_provider: Option<String>,
    #[serde(default, alias = "cosyvoice")]
    lark: LarkConfig,
    openai_tts: Option<OpenAiTtsConfig>,
    bind: Option<IpAddr>,
    port: Option<u16>,
    happypath: Option<HappyPathConfig>,
    zotero: Option<PathBuf>,
    obsidian: Option<PathBuf>,
    cloud: Option<CloudConfig>,
}

impl FileConfig {
    fn load(dir: &Path) -> Result<Self> {
        let json = read_file(dir)?;
        serde_json::from_value(serde_json::Value::Object(json))
            .with_context(|| format!("parse {}", config_path(dir).display()))
    }

    /// The libraries as saved. A legacy single `library`, or none at all (the
    /// one Calibre itself uses), becomes the main library.
    fn libraries(&self) -> Vec<LibraryConfig> {
        if !self.libraries.is_empty() {
            return self.libraries.clone();
        }
        self.library.clone().or_else(calibre_library).map(LibraryConfig::main).into_iter().collect()
    }
}

/// The libraries `config.json` names, without environment overrides; what the
/// settings page edits and writes back.
pub fn saved_libraries(data_dir: &Path) -> Result<Vec<LibraryConfig>> {
    Ok(FileConfig::load(data_dir)?.libraries())
}

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("config.json")
}

/// The raw contents of `config.json` (empty if there is none).
pub fn read_file(data_dir: &Path) -> Result<serde_json::Map<String, serde_json::Value>> {
    let path = config_path(data_dir);
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

/// Replaces `config.json` atomically. Keys the caller did not touch are kept as they were.
pub fn write_file(data_dir: &Path, json: &serde_json::Map<String, serde_json::Value>) -> Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let path = config_path(data_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(json)?)?;
    std::fs::rename(&tmp, &path).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

pub const DEFAULT_PORT: u16 = 7341;

impl Config {
    /// Reads `config.json`, then applies environment overrides: `AURIS_LIBRARY`
    /// (replaces the libraries with that one),
    /// `AURIS_BIND`, `AURIS_PORT`,
    /// `AURIS_GEMINI_KEY` + `AURIS_GEMINI_MODEL`, `AURIS_LARK_URL`,
    /// `AURIS_HAPPYPATH_URL` + `AURIS_HAPPYPATH_KEY`. `AURIS_DATA_DIR` and
    /// `AURIS_CACHE_DIR` move Auris's own folders, e.g. to try it on a copy.
    pub fn from_env() -> Result<Self> {
        let data_dir = match std::env::var_os("AURIS_DATA_DIR") {
            Some(d) => PathBuf::from(d),
            None => dirs::config_dir().context("no %APPDATA%")?.join("auris"),
        };
        let cache_dir = match std::env::var_os("AURIS_CACHE_DIR") {
            Some(d) => PathBuf::from(d),
            None => dirs::cache_dir().context("no %LOCALAPPDATA%")?.join("auris"),
        };
        let file = FileConfig::load(&data_dir)?;
        let libraries = match std::env::var_os("AURIS_LIBRARY") {
            Some(p) => vec![LibraryConfig::main(PathBuf::from(p))],
            None => file.libraries(),
        };
        let bind = std::env::var("AURIS_BIND")
            .ok()
            .and_then(|s| s.parse().ok())
            .or(file.bind)
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let port = std::env::var("AURIS_PORT").ok().and_then(|s| s.parse().ok()).or(file.port).unwrap_or(DEFAULT_PORT);
        let gemini = GeminiConfig::from_env().or(file.gemini);
        let openai_translate = OpenAiTranslateConfig::from_env().or(file.openai_translate);
        let translate_provider = file.translate_provider.filter(|s| s == "gemini" || s == "openai");
        let mut lark = file.lark;
        if let Ok(url) = std::env::var("AURIS_LARK_URL") {
            lark.url = url;
        }
        let openai_tts = OpenAiTtsConfig::from_env().or(file.openai_tts).filter(|c| !c.url.trim().is_empty());
        let happypath = HappyPathConfig::from_env().or(file.happypath);
        let zotero = file.zotero.or_else(crate::zotero::default_dir);
        let obsidian = file.obsidian.filter(|p| !p.as_os_str().is_empty());
        let cloud = file.cloud.filter(|c| !c.url.is_empty() && !c.token.is_empty());
        Ok(Self {
            libraries,
            data_dir,
            cache_dir,
            bind,
            port,
            gemini,
            openai_translate,
            translate_provider,
            lark,
            openai_tts,
            happypath,
            zotero,
            obsidian,
            cloud,
        })
    }
}

/// The library Calibre itself last used (`%APPDATA%\calibre\global.py.json`).
fn calibre_library() -> Option<PathBuf> {
    let p = dirs::config_dir()?.join("calibre").join("global.py.json");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    json.get("library_path")?.as_str().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_ids() {
        let lib = |id: &str| LibraryConfig { id: id.into(), name: String::new(), path: PathBuf::new() };
        assert_eq!(new_library_id("English Books", &[]), "english-books");
        assert_eq!(new_library_id("英文书库", &[]), "lib");
        assert_eq!(new_library_id("英文书库", &[lib("lib")]), "lib-2");
        assert_eq!(new_library_id("Main", &[lib("main")]), "main-2");
    }
}

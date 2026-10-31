use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::translate::GeminiConfig;
use crate::tts::{AzureConfig, CosyConfig};

#[derive(Debug, Clone)]
pub struct Config {
    /// Calibre library folder (the one holding `metadata.db`).
    pub library: PathBuf,
    /// Auris's own database: `%APPDATA%\auris`.
    pub data_dir: PathBuf,
    /// Audio and converted books: `%LOCALAPPDATA%\auris`.
    pub cache_dir: PathBuf,
    /// Folder holding `ebook-convert`, for MOBI/AZW3 books without an EPUB.
    pub calibre_dir: Option<PathBuf>,
    pub bind: IpAddr,
    pub port: u16,
    pub azure: Option<AzureConfig>,
    pub gemini: Option<GeminiConfig>,
    /// The local CosyVoice service that narrates books in the background.
    pub cosyvoice: CosyConfig,
}

/// `%APPDATA%\auris\config.json`. Secrets live here, never in the repository.
#[derive(Debug, Default, Deserialize)]
struct FileConfig {
    library: Option<PathBuf>,
    calibre_dir: Option<PathBuf>,
    azure: Option<AzureConfig>,
    gemini: Option<GeminiConfig>,
    #[serde(default)]
    cosyvoice: CosyConfig,
    bind: Option<IpAddr>,
    port: Option<u16>,
}

impl FileConfig {
    fn load(dir: &Path) -> Result<Self> {
        let json = read_file(dir)?;
        serde_json::from_value(serde_json::Value::Object(json))
            .with_context(|| format!("parse {}", config_path(dir).display()))
    }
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
    /// Reads `config.json`, then applies environment overrides: `AURIS_LIBRARY`,
    /// `AURIS_CALIBRE_DIR`, `AURIS_BIND`, `AURIS_PORT`, `AURIS_AZURE_KEY` +
    /// `AURIS_AZURE_REGION`, `AURIS_GEMINI_KEY` + `AURIS_GEMINI_MODEL`, `AURIS_COSYVOICE_URL`.
    pub fn from_env() -> Result<Self> {
        let data_dir = dirs::config_dir().context("no %APPDATA%")?.join("auris");
        let cache_dir = dirs::cache_dir().context("no %LOCALAPPDATA%")?.join("auris");
        let file = FileConfig::load(&data_dir)?;
        let library = match std::env::var_os("AURIS_LIBRARY").map(PathBuf::from).or(file.library) {
            Some(p) => p,
            None => calibre_library().context("set AURIS_LIBRARY to your Calibre library folder")?,
        };
        let calibre_dir =
            std::env::var_os("AURIS_CALIBRE_DIR").map(PathBuf::from).or(file.calibre_dir).or_else(find_calibre);
        let bind = std::env::var("AURIS_BIND")
            .ok()
            .and_then(|s| s.parse().ok())
            .or(file.bind)
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let port = std::env::var("AURIS_PORT").ok().and_then(|s| s.parse().ok()).or(file.port).unwrap_or(DEFAULT_PORT);
        let azure = AzureConfig::from_env().or(file.azure);
        let gemini = GeminiConfig::from_env().or(file.gemini);
        let mut cosyvoice = file.cosyvoice;
        if let Ok(url) = std::env::var("AURIS_COSYVOICE_URL") {
            cosyvoice.url = url;
        }
        Ok(Self { library, data_dir, cache_dir, calibre_dir, bind, port, azure, gemini, cosyvoice })
    }
}

/// The library Calibre itself last used (`%APPDATA%\calibre\global.py.json`).
fn calibre_library() -> Option<PathBuf> {
    let p = dirs::config_dir()?.join("calibre").join("global.py.json");
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    json.get("library_path")?.as_str().map(PathBuf::from)
}

fn find_calibre() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ebook-convert.exe" } else { "ebook-convert" };
    let mut candidates: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    candidates.extend(
        [r"C:\Program Files\Calibre2", r"C:\Program Files (x86)\Calibre2", r"D:\Programs\Calibre2"].map(PathBuf::from),
    );
    candidates.into_iter().find(|d| d.join(exe).is_file())
}

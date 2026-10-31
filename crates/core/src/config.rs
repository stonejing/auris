use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::tts::AzureConfig;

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
}

pub const DEFAULT_PORT: u16 = 7341;

impl Config {
    /// Environment overrides: `AURIS_LIBRARY`, `AURIS_CALIBRE_DIR`, `AURIS_BIND`,
    /// `AURIS_PORT`, `AURIS_AZURE_KEY` + `AURIS_AZURE_REGION`.
    pub fn from_env() -> Result<Self> {
        let library = match std::env::var_os("AURIS_LIBRARY") {
            Some(p) => PathBuf::from(p),
            None => calibre_library().context("set AURIS_LIBRARY to your Calibre library folder")?,
        };
        let data_dir = dirs::config_dir().context("no %APPDATA%")?.join("auris");
        let cache_dir = dirs::cache_dir().context("no %LOCALAPPDATA%")?.join("auris");
        let calibre_dir = std::env::var_os("AURIS_CALIBRE_DIR").map(PathBuf::from).or_else(find_calibre);
        let bind = std::env::var("AURIS_BIND").ok().and_then(|s| s.parse().ok()).unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let port = std::env::var("AURIS_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(DEFAULT_PORT);
        Ok(Self { library, data_dir, cache_dir, calibre_dir, bind, port, azure: AzureConfig::from_env() })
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

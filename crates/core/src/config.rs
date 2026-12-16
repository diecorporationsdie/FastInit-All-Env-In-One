use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_profile")]
    pub default_profile: String,
    #[serde(default)]
    pub onboarding_done: bool,
    #[serde(default)]
    pub cache: CacheConfig,
    #[serde(default)]
    pub ui: UiConfig,
}

fn default_profile() -> String {
    "default".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheConfig {
    #[serde(default = "default_cache_root")]
    pub root: String,
    #[serde(default = "default_max_size")]
    pub max_size_gb: u64,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            root: default_cache_root(),
            max_size_gb: default_max_size(),
        }
    }
}

fn default_cache_root() -> String {
    "~/.fastinit/blobs".to_string()
}

fn default_max_size() -> u64 {
    20
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_true")]
    pub animations: bool,
    #[serde(default)]
    pub sound: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            animations: true,
            sound: false,
        }
    }
}

fn default_theme() -> String {
    "cyberpunk".to_string()
}

fn default_true() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            default_profile: "default".to_string(),
            onboarding_done: false,
            cache: CacheConfig::default(),
            ui: UiConfig::default(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = paths::config_path()?;
        if !path.exists() {
            let cfg = Self::default();
            cfg.save()?;
            return Ok(cfg);
        }
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("Чтение {}", path.display()))?;
        let cfg: Self = toml::from_str(&content)
            .with_context(|| format!("Парсинг {}", path.display()))?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        let path = paths::config_path()?;
        let content = toml::to_string_pretty(self)?;
        paths::write_atomic(&path, &content)?;
        Ok(())
    }

    /// Resolve the configured blob directory (`~` is expanded).
    ///
    /// The stock value (`~/.fastinit/blobs`) follows `FASTINIT_HOME`, so a
    /// relocated home keeps its cache inside the relocation.
    pub fn cache_root(&self) -> Result<PathBuf> {
        let raw = self.cache.root.trim();
        if raw.is_empty() || raw == default_cache_root() {
            return paths::blobs_dir();
        }
        paths::expand_tilde(raw)
    }
}

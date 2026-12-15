use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::paths;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub toolchains: Vec<ProfileToolchain>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileToolchain {
    pub name: String,
    pub version: String,
}

impl Profile {
    pub fn load(name: &str) -> Result<Option<Self>> {
        let path = paths::profiles_dir()?.join(format!("{}.toml", name));
        if !path.exists() {
            return Ok(None);
        }
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("Чтение {}", path.display()))?;
        let p: Self = toml::from_str(&content)?;
        Ok(Some(p))
    }

    pub fn save(&self) -> Result<()> {
        let dir = paths::profiles_dir()?;
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.toml", self.name));
        let content = toml::to_string_pretty(self)?;
        std::fs::write(&path, content)?;
        Ok(())
    }

    pub fn list() -> Result<Vec<String>> {
        let dir = paths::profiles_dir()?;
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            if let Some(name) = entry.path().file_stem().and_then(|s| s.to_str()) {
                out.push(name.to_string());
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn create_empty(name: &str) -> Result<Self> {
        let profile = Self {
            name: name.to_string(),
            toolchains: Vec::new(),
            env: BTreeMap::new(),
        };
        profile.save()?;
        Ok(profile)
    }

    pub fn add_toolchain(&mut self, tool: &str, version: &str) {
        self.toolchains.retain(|t| t.name != tool);
        self.toolchains.push(ProfileToolchain {
            name: tool.to_string(),
            version: version.to_string(),
        });
    }

    pub fn remove_toolchain(&mut self, tool: &str) -> bool {
        let before = self.toolchains.len();
        self.toolchains.retain(|t| t.name != tool);
        self.toolchains.len() < before
    }
}

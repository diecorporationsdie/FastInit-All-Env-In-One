use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::paths;
use crate::config::Config;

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
    /// Profile names become file names, so keep them to a safe ASCII subset.
    pub fn validate_name(name: &str) -> Result<()> {
        if name.is_empty() {
            bail!("Имя профиля не может быть пустым");
        }
        if name.len() > 64 {
            bail!("Имя профиля слишком длинное (максимум 64 символа)");
        }
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            bail!(
                "Имя профиля '{}' может содержать только латиницу, цифры, '-' и '_'",
                name
            );
        }
        Ok(())
    }

    pub fn validate_env_key(key: &str) -> Result<()> {
        let mut chars = key.chars();
        let Some(first) = chars.next() else {
            bail!("Имя переменной окружения не может быть пустым");
        };
        if !(first.is_ascii_alphabetic() || first == '_')
            || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            bail!(
                "Некорректное имя переменной '{}'. Используйте [A-Za-z_][A-Za-z0-9_]*",
                key
            );
        }
        Ok(())
    }

    pub fn path(name: &str) -> Result<PathBuf> {
        Self::validate_name(name)?;
        Ok(paths::profiles_dir()?.join(format!("{}.toml", name)))
    }

    pub fn exists(name: &str) -> Result<bool> {
        Ok(Self::path(name)?.exists())
    }

    pub fn load(name: &str) -> Result<Option<Self>> {
        let path = Self::path(name)?;
        if !path.exists() {
            return Ok(None);
        }
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("Чтение {}", path.display()))?;
        let mut p: Self = toml::from_str(&content)
            .with_context(|| format!("Парсинг {}", path.display()))?;
        // Keep the in-memory name and the file name in sync even for
        // hand-edited files.
        p.name = name.to_string();
        Ok(Some(p))
    }

    pub fn save(&self) -> Result<()> {
        Self::validate_name(&self.name)?;
        for key in self.env.keys() {
            Self::validate_env_key(key)?;
        }
        let path = Self::path(&self.name)?;
        let content = toml::to_string_pretty(self)?;
        paths::write_atomic(&path, &content)?;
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
            if entry.path().extension().and_then(|s| s.to_str()) != Some("toml") {
                continue;
            }
            if let Some(name) = entry.path().file_stem().and_then(|s| s.to_str()) {
                out.push(name.to_string());
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn create_empty(name: &str) -> Result<Self> {
        Self::validate_name(name)?;
        let profile = Self {
            name: name.to_string(),
            toolchains: Vec::new(),
            env: BTreeMap::new(),
        };
        profile.save()?;
        Ok(profile)
    }

    /// Create a new profile, refusing to overwrite an existing one.
    pub fn create(name: &str) -> Result<Self> {
        Self::validate_name(name)?;
        if Self::exists(name)? {
            bail!("Профиль '{}' уже существует", name);
        }
        Self::create_empty(name)
    }

    pub fn delete(name: &str) -> Result<bool> {
        let path = Self::path(name)?;
        if path.exists() {
            std::fs::remove_file(&path)
                .with_context(|| format!("Удаление {}", path.display()))?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn rename(old_name: &str, new_name: &str) -> Result<Self> {
        Self::validate_name(new_name)?;
        if old_name == new_name {
            return Self::load(old_name)?
                .ok_or_else(|| anyhow::anyhow!("Профиль '{}' не найден", old_name));
        }
        let mut profile = Self::load(old_name)?
            .ok_or_else(|| anyhow::anyhow!("Профиль '{}' не найден", old_name))?;
        if Self::exists(new_name)? {
            bail!("Профиль '{}' уже существует", new_name);
        }
        let old_path = Self::path(old_name)?;
        profile.name = new_name.to_string();
        profile.save()?;
        std::fs::remove_file(&old_path)
            .with_context(|| format!("Удаление {}", old_path.display()))?;
        Ok(profile)
    }

    /// Ensure at least one profile exists on a fresh installation.
    pub fn ensure_default_profile() -> Result<()> {
        if Self::list()?.is_empty() {
            Self::create_empty("default")?;
        }
        Ok(())
    }

    /// Make sure the configured default profile points to an existing profile.
    pub fn ensure_config_profile(config: &mut Config) -> Result<()> {
        Self::ensure_default_profile()?;
        let profiles = Self::list()?;
        if config.default_profile.is_empty() || !profiles.contains(&config.default_profile) {
            config.default_profile = if profiles.iter().any(|p| p == "default") {
                "default".to_string()
            } else {
                profiles.first().cloned().unwrap_or_else(|| "default".to_string())
            };
            config.save()?;
        }
        Ok(())
    }

    /// Make `name` the active (default) profile.
    pub fn set_default(name: &str) -> Result<()> {
        if !Self::exists(name)? {
            bail!("Профиль '{}' не найден", name);
        }
        let mut config = Config::load()?;
        config.default_profile = name.to_string();
        config.save()
    }

    /// Delete a profile and repair the config if it was the active one.
    pub fn delete_and_fix_config(name: &str) -> Result<bool> {
        if !Self::delete(name)? {
            return Ok(false);
        }
        let mut config = Config::load()?;
        if config.default_profile == name {
            Self::ensure_config_profile(&mut config)?;
        }
        Ok(true)
    }

    /// Rename a profile and update the config if it was the active one.
    pub fn rename_and_fix_config(old_name: &str, new_name: &str) -> Result<Self> {
        let profile = Self::rename(old_name, new_name)?;
        let mut config = Config::load()?;
        if config.default_profile == old_name {
            config.default_profile = new_name.to_string();
            config.save()?;
        }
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

    pub fn set_env(&mut self, key: &str, value: &str) -> Result<()> {
        Self::validate_env_key(key)?;
        self.env.insert(key.to_string(), value.to_string());
        Ok(())
    }

    pub fn unset_env(&mut self, key: &str) -> bool {
        self.env.remove(key).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_profile_names() {
        for bad in ["", "..", "a/b", "a\\b", "a b", "a.b", "профиль"] {
            assert!(Profile::validate_name(bad).is_err(), "{:?}", bad);
        }
        for good in ["default", "rust-web", "a_1"] {
            assert!(Profile::validate_name(good).is_ok(), "{:?}", good);
        }
    }

    #[test]
    fn validates_env_keys() {
        assert!(Profile::validate_env_key("RUST_LOG").is_ok());
        assert!(Profile::validate_env_key("_x1").is_ok());
        for bad in ["", "1X", "A-B", "A B", "A=B"] {
            assert!(Profile::validate_env_key(bad).is_err(), "{:?}", bad);
        }
    }

    #[test]
    fn add_toolchain_replaces_same_tool() {
        let mut p = Profile::default();
        p.add_toolchain("node", "18.0.0");
        p.add_toolchain("node", "20.11.0");
        assert_eq!(p.toolchains.len(), 1);
        assert_eq!(p.toolchains[0].version, "20.11.0");
    }
}

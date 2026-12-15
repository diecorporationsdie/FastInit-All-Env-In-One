use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::paths;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Recipe {
    pub meta: Meta,
    #[serde(default)]
    pub probe: Option<Probe>,
    #[serde(default)]
    pub versions: BTreeMap<String, VersionEntry>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub path_prepend: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Meta {
    pub name: String,
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Probe {
    #[serde(default)]
    pub commands: Vec<String>,
    #[serde(default)]
    pub version_regex: String,
    #[serde(default)]
    pub min_version: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionEntry {
    #[serde(default)]
    pub asset: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Asset {
    pub platform: String,
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub archive: String,
    #[serde(default)]
    pub strip_root: Option<String>,
}

impl Recipe {
    pub fn latest_version(&self) -> Option<&str> {
        self.versions.keys().next_back().map(|s| s.as_str())
    }

    pub fn version(&self, ver: &str) -> Option<&VersionEntry> {
        self.versions.get(ver)
    }

    pub fn asset_for_platform(&self, version: &str, platform: &str) -> Option<&Asset> {
        self.versions
            .get(version)?
            .asset
            .iter()
            .find(|a| a.platform == platform)
    }

    pub fn has_platform(&self, platform: &str) -> bool {
        self.versions
            .values()
            .any(|v| v.asset.iter().any(|a| a.platform == platform))
    }
}

pub struct RecipeRegistry {
    recipes: BTreeMap<String, Recipe>,
    raw: BTreeMap<String, String>,
}

impl RecipeRegistry {
    pub fn load() -> Result<Self> {
        let mut recipes = BTreeMap::new();
        let mut raw = BTreeMap::new();

        for (name, content) in builtin_recipes() {
            let r: Recipe = toml::from_str(content)
                .with_context(|| format!("Парсинг встроенного рецепта {}", name))?;
            recipes.insert(r.meta.name.clone(), r);
            raw.insert(name.to_string(), content.to_string());
        }

        let user_dir = paths::recipes_dir()?;
        if user_dir.exists() {
            for entry in std::fs::read_dir(&user_dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("toml") {
                    continue;
                }
                let content = std::fs::read_to_string(&path)
                    .with_context(|| format!("Чтение {}", path.display()))?;
                let r: Recipe = toml::from_str(&content)
                    .with_context(|| format!("Парсинг {}", path.display()))?;
                recipes.insert(r.meta.name.clone(), r);
                raw.insert(
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("unknown")
                        .to_string(),
                    content,
                );
            }
        }
        Ok(Self { recipes, raw })
    }

    pub fn get(&self, name: &str) -> Option<&Recipe> {
        self.recipes.get(name)
    }

    pub fn get_raw(&self, name: &str) -> Option<&str> {
        self.raw.get(name).map(|s| s.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = &Recipe> {
        self.recipes.values()
    }

    pub fn names(&self) -> Vec<String> {
        self.recipes.keys().cloned().collect()
    }

    pub fn iter_for_current_platform(&self) -> impl Iterator<Item = &Recipe> {
        let platform = current_platform();
        self.recipes
            .values()
            .filter(move |r| r.has_platform(platform))
    }
}

fn builtin_recipes() -> Vec<(&'static str, &'static str)> {
    vec![
        ("python", include_str!("../../../recipes/python.toml")),
        ("node", include_str!("../../../recipes/node.toml")),
        ("go", include_str!("../../../recipes/go.toml")),
        ("deno", include_str!("../../../recipes/deno.toml")),
        ("bun", include_str!("../../../recipes/bun.toml")),
        ("zig", include_str!("../../../recipes/zig.toml")),
        ("cmake", include_str!("../../../recipes/cmake.toml")),
        ("ninja", include_str!("../../../recipes/ninja.toml")),
        ("uv", include_str!("../../../recipes/uv.toml")),
        ("git", include_str!("../../../recipes/git.toml")),
        (
            "android-cmdline-tools",
            include_str!("../../../recipes/android-cmdline-tools.toml"),
        ),
    ]
}

pub fn current_platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        ("macos", "x86_64") => "darwin-x86_64",
        ("macos", "aarch64") => "darwin-aarch64",
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-aarch64",
        _ => "unknown",
    }
}

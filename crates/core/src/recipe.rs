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
        self.versions
            .keys()
            .max_by(|a, b| version_cmp(a, b))
            .map(|s| s.as_str())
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
            raw.insert(r.meta.name.clone(), content.to_string());
            recipes.insert(r.meta.name.clone(), r);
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
                raw.insert(r.meta.name.clone(), content);
                recipes.insert(r.meta.name.clone(), r);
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

/// Normalize a recipe version string (`v1.2.3` -> `1.2.3`) for display and
/// profile references.
pub fn normalize_version(version: &str) -> &str {
    version.trim_start_matches(['v', 'V'])
}

/// Compare two dotted version strings numerically (`1.10` > `1.9`).
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.trim_start_matches(['v', 'V'])
            .split(['.', '-', '+'])
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let a_parts = parse(a);
    let b_parts = parse(b);
    for (x, y) in a_parts.iter().zip(b_parts.iter()) {
        match x.cmp(y) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    a_parts.len().cmp(&b_parts.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn version_cmp_orders_numerically() {
        assert_eq!(version_cmp("1.9.0", "1.10.0"), Ordering::Less);
        assert_eq!(version_cmp("v1.10.0", "1.9.0"), Ordering::Greater);
        assert_eq!(version_cmp("1.2", "1.2.0"), Ordering::Less);
        assert_eq!(version_cmp("1.2.3", "1.2.3"), Ordering::Equal);
    }

    #[test]
    fn latest_version_is_numeric_max_not_lexicographic() {
        let recipe = Recipe {
            meta: Meta {
                name: "x".into(),
                display_name: "X".into(),
                description: String::new(),
                homepage: String::new(),
                source: None,
            },
            probe: None,
            versions: [
                ("1.9.0".to_string(), VersionEntry { asset: vec![] }),
                ("1.10.0".to_string(), VersionEntry { asset: vec![] }),
            ]
            .into_iter()
            .collect(),
            env: BTreeMap::new(),
            path_prepend: vec![],
        };
        assert_eq!(recipe.latest_version(), Some("1.10.0"));
    }

    #[test]
    fn builtin_recipes_parse() {
        let registry = RecipeRegistry::load().expect("load recipes");
        assert!(registry.get("python").is_some());
        assert!(registry.get("node").is_some());
        assert!(registry.get("python").unwrap().latest_version().is_some());
    }
}

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::paths;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Group {
    pub name: String,
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub toolchains: Vec<String>,
}

pub struct GroupRegistry {
    groups: BTreeMap<String, Group>,
}

pub fn validate_group_name(name: &str) -> Result<()> {
    if name.is_empty() {
        anyhow::bail!("Имя группы не может быть пустым");
    }
    if name.len() > 64 {
        anyhow::bail!("Имя группы слишком длинное (максимум 64 символа)");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        anyhow::bail!(
            "Имя группы '{}' может содержать только латиницу, цифры, '-' и '_'",
            name
        );
    }
    Ok(())
}

impl GroupRegistry {
    pub fn load() -> Result<Self> {
        let mut groups = BTreeMap::new();

        for (file_name, content) in builtin_groups() {
            let mut g: Group = toml::from_str(content)
                .with_context(|| format!("Парсинг встроенной группы {}", file_name))?;
            if g.source.is_none() {
                g.source = Some("builtin".to_string());
            }
            groups.insert(g.name.clone(), g);
        }

        let dir = paths::groups_dir()?;
        if dir.exists() {
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("toml") {
                    continue;
                }
                let content = std::fs::read_to_string(&path)
                    .with_context(|| format!("Чтение {}", path.display()))?;
                let mut g: Group = toml::from_str(&content)
                    .with_context(|| format!("Парсинг {}", path.display()))?;
                if g.source.is_none() {
                    g.source = Some("user".to_string());
                }
                groups.insert(g.name.clone(), g);
            }
        }

        Ok(Self { groups })
    }

    pub fn get(&self, name: &str) -> Option<&Group> {
        self.groups.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Group> {
        self.groups.values()
    }

    pub fn names(&self) -> Vec<String> {
        self.groups.keys().cloned().collect()
    }

    pub fn is_builtin(&self, name: &str) -> bool {
        self.groups
            .get(name)
            .and_then(|g| g.source.as_deref())
            .map(|s| s == "builtin")
            .unwrap_or(false)
    }
}

pub fn save_user_group(group: &Group) -> Result<()> {
    validate_group_name(&group.name)?;
    let dir = paths::groups_dir()?;
    std::fs::create_dir_all(&dir)?;
    let mut g = group.clone();
    g.source = Some("user".to_string());
    let path = dir.join(format!("{}.toml", g.name));
    let content = toml::to_string_pretty(&g)?;
    paths::write_atomic(&path, &content)?;
    Ok(())
}

pub fn delete_user_group(name: &str) -> Result<bool> {
    validate_group_name(name)?;
    let path = paths::groups_dir()?.join(format!("{}.toml", name));
    if path.exists() {
        std::fs::remove_file(&path)?;
        return Ok(true);
    }
    Ok(false)
}

fn builtin_groups() -> Vec<(&'static str, &'static str)> {
    vec![
        ("webdev.toml", include_str!("../../../groups/webdev.toml")),
        (
            "pythondev.toml",
            include_str!("../../../groups/pythondev.toml"),
        ),
        (
            "nativedev.toml",
            include_str!("../../../groups/nativedev.toml"),
        ),
        (
            "androiddev.toml",
            include_str!("../../../groups/androiddev.toml"),
        ),
    ]
}

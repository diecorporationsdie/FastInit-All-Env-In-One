use serde::Serialize;
use std::time::Duration;

use crate::recipe::Recipe;

#[derive(Debug, Clone, Serialize)]
pub struct ProbeResult {
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub found_version: Option<String>,
    pub found_path: Option<String>,
    pub status: Status,
    pub recommended_version: Option<String>,
    pub friendly_hint: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Outdated,
    Missing,
    ProbeFailed,
}

pub async fn probe_recipe(recipe: &Recipe) -> ProbeResult {
    let name = recipe.meta.name.clone();
    let display_name = recipe.meta.display_name.clone();
    let description = recipe.meta.description.clone();
    let recommended_version = recipe.latest_version().map(|s| s.to_string());

    let probe = match &recipe.probe {
        Some(p) => p,
        None => {
            return ProbeResult {
                name,
                display_name,
                description,
                found_version: None,
                found_path: None,
                status: Status::ProbeFailed,
                recommended_version,
                friendly_hint: Some("В рецепте нет инструкции для проверки".to_string()),
            };
        }
    };

    let mut found: Option<(String, String)> = None;
    for cmd_str in &probe.commands {
        if let Some((ver, path)) = try_command_async(cmd_str.clone(), probe.version_regex.clone()).await {
            found = Some((ver, path));
            break;
        }
    }

    match found {
        None => ProbeResult {
            name,
            display_name,
            description,
            found_version: None,
            found_path: None,
            status: Status::Missing,
            recommended_version,
            friendly_hint: Some("Не найдено. Можно установить.".to_string()),
        },
        Some((ver, path)) => {
            let status = if let Some(min) = &probe.min_version {
                if version_lt(&ver, min) {
                    Status::Outdated
                } else {
                    Status::Ok
                }
            } else {
                Status::Ok
            };
            ProbeResult {
                name,
                display_name,
                description,
                found_version: Some(ver),
                found_path: Some(path),
                status,
                recommended_version,
                friendly_hint: if status == Status::Outdated {
                    Some("Версия ниже рекомендуемой".to_string())
                } else {
                    Some("Найдено в системе".to_string())
                },
            }
        }
    }
}

async fn try_command_async(cmd_str: String, version_regex: String) -> Option<(String, String)> {
    let fut = tokio::task::spawn_blocking(move || try_command(&cmd_str, &version_regex));
    match tokio::time::timeout(Duration::from_secs(2), fut).await {
        Ok(Ok(res)) => res,
        _ => None,
    }
}

fn try_command(cmd_str: &str, version_regex: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = cmd_str.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    let program = parts[0];
    let args = &parts[1..];

    let path = which::which(program).ok()?;
    let output = std::process::Command::new(&path).args(args).output().ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{}\n{}", stdout, stderr);

    let ver = if !version_regex.is_empty() {
        extract_version(&combined, version_regex)?
    } else {
        combined
            .trim()
            .lines()
            .next()
            .unwrap_or("unknown")
            .to_string()
    };

    Some((ver, path.to_string_lossy().to_string()))
}

fn extract_version(text: &str, pattern: &str) -> Option<String> {
    let re = regex::Regex::new(pattern).ok()?;
    let caps = re.captures(text)?;
    caps.get(1).map(|m| m.as_str().to_string())
}

fn version_lt(a: &str, b: &str) -> bool {
    let a_parts: Vec<u32> = a.split('.').filter_map(|s| s.parse().ok()).collect();
    let b_parts: Vec<u32> = b.split('.').filter_map(|s| s.parse().ok()).collect();
    for (x, y) in a_parts.iter().zip(b_parts.iter()) {
        if x < y {
            return true;
        }
        if x > y {
            return false;
        }
    }
    a_parts.len() < b_parts.len()
}

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::paths;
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

    let mut found: Option<(Option<String>, String)> = None;
    for cmd_str in &probe.commands {
        if let Some(res) = try_command_async(
            cmd_str.clone(),
            probe.version_regex.clone(),
            name.clone(),
        )
        .await
        {
            found = Some(res);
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
        Some((ver_opt, path)) => {
            let status = match (&ver_opt, &probe.min_version) {
                (Some(v), Some(min))
                    if crate::recipe::version_cmp(v, min) == std::cmp::Ordering::Less =>
                {
                    Status::Outdated
                }
                _ => Status::Ok,
            };
            let hint = if is_in_fastinit(&path) {
                "Найдено в fastinit".to_string()
            } else {
                "Найдено в системе".to_string()
            };
            ProbeResult {
                name,
                display_name,
                description,
                found_version: ver_opt,
                found_path: Some(path),
                status,
                recommended_version,
                friendly_hint: Some(hint),
            }
        }
    }
}

async fn try_command_async(
    cmd_str: String,
    version_regex: String,
    tool_name: String,
) -> Option<(Option<String>, String)> {
    let fut = tokio::task::spawn_blocking(move || {
        try_command(&cmd_str, &version_regex, &tool_name)
    });
    match tokio::time::timeout(Duration::from_secs(5), fut).await {
        Ok(Ok(res)) => res,
        _ => None,
    }
}

fn try_command(
    cmd_str: &str,
    version_regex: &str,
    tool_name: &str,
) -> Option<(Option<String>, String)> {
    let parts: Vec<&str> = cmd_str.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    let program = parts[0];
    let args = &parts[1..];

    let path = find_program(program, tool_name)?;

    let version = match run_command(&path, args) {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let combined = format!("{}\n{}", stdout, stderr);
            if !version_regex.is_empty() {
                extract_version(&combined, version_regex)
            } else {
                combined
                    .trim()
                    .lines()
                    .next()
                    .map(|s| s.to_string())
            }
        }
        Err(_) => None,
    };

    Some((version, path.to_string_lossy().to_string()))
}

fn find_program(program: &str, tool_name: &str) -> Option<PathBuf> {
    if let Ok(p) = which::which(program) {
        return Some(p);
    }

    if let Some(p) = find_in_toolchain(program, tool_name) {
        return Some(p);
    }

    if tool_name == "android-cmdline-tools" {
        for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
            if let Ok(root) = std::env::var(var) {
                let base = PathBuf::from(root)
                    .join("cmdline-tools")
                    .join("latest")
                    .join("bin");
                if let Some(p) = find_in_dir(&base, program) {
                    return Some(p);
                }
            }
        }
        #[cfg(windows)]
        {
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                let base = PathBuf::from(local)
                    .join("Android")
                    .join("Sdk")
                    .join("cmdline-tools")
                    .join("latest")
                    .join("bin");
                if let Some(p) = find_in_dir(&base, program) {
                    return Some(p);
                }
            }
        }
    }

    None
}

fn find_in_toolchain(program: &str, tool_name: &str) -> Option<PathBuf> {
    let base = paths::toolchains_dir().ok()?.join(tool_name);
    if !base.exists() {
        return None;
    }

    let mut versions: Vec<PathBuf> = std::fs::read_dir(&base)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    versions.sort_by(|a, b| {
        let name = |p: &PathBuf| {
            p.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string()
        };
        crate::recipe::version_cmp(&name(a), &name(b))
    });
    versions.reverse();

    for dir in &versions {
        let subdirs = ["", "bin", "cmd", "Scripts"];
        for sub in &subdirs {
            let candidate_dir = if sub.is_empty() {
                dir.clone()
            } else {
                dir.join(sub)
            };
            if let Some(p) = find_in_dir(&candidate_dir, program) {
                return Some(p);
            }
        }
        if tool_name == "android-cmdline-tools" {
            let nested = dir.join("cmdline-tools").join("latest").join("bin");
            if let Some(p) = find_in_dir(&nested, program) {
                return Some(p);
            }
        }
    }
    None
}

fn find_in_dir(dir: &Path, program: &str) -> Option<PathBuf> {
    if !dir.exists() {
        return None;
    }
    let exts = if cfg!(windows) {
        vec!["", ".exe", ".bat", ".cmd", ".com"]
    } else {
        vec![""]
    };
    for ext in &exts {
        let p = dir.join(format!("{}{}", program, ext));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn run_command(path: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    if cfg!(windows) && (ext == "bat" || ext == "cmd") {
        let mut cmd = std::process::Command::new("cmd");
        cmd.arg("/c").arg(path).args(args);
        return cmd.output();
    }
    let mut cmd = std::process::Command::new(path);
    cmd.args(args);
    cmd.output()
}

fn extract_version(text: &str, pattern: &str) -> Option<String> {
    let re = regex::Regex::new(pattern).ok()?;
    let caps = re.captures(text)?;
    caps.get(1).map(|m| m.as_str().to_string())
}

fn is_in_fastinit(path: &str) -> bool {
    if let Ok(home) = paths::fastinit_home() {
        if let Ok(rel) = std::path::Path::new(path).strip_prefix(&home) {
            let _ = rel;
            return true;
        }
    }
    path.contains(".fastinit")
}

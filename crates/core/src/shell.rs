use std::collections::BTreeMap;

use crate::paths;
use crate::profile::Profile;
use crate::recipe::RecipeRegistry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
    PowerShell,
    Cmd,
}

impl Shell {
    pub fn detect() -> Self {
        if let Ok(s) = std::env::var("SHELL") {
            let lower = s.to_lowercase();
            if lower.contains("bash") {
                return Shell::Bash;
            }
            if lower.contains("zsh") {
                return Shell::Zsh;
            }
            if lower.contains("fish") {
                return Shell::Fish;
            }
        }
        if cfg!(windows) {
            if std::env::var("PSModulePath").is_ok() {
                return Shell::PowerShell;
            }
            return Shell::Cmd;
        }
        Shell::Bash
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "bash" | "sh" => Some(Shell::Bash),
            "zsh" => Some(Shell::Zsh),
            "fish" => Some(Shell::Fish),
            "powershell" | "pwsh" | "ps" => Some(Shell::PowerShell),
            "cmd" | "bat" => Some(Shell::Cmd),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
            Shell::PowerShell => "powershell",
            Shell::Cmd => "cmd",
        }
    }
}

/// Render a script that activates the profile in the given shell.
///
/// `registry` is optional so the function also works for profiles that only
/// carry explicit env values (e.g. from a bundle without recipes). When a
/// recipe is available, its `path_prepend` and `env` entries are applied with
/// `{install_dir}` expanded; explicit profile env values win.
pub fn render_env_script(
    profile: &Profile,
    shell: Shell,
    registry: Option<&RecipeRegistry>,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    let fastinit_home = paths::fastinit_home().ok();
    let path_entries = collect_path_entries(profile, registry);
    let env = collect_env(profile, registry);

    match shell {
        Shell::Bash | Shell::Zsh => {
            lines.push(format!(
                "export FASTINIT_PROFILE={}",
                sh_quote(&profile.name)
            ));
            if let Some(home) = &fastinit_home {
                lines.push(format!(
                    "export FASTINIT_HOME={}",
                    sh_quote(&home.to_string_lossy())
                ));
            }
            if !path_entries.is_empty() {
                let joined = path_entries
                    .iter()
                    .map(|e| sh_quote(e))
                    .collect::<Vec<_>>()
                    .join(":");
                lines.push(format!("export PATH={}:\"$PATH\"", joined));
            }
            for (k, v) in &env {
                lines.push(format!("export {}={}", k, sh_quote(v)));
            }
        }
        Shell::Fish => {
            lines.push(format!(
                "set -gx FASTINIT_PROFILE {}",
                sh_quote(&profile.name)
            ));
            if let Some(home) = &fastinit_home {
                lines.push(format!(
                    "set -gx FASTINIT_HOME {}",
                    sh_quote(&home.to_string_lossy())
                ));
            }
            for entry in &path_entries {
                lines.push(format!("fish_add_path {}", fish_quote(entry)));
            }
            for (k, v) in &env {
                lines.push(format!("set -gx {} {}", k, fish_quote(v)));
            }
        }
        Shell::PowerShell => {
            lines.push(format!(
                "$env:FASTINIT_PROFILE = {}",
                ps_quote(&profile.name)
            ));
            if let Some(home) = &fastinit_home {
                lines.push(format!(
                    "$env:FASTINIT_HOME = {}",
                    ps_quote(&home.to_string_lossy())
                ));
            }
            if !path_entries.is_empty() {
                let joined = path_entries.join(";");
                lines.push(format!(
                    "$env:PATH = {} + \";\" + $env:PATH",
                    ps_quote(&joined)
                ));
            }
            for (k, v) in &env {
                lines.push(format!("$env:{} = {}", k, ps_quote(v)));
            }
        }
        Shell::Cmd => {
            lines.push(format!("set \"FASTINIT_PROFILE={}\"", cmd_quote(&profile.name)));
            if let Some(home) = &fastinit_home {
                lines.push(format!(
                    "set \"FASTINIT_HOME={}\"",
                    cmd_quote(&home.display().to_string())
                ));
            }
            if !path_entries.is_empty() {
                let joined = path_entries
                    .iter()
                    .map(|e| cmd_quote(e))
                    .collect::<Vec<_>>()
                    .join(";");
                lines.push(format!("set \"PATH={};%PATH%\"", joined));
            }
            for (k, v) in &env {
                lines.push(format!("set \"{}={}\"", k, cmd_quote(v)));
            }
        }
    }

    lines.join("\n")
}

/// A short human hint for activating a profile in the given shell.
pub fn activation_hint(profile: &str, shell: Shell) -> String {
    match shell {
        Shell::Bash | Shell::Zsh => format!("eval \"$(fastinit profile env {})\"", profile),
        Shell::Fish => format!("fastinit profile env {} | source", profile),
        Shell::PowerShell => format!("fastinit profile env {} | Invoke-Expression", profile),
        Shell::Cmd => format!(
            "fastinit profile env {} --shell cmd > env.cmd && env.cmd",
            profile
        ),
    }
}

fn collect_path_entries(profile: &Profile, registry: Option<&RecipeRegistry>) -> Vec<String> {
    let mut out = Vec::new();
    for tc in &profile.toolchains {
        let Ok(dir) = crate::installer::toolchain_install_dir(&tc.name, &tc.version) else {
            continue;
        };
        let install_dir = dir.to_string_lossy().to_string();
        let mut pushed = false;
        if let Some(recipe) = registry.and_then(|r| r.get(&tc.name)) {
            for entry in &recipe.path_prepend {
                let expanded = entry.replace("{install_dir}", &install_dir);
                if !out.contains(&expanded) {
                    out.push(expanded);
                }
                pushed = true;
            }
        }
        if !pushed {
            // Fallback for profiles referencing a recipe that is no longer
            // present (or recipes without explicit path_prepend).
            for sub in ["bin", "Scripts", ""] {
                let entry = if sub.is_empty() {
                    install_dir.clone()
                } else {
                    format!("{}/{}", install_dir.replace('\\', "/"), sub)
                };
                if !out.contains(&entry) {
                    out.push(entry);
                }
            }
        }
    }
    out
}

fn collect_env(profile: &Profile, registry: Option<&RecipeRegistry>) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    for tc in &profile.toolchains {
        let Ok(dir) = crate::installer::toolchain_install_dir(&tc.name, &tc.version) else {
            continue;
        };
        let Some(recipe) = registry.and_then(|r| r.get(&tc.name)) else {
            continue;
        };
        let install_dir = dir.to_string_lossy().to_string();
        for (k, v) in &recipe.env {
            env.insert(k.clone(), v.replace("{install_dir}", &install_dir));
        }
    }
    for (k, v) in &profile.env {
        env.insert(k.clone(), v.clone());
    }
    env
}

/// Single-quote for POSIX shells: `'` is escaped as `'\''`.
fn sh_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Fish supports backslash escapes inside single quotes.
fn fish_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c))
    {
        s.to_string()
    } else {
        format!(
            "'{}'",
            s.replace('\\', "\\\\").replace('\'', "\\'")
        )
    }
}

/// PowerShell single-quoted strings are literal; `'` is doubled.
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Escape a value for `set "KEY=value"` in cmd/batch.
fn cmd_quote(s: &str) -> String {
    s.replace('%', "%%").replace('"', "^\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bash_quotes_single_quotes() {
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn powershell_quotes_single_quotes() {
        assert_eq!(ps_quote("it's"), "'it''s'");
    }

    #[test]
    fn cmd_escapes_percent() {
        assert_eq!(cmd_quote("50%"), "50%%");
    }

    #[test]
    fn render_uses_profile_env_and_quotes() {
        let mut profile = Profile {
            name: "dev".into(),
            toolchains: vec![],
            env: BTreeMap::new(),
        };
        profile.set_env("MSG", "a b").unwrap();
        let script = render_env_script(&profile, Shell::Bash, None);
        assert!(script.contains("export FASTINIT_PROFILE=dev"));
        assert!(script.contains("export MSG='a b'"));
    }
}

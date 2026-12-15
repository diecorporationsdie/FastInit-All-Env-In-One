use crate::paths;
use crate::profile::Profile;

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

pub fn render_env_script(profile: &Profile, shell: Shell) -> String {
    let mut lines: Vec<String> = Vec::new();
    let fastinit_home = paths::fastinit_home().ok();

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
            let path_entries = collect_path_entries(profile);
            if !path_entries.is_empty() {
                lines.push(format!("export PATH=\"{}:$PATH\"", path_entries.join(":")));
            }
            for (k, v) in &profile.env {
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
            for entry in collect_path_entries(profile) {
                lines.push(format!("fish_add_path {}", sh_quote(&entry)));
            }
            for (k, v) in &profile.env {
                lines.push(format!("set -gx {} {}", k, sh_quote(v)));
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
            let path_entries = collect_path_entries(profile);
            if !path_entries.is_empty() {
                let joined = path_entries
                    .iter()
                    .map(|e| e.replace('"', "`\""))
                    .collect::<Vec<_>>()
                    .join(";");
                lines.push(format!("$env:PATH = \"{};$env:PATH\"", joined));
            }
            for (k, v) in &profile.env {
                lines.push(format!("$env:{} = {}", k, ps_quote(v)));
            }
        }
        Shell::Cmd => {
            lines.push(format!("set FASTINIT_PROFILE={}", profile.name));
            if let Some(home) = &fastinit_home {
                lines.push(format!("set FASTINIT_HOME={}", home.display()));
            }
            let path_entries = collect_path_entries(profile);
            if !path_entries.is_empty() {
                lines.push(format!("set PATH={};%PATH%", path_entries.join(";")));
            }
            for (k, v) in &profile.env {
                lines.push(format!("set {}={}", k, v));
            }
        }
    }

    lines.join("\n")
}

fn collect_path_entries(profile: &Profile) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(toolchains_root) = paths::toolchains_dir() {
        for tc in &profile.toolchains {
            let dir = toolchains_root.join(&tc.name).join(&tc.version);
            out.push(dir.join("bin").to_string_lossy().to_string());
            out.push(dir.join("Scripts").to_string_lossy().to_string());
            out.push(dir.to_string_lossy().to_string());
        }
    }
    out
}

fn sh_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c))
    {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('"', "\\\""))
    }
}

fn ps_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "`\""))
}

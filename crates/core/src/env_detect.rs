use std::io::IsTerminal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    DesktopGui,
    TerminalTui,
    Ci,
    Server,
}

pub fn detect() -> Environment {
    if std::env::var("CI").is_ok()
        || std::env::var("GITHUB_ACTIONS").is_ok()
        || std::env::var("GITLAB_CI").is_ok()
    {
        return Environment::Ci;
    }
    if !std::io::stdout().is_terminal() {
        return Environment::Server;
    }
    Environment::TerminalTui
}

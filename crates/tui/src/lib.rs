use anyhow::Result;
use crossterm::{
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Gauge, List, ListItem, Paragraph, Row, Table, Tabs, Wrap},
    Frame, Terminal,
};
use std::io;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

use fastinit_core::cache::{Cache, ProgressFn};
use fastinit_core::config::Config;
use fastinit_core::db::Db;
use fastinit_core::installer::Installer;
use fastinit_core::paths;
use fastinit_core::probe::{probe_recipe, ProbeResult, Status};
use fastinit_core::profile::Profile;
use fastinit_core::recipe::{current_platform, RecipeRegistry};

const CYAN: Color = Color::Rgb(0, 255, 224);
const MAGENTA: Color = Color::Rgb(255, 45, 149);
const LIME: Color = Color::Rgb(180, 255, 57);
const AMBER: Color = Color::Rgb(255, 176, 32);
const PANEL: Color = Color::Rgb(18, 24, 41);
const TEXT: Color = Color::Rgb(230, 236, 255);
const MUTED: Color = Color::Rgb(122, 137, 176);
const BG_HIGHLIGHT: Color = Color::Rgb(30, 40, 70);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Dashboard,
    Profiles,
    Toolchains,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OnboardingStep {
    Welcome,
    ChooseToolchains,
    Done,
}

struct App {
    screen: Screen,
    onboarding: Option<OnboardingStep>,
    onboarding_selection: Vec<bool>,
    onboarding_names: Vec<String>,
    probes: Vec<ProbeResult>,
    dashboard_selected: usize,
    log: Vec<String>,
    config: Config,
    profiles: Vec<String>,
    profiles_selected: usize,
    profiles_data: Vec<Profile>,
    registry: Arc<RecipeRegistry>,
    installer: Installer,
    db: Arc<Db>,
    should_quit: bool,
    install_rx: Option<mpsc::UnboundedReceiver<InstallMsg>>,
    installing: Option<InstallProgress>,
    toolchains_selected: usize,
    recipe_names: Vec<String>,
    settings_selected: usize,
    refreshing: bool,
}

struct InstallProgress {
    name: String,
    downloaded: u64,
    total: Option<u64>,
}

enum InstallMsg {
    Progress { name: String, downloaded: u64, total: Option<u64> },
    Done { name: String, ok: bool, msg: String },
}

impl App {
    fn new() -> Result<Self> {
        let db_path = paths::db_path()?;
        let db = Arc::new(Db::open(&db_path)?);
        let cache = Arc::new(Cache::new(db.clone())?);
        let registry = Arc::new(RecipeRegistry::load()?);
        let installer = Installer::new(cache.clone(), db.clone(), registry.clone());
        let config = Config::load()?;
        let profiles = Profile::list()?;
        let profiles_data = profiles
            .iter()
            .filter_map(|name| Profile::load(name).ok().flatten())
            .collect();
        let recipe_names: Vec<String> = registry.iter().map(|r| r.meta.name.clone()).collect();

        let onboarding = if config.onboarding_done {
            None
        } else {
            Some(OnboardingStep::Welcome)
        };
        let onboarding_names = vec![
            "python".to_string(),
            "node".to_string(),
            "go".to_string(),
            "deno".to_string(),
        ];
        let onboarding_selection = vec![true; onboarding_names.len()];

        Ok(Self {
            screen: Screen::Toolchains,
            onboarding,
            onboarding_selection,
            onboarding_names,
            probes: Vec::new(),
            dashboard_selected: 0,
            log: vec!["Добро пожаловать в fastinit!".into()],
            config,
            profiles,
            profiles_selected: 0,
            profiles_data,
            registry,
            installer,
            db,
            should_quit: false,
            install_rx: None,
            installing: None,
            toolchains_selected: 0,
            recipe_names,
            settings_selected: 0,
            refreshing: false,
        })
    }

    async fn refresh_probes(&mut self) -> Result<()> {
        self.refreshing = true;
        let mut results = Vec::new();
        for recipe in self.registry.iter() {
            results.push(probe_recipe(recipe).await);
        }
        self.probes = results;
        self.refreshing = false;
        if self.dashboard_selected >= self.probes.len() {
            self.dashboard_selected = 0;
        }
        Ok(())
    }

    fn push_log(&mut self, line: String) {
        self.log.push(line);
        if self.log.len() > 50 {
            let excess = self.log.len() - 50;
            self.log.drain(0..excess);
        }
    }

    fn is_cached(&self, name: &str) -> bool {
        let Some(recipe) = self.registry.get(name) else {
            return false;
        };
        let Some(version) = recipe.latest_version() else {
            return false;
        };
        let Some(asset) = recipe.asset_for_platform(version, current_platform()) else {
            return false;
        };
        self.db
            .find_blob_by_url(&asset.url)
            .ok()
            .flatten()
            .is_some()
    }

    fn is_in_system(&self, name: &str) -> bool {
        self.probes
            .iter()
            .find(|p| p.name == name)
            .map(|p| matches!(p.status, Status::Ok | Status::Outdated))
            .unwrap_or(false)
    }

    fn spawn_install(&mut self, name: String) {
        if self.installing.is_some() {
            self.push_log("⏳ Уже идёт операция. Дождитесь окончания.".into());
            return;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        self.install_rx = Some(rx);
        self.installing = Some(InstallProgress {
            name: name.clone(),
            downloaded: 0,
            total: None,
        });
        self.push_log(format!("→ Устанавливаем {}", name));

        let installer = self.installer.clone();
        let name_clone = name.clone();
        let tx_progress = tx.clone();
        let progress: ProgressFn = Arc::new(move |downloaded, total| {
            let _ = tx_progress.send(InstallMsg::Progress {
                name: name_clone.clone(),
                downloaded,
                total,
            });
        });

        tokio::spawn(async move {
            let result = installer.install(&name, None, Some(progress), false).await;
            match result {
                Ok(tc) => {
                    let _ = tx.send(InstallMsg::Done {
                        name: tc.name,
                        ok: true,
                        msg: format!("{} установлен ({})", tc.version, tc.install_dir.display()),
                    });
                }
                Err(e) => {
                    let _ = tx.send(InstallMsg::Done {
                        name,
                        ok: false,
                        msg: format!("{}", e),
                    });
                }
            }
        });
    }

    fn spawn_cache(&mut self, name: String) {
        if self.installing.is_some() {
            self.push_log("⏳ Уже идёт операция. Дождитесь окончания.".into());
            return;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        self.install_rx = Some(rx);
        self.installing = Some(InstallProgress {
            name: name.clone(),
            downloaded: 0,
            total: None,
        });
        self.push_log(format!("→ Кешируем {}", name));

        let installer = self.installer.clone();
        let name_clone = name.clone();
        let tx_progress = tx.clone();
        let progress: ProgressFn = Arc::new(move |downloaded, total| {
            let _ = tx_progress.send(InstallMsg::Progress {
                name: name_clone.clone(),
                downloaded,
                total,
            });
        });

        tokio::spawn(async move {
            let result = installer.cache_only(&name, None, Some(progress)).await;
            match result {
                Ok(blob) => {
                    let preview = if blob.sha256.len() >= 12 {
                        &blob.sha256[..12]
                    } else {
                        &blob.sha256[..]
                    };
                    let _ = tx.send(InstallMsg::Done {
                        name,
                        ok: true,
                        msg: format!(
                            "закешировано ({:.1} MB, sha256: {}…)",
                            blob.size as f64 / 1_048_576.0,
                            preview
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(InstallMsg::Done {
                        name,
                        ok: false,
                        msg: format!("{}", e),
                    });
                }
            }
        });
    }

    fn drain_install_msgs(&mut self) {
        let mut msgs = Vec::new();
        if let Some(rx) = self.install_rx.as_mut() {
            while let Ok(msg) = rx.try_recv() {
                msgs.push(msg);
            }
        }
        for msg in msgs {
            match msg {
                InstallMsg::Progress { name, downloaded, total } => {
                    if let Some(p) = self.installing.as_mut() {
                        if p.name == name {
                            p.downloaded = downloaded;
                            p.total = total;
                        }
                    }
                }
                InstallMsg::Done { name, ok, msg } => {
                    self.installing = None;
                    self.install_rx = None;
                    if ok {
                        self.push_log(format!("✅ {}: {}", name, msg));
                    } else {
                        self.push_log(format!("❌ {}: {}", name, msg));
                    }
                    if let Some(recipe) = self.registry.get(&name) {
                        let recipe_clone = recipe.clone();
                        let new_probe = futures_block_on(probe_recipe(&recipe_clone));
                        if let Some(pos) = self.probes.iter().position(|p| p.name == name) {
                            self.probes[pos] = new_probe;
                        }
                    }
                }
            }
        }
    }
}

fn futures_block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(future))
}

pub async fn run() -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = run_loop(&mut terminal).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    result
}

async fn run_loop<B: ratatui::backend::Backend>(terminal: &mut Terminal<B>) -> Result<()> {
    let mut app = App::new()?;
    app.refresh_probes().await?;

    loop {
        terminal.draw(|f| draw(f, &app))?;
        app.drain_install_msgs();

        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    handle_key(&mut app, key).await?;
                }
                _ => {}
            }
        }

        if app.should_quit {
            break;
        }
    }
    Ok(())
}

async fn handle_key(app: &mut App, key: KeyEvent) -> Result<()> {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.should_quit = true;
        return Ok(());
    }

    if let Some(step) = app.onboarding {
        return handle_onboarding_key(app, key, step).await;
    }

    match key.code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Char('1') => app.screen = Screen::Dashboard,
        KeyCode::Char('2') => app.screen = Screen::Profiles,
        KeyCode::Char('3') => app.screen = Screen::Toolchains,
        KeyCode::Char('4') => app.screen = Screen::Settings,
        KeyCode::Tab => {
            app.screen = match app.screen {
                Screen::Dashboard => Screen::Profiles,
                Screen::Profiles => Screen::Toolchains,
                Screen::Toolchains => Screen::Settings,
                Screen::Settings => Screen::Dashboard,
            };
        }
        KeyCode::BackTab => {
            app.screen = match app.screen {
                Screen::Dashboard => Screen::Settings,
                Screen::Profiles => Screen::Dashboard,
                Screen::Toolchains => Screen::Profiles,
                Screen::Settings => Screen::Toolchains,
            };
        }
        KeyCode::Down | KeyCode::Char('j') => move_selection(app, 1),
        KeyCode::Up | KeyCode::Char('k') => move_selection(app, -1),
        KeyCode::Char('r') => {
            if !app.refreshing {
                app.push_log("Проверяем систему...".into());
                app.refresh_probes().await?;
                app.push_log("Проверка завершена.".into());
            }
        }
        KeyCode::Enter => handle_enter(app).await?,
        _ => {}
    }
    Ok(())
}

fn move_selection(app: &mut App, delta: i32) {
    match app.screen {
        Screen::Dashboard => {
            if app.probes.is_empty() {
                return;
            }
            let len = app.probes.len() as i32;
            let new = (app.dashboard_selected as i32 + delta).max(0).min(len - 1);
            app.dashboard_selected = new as usize;
        }
        Screen::Profiles => {
            if app.profiles.is_empty() {
                return;
            }
            let len = app.profiles.len() as i32;
            let new = (app.profiles_selected as i32 + delta).max(0).min(len - 1);
            app.profiles_selected = new as usize;
        }
        Screen::Toolchains => {
            if app.recipe_names.is_empty() {
                return;
            }
            let len = app.recipe_names.len() as i32;
            let new = (app.toolchains_selected as i32 + delta).max(0).min(len - 1);
            app.toolchains_selected = new as usize;
        }
        Screen::Settings => {
            let len = 4i32;
            let new = (app.settings_selected as i32 + delta).max(0).min(len - 1);
            app.settings_selected = new as usize;
        }
    }
}

async fn handle_enter(app: &mut App) -> Result<()> {
    match app.screen {
        Screen::Dashboard => {
            if let Some(p) = app.probes.get(app.dashboard_selected) {
                let name = p.name.clone();
                smart_action(app, name);
            }
        }
        Screen::Toolchains => {
            if let Some(name) = app.recipe_names.get(app.toolchains_selected).cloned() {
                smart_action(app, name);
            }
        }
        _ => {}
    }
    Ok(())
}

fn smart_action(app: &mut App, name: String) {
    let in_system = app.is_in_system(&name);
    let cached = app.is_cached(&name);

    if in_system && cached {
        app.push_log(format!("✅ {} — уже в системе и в кеше", name));
    } else if in_system && !cached {
        app.push_log(format!("💾 {} в системе, но не в кеше — кешируем", name));
        app.spawn_cache(name);
    } else {
        app.spawn_install(name);
    }
}

async fn handle_onboarding_key(app: &mut App, key: KeyEvent, step: OnboardingStep) -> Result<()> {
    match step {
        OnboardingStep::Welcome => match key.code {
            KeyCode::Enter => app.onboarding = Some(OnboardingStep::ChooseToolchains),
            KeyCode::Esc | KeyCode::Char('q') => {
                app.config.onboarding_done = true;
                app.config.save()?;
                app.onboarding = None;
            }
            _ => {}
        },
        OnboardingStep::ChooseToolchains => match key.code {
            KeyCode::Enter => {
                app.config.onboarding_done = true;
                app.config.save()?;
                let to_install: Vec<String> = app
                    .onboarding_names
                    .iter()
                    .zip(app.onboarding_selection.iter())
                    .filter(|(_, &sel)| sel)
                    .map(|(n, _)| n.clone())
                    .collect();
                app.onboarding = Some(OnboardingStep::Done);
                for name in to_install {
                    if app.registry.get(&name).is_some() && !app.is_in_system(&name) {
                        app.spawn_install(name);
                    }
                }
            }
            KeyCode::Esc => {
                app.config.onboarding_done = true;
                app.config.save()?;
                app.onboarding = None;
            }
            KeyCode::Up | KeyCode::Char('k') => {}
            KeyCode::Down | KeyCode::Char('j') => {}
            KeyCode::Char(' ') => {}
            _ => {}
        },
        OnboardingStep::Done => match key.code {
            KeyCode::Enter | KeyCode::Esc => {
                app.onboarding = None;
                app.refresh_probes().await?;
            }
            _ => {}
        },
    }
    Ok(())
}

fn cyber_block<'a>(title: &'a str) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(CYAN))
        .title(Span::styled(
            format!(" {} ", title),
            Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(PANEL).fg(TEXT))
}

fn draw(f: &mut Frame, app: &App) {
    if let Some(step) = app.onboarding {
        draw_onboarding(f, app, step);
        return;
    }

    let area = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(4),
            Constraint::Length(1),
        ])
        .split(area);

    draw_header(f, app, chunks[0]);
    match app.screen {
        Screen::Dashboard => draw_dashboard(f, app, chunks[1]),
        Screen::Profiles => draw_profiles(f, app, chunks[1]),
        Screen::Toolchains => draw_toolchains(f, app, chunks[1]),
        Screen::Settings => draw_settings(f, app, chunks[1]),
    }
    draw_log(f, app, chunks[2]);
    draw_footer(f, app, chunks[3]);
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let titles: Vec<Line> = vec![
        Line::from("1 Dashboard"),
        Line::from("2 Profiles"),
        Line::from("3 Toolchains"),
        Line::from("4 Settings"),
    ];
    let idx = match app.screen {
        Screen::Dashboard => 0,
        Screen::Profiles => 1,
        Screen::Toolchains => 2,
        Screen::Settings => 3,
    };
    let tabs = Tabs::new(titles)
        .select(idx)
        .style(Style::default().fg(MUTED).bg(PANEL))
        .highlight_style(Style::default().fg(CYAN).add_modifier(Modifier::BOLD))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(CYAN))
                .title(Span::styled(
                    " FASTINIT ",
                    Style::default()
                        .fg(MAGENTA)
                        .add_modifier(Modifier::BOLD),
                ))
                .style(Style::default().bg(PANEL)),
        );
    f.render_widget(tabs, area);
}

fn draw_dashboard(f: &mut Frame, app: &App, area: Rect) {
    let block = cyber_block("Dashboard");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(inner);

    let ok = app.probes.iter().filter(|p| p.status == Status::Ok).count();
    let outdated = app.probes.iter().filter(|p| p.status == Status::Outdated).count();
    let missing = app.probes.iter().filter(|p| p.status == Status::Missing).count();

    let status_line = if app.refreshing {
        Line::from(Span::styled(
            "🔍 Проверяем систему...",
            Style::default().fg(CYAN),
        ))
    } else {
        Line::from(vec![
            Span::styled("Статус: ", Style::default().fg(MUTED)),
            Span::styled(format!("{} ✅  ", ok), Style::default().fg(LIME)),
            Span::styled(format!("{} ⚠️  ", outdated), Style::default().fg(AMBER)),
            Span::styled(format!("{} ❌  ", missing), Style::default().fg(MAGENTA)),
            Span::styled(format!("· всего {}", app.probes.len()), Style::default().fg(MUTED)),
        ])
    };
    f.render_widget(Paragraph::new(status_line), chunks[0]);

    let header = Row::new(vec!["", "Имя", "Версия", "Система", "Кеш", "Действие"])
        .style(Style::default().fg(CYAN).add_modifier(Modifier::BOLD))
        .bottom_margin(0);

    let rows: Vec<Row> = app
        .probes
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (icon, color) = match p.status {
                Status::Ok => ("✅", LIME),
                Status::Outdated => ("⚠️", AMBER),
                Status::Missing => ("❌", MAGENTA),
                Status::ProbeFailed => ("🔍", CYAN),
            };
            let cached = app.is_cached(&p.name);
            let (cache_icon, cache_color) = if cached {
                ("💾", LIME)
            } else {
                ("—", MUTED)
            };
            let action = if app.is_in_system(&p.name) && cached {
                "✓ готово"
            } else if app.is_in_system(&p.name) {
                "кешировать"
            } else {
                "установить"
            };
            let style = if i == app.dashboard_selected {
                Style::default().bg(BG_HIGHLIGHT).fg(CYAN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT)
            };
            Row::new(vec![
                Cell::from(if i == app.dashboard_selected { "▶" } else { " " }),
                Cell::from(p.name.clone()),
                Cell::from(p.found_version.clone().unwrap_or_else(|| "—".into())),
                Cell::from(icon).style(Style::default().fg(color)),
                Cell::from(cache_icon).style(Style::default().fg(cache_color)),
                Cell::from(action),
            ])
            .style(style)
        })
        .collect();

    let widths = [
        Constraint::Length(2),
        Constraint::Length(14),
        Constraint::Length(12),
        Constraint::Length(8),
        Constraint::Length(5),
        Constraint::Min(12),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(Block::default().borders(Borders::NONE));
    f.render_widget(table, chunks[1]);
}

fn draw_profiles(f: &mut Frame, app: &App, area: Rect) {
    let block = cyber_block("Profiles");
    let inner = block.inner(area);
    f.render_widget(block, area);

    if app.profiles_data.is_empty() {
        f.render_widget(
            Paragraph::new("Нет профилей. Создайте через `fastinit profile create <name>`.")
                .style(Style::default().fg(MUTED)),
            inner,
        );
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(24), Constraint::Min(20)])
        .split(inner);

    let items: Vec<ListItem> = app
        .profiles
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let style = if i == app.profiles_selected {
                Style::default().bg(BG_HIGHLIGHT).fg(CYAN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT)
            };
            ListItem::new(name.clone()).style(style)
        })
        .collect();
    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(CYAN)),
    );
    f.render_widget(list, chunks[0]);

    if let Some(p) = app.profiles_data.get(app.profiles_selected) {
        let mut text = vec![
            Line::from(Span::styled(
                format!("Профиль: {}", p.name),
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled("Тулчейны:", Style::default().fg(MUTED))),
        ];
        if p.toolchains.is_empty() {
            text.push(Line::from("  (пусто)"));
        } else {
            for tc in &p.toolchains {
                text.push(Line::from(format!("  · {} {}", tc.name, tc.version)));
            }
        }
        text.push(Line::from(""));
        text.push(Line::from(Span::styled("Активация:", Style::default().fg(MUTED))));
        text.push(Line::from(Span::styled(
            format!("  eval \"$(fastinit profile env {})\"", p.name),
            Style::default().fg(LIME),
        )));
        f.render_widget(
            Paragraph::new(text).wrap(Wrap { trim: false }),
            chunks[1],
        );
    }
}

fn draw_toolchains(f: &mut Frame, app: &App, area: Rect) {
    let block = cyber_block("Toolchains");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let header = Row::new(vec!["", "Имя", "Версия", "Система", "Кеш", "Действие"])
        .style(Style::default().fg(CYAN).add_modifier(Modifier::BOLD));

    let rows: Vec<Row> = app
        .recipe_names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let recipe = app.registry.get(name);
            let ver = recipe
                .and_then(|r| r.latest_version())
                .unwrap_or("?")
                .to_string();

            let probe = app.probes.iter().find(|p| p.name == *name);
            let (sys_icon, sys_color) = match probe.map(|p| p.status) {
                Some(Status::Ok) => ("✅", LIME),
                Some(Status::Outdated) => ("⚠️", AMBER),
                Some(Status::Missing) => ("❌", MAGENTA),
                Some(Status::ProbeFailed) => ("🔍", CYAN),
                None => ("…", MUTED),
            };

            let cached = app.is_cached(name);
            let (cache_icon, cache_color) = if cached {
                ("💾", LIME)
            } else {
                ("—", MUTED)
            };

            let in_sys = app.is_in_system(name);
            let action = if in_sys && cached {
                "✓ готово"
            } else if in_sys {
                "кешировать"
            } else {
                "установить"
            };

            let style = if i == app.toolchains_selected {
                Style::default().bg(BG_HIGHLIGHT).fg(CYAN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT)
            };

            Row::new(vec![
                Cell::from(if i == app.toolchains_selected { "▶" } else { " " }),
                Cell::from(name.clone()),
                Cell::from(ver),
                Cell::from(sys_icon).style(Style::default().fg(sys_color)),
                Cell::from(cache_icon).style(Style::default().fg(cache_color)),
                Cell::from(action),
            ])
            .style(style)
        })
        .collect();

    let widths = [
        Constraint::Length(2),
        Constraint::Length(14),
        Constraint::Length(10),
        Constraint::Length(8),
        Constraint::Length(5),
        Constraint::Min(12),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(Block::default().borders(Borders::NONE));
    f.render_widget(table, inner);
}

fn draw_settings(f: &mut Frame, app: &App, area: Rect) {
    let block = cyber_block("Settings");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let paths_info = paths::fastinit_home()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "?".to_string());

    let blobs_count = app.db.all_blobs().map(|b| b.len()).unwrap_or(0);
    let total_bytes: i64 = app
        .db
        .all_blobs()
        .map(|b| b.iter().map(|(_, s)| *s).sum())
        .unwrap_or(0);

    let items: Vec<ListItem> = vec![
        ListItem::new(format!("FASTINIT_HOME: {}", paths_info)),
        ListItem::new(format!(
            "Кеш: {} файлов, {:.2} MB",
            blobs_count,
            total_bytes as f64 / 1_048_576.0
        )),
        ListItem::new(format!(
            "Активация: eval \"$(fastinit profile env {})\"",
            app.config.default_profile
        )),
        ListItem::new(format!(
            "Тема: {} · анимации: {}",
            app.config.ui.theme,
            if app.config.ui.animations { "вкл" } else { "выкл" }
        )),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, item)| {
        let style = if i == app.settings_selected {
            Style::default().bg(BG_HIGHLIGHT).fg(CYAN).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(TEXT)
        };
        item.style(style)
    })
    .collect();

    let list = List::new(items);
    f.render_widget(list, inner);
}

fn draw_log(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
        .title(Span::styled(" Лог ", Style::default().fg(MUTED)))
        .style(Style::default().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let available = inner.height as usize;
    let start = app.log.len().saturating_sub(available);
    let lines: Vec<Line> = app.log[start..]
        .iter()
        .map(|s| {
            let color = if s.starts_with("✅") {
                LIME
            } else if s.starts_with("❌") {
                MAGENTA
            } else if s.starts_with("→") || s.starts_with("💾") {
                CYAN
            } else if s.starts_with("⏳") {
                AMBER
            } else {
                MUTED
            };
            Line::from(Span::styled(s.clone(), Style::default().fg(color)))
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let line = if let Some(p) = &app.installing {
        let pct = p
            .total
            .map(|t| if t > 0 { (p.downloaded as f64 / t as f64 * 100.0) as u16 } else { 0 })
            .unwrap_or(0);
        let text = format!(
            "⏳ {} · {}% · {:.1} MB",
            p.name,
            pct,
            p.downloaded as f64 / 1_048_576.0
        );
        let gauge = Gauge::default()
            .gauge_style(Style::default().fg(CYAN).bg(PANEL))
            .percent(pct.min(100))
            .label(text);
        f.render_widget(gauge, area);
        return;
    } else {
        Line::from(vec![
            Span::styled(" Tab ", Style::default().fg(CYAN)),
            Span::raw("раздел · "),
            Span::styled("↑↓ ", Style::default().fg(CYAN)),
            Span::raw("навигация · "),
            Span::styled("Enter ", Style::default().fg(CYAN)),
            Span::raw("умное действие · "),
            Span::styled("r ", Style::default().fg(CYAN)),
            Span::raw("проверить · "),
            Span::styled("q ", Style::default().fg(CYAN)),
            Span::raw("выход"),
        ])
    };
    f.render_widget(Paragraph::new(line).style(Style::default().fg(MUTED)), area);
}

fn draw_onboarding(f: &mut Frame, app: &App, step: OnboardingStep) {
    let area = f.area();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MAGENTA))
        .title(Span::styled(
            " FASTINIT · Первый запуск ",
            Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(PANEL).fg(TEXT));
    let inner = block.inner(area);
    f.render_widget(block, area);

    match step {
        OnboardingStep::Welcome => {
            let lines = vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  Привет! Мы поможем настроить рабочее окружение",
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "  в один запуск.",
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(Span::styled("  ✓ Всё ставится в свою папку", Style::default().fg(LIME))),
                Line::from(Span::styled("  ✓ Система не трогается", Style::default().fg(LIME))),
                Line::from(Span::styled("  ✓ Никаких прав администратора", Style::default().fg(LIME))),
                Line::from(""),
                Line::from(""),
                Line::from(vec![
                    Span::styled("  [ ", Style::default().fg(MUTED)),
                    Span::styled("Enter", Style::default().fg(CYAN).add_modifier(Modifier::BOLD)),
                    Span::styled(" ] — Начать", Style::default().fg(MUTED)),
                    Span::raw("    "),
                    Span::styled("[ ", Style::default().fg(MUTED)),
                    Span::styled("Esc", Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD)),
                    Span::styled(" ] — Пропустить", Style::default().fg(MUTED)),
                ]),
            ];
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        OnboardingStep::ChooseToolchains => {
            let mut lines = vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  Что установить?",
                    Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
            ];
            for (i, name) in app.onboarding_names.iter().enumerate() {
                let checked = app.onboarding_selection.get(i).copied().unwrap_or(false);
                let mark = if checked { "✅" } else { "☐" };
                let color = if checked { LIME } else { MUTED };
                let installed = app.is_in_system(name);
                let extra = if installed {
                    Span::styled("  (уже есть в системе)", Style::default().fg(CYAN))
                } else {
                    Span::raw("")
                };
                lines.push(Line::from(vec![
                    Span::styled(format!("  {} ", mark), Style::default().fg(color)),
                    Span::styled(format!("{}", name), Style::default().fg(TEXT)),
                    extra,
                ]));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled("  [ ", Style::default().fg(MUTED)),
                Span::styled("Enter", Style::default().fg(CYAN).add_modifier(Modifier::BOLD)),
                Span::styled(" ] — Установить выбранное", Style::default().fg(MUTED)),
                Span::raw("    "),
                Span::styled("[ ", Style::default().fg(MUTED)),
                Span::styled("Esc", Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD)),
                Span::styled(" ] — Пропустить", Style::default().fg(MUTED)),
            ]));
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        OnboardingStep::Done => {
            let lines = vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  ✅ Готово!",
                    Style::default().fg(LIME).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "  Установка запущена. Прогресс виден на Dashboard.",
                    Style::default().fg(TEXT),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "  Чтобы активировать окружение в терминале:",
                    Style::default().fg(TEXT),
                )),
                Line::from(Span::styled(
                    "    eval \"$(fastinit profile env default)\"",
                    Style::default().fg(CYAN),
                )),
                Line::from(""),
                Line::from(""),
                Line::from(vec![
                    Span::styled("  [ ", Style::default().fg(MUTED)),
                    Span::styled("Enter", Style::default().fg(CYAN).add_modifier(Modifier::BOLD)),
                    Span::styled(" ] — Перейти в Dashboard", Style::default().fg(MUTED)),
                ]),
            ];
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
    }
}

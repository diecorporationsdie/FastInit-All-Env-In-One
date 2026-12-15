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
    widgets::{
        Block, Borders, Cell, Clear, Gauge, List, ListItem, Paragraph, Row, Table, Tabs, Wrap,
    },
    Frame, Terminal,
};
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

use fastinit_core::bundle::{create_bundle, BundleOptions};
use fastinit_core::cache::{BlobInfo, Cache, ProgressFn};
use fastinit_core::config::Config;
use fastinit_core::db::Db;
use fastinit_core::group::{Group, GroupRegistry};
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
    Groups,
    Dashboard,
    Toolchains,
    Profiles,
    Cache,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OnboardingStep {
    Welcome,
    ChooseToolchains,
    Done,
}

#[derive(Clone, Copy)]
enum PendingAction {
    Install,
    Cache,
}

#[derive(Clone)]
enum Modal {
    None,
    ConfirmClearCache,
    ConfirmDeleteBlob {
        sha256: String,
        url: String,
        size: i64,
        used_by: Vec<String>,
    },
    BundleResult {
        ok: bool,
        msg: String,
        path: Option<PathBuf>,
        size: u64,
        copied: bool,
    },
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
    group_registry: Arc<GroupRegistry>,
    group_names: Vec<String>,
    groups_selected: usize,
    cache: Arc<Cache>,
    cache_blobs: Vec<BlobInfo>,
    cache_selected: usize,
    installer: Installer,
    db: Arc<Db>,
    should_quit: bool,
    install_rx: Option<mpsc::UnboundedReceiver<InstallMsg>>,
    installing: Option<InstallProgress>,
    install_queue: VecDeque<(String, PendingAction)>,
    bundle_rx: Option<mpsc::UnboundedReceiver<BundleMsg>>,
    bundle_creating: bool,
    modal: Modal,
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
    Progress {
        name: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Done {
        name: String,
        ok: bool,
        msg: String,
        was_install: bool,
    },
}

enum BundleMsg {
    Done {
        ok: bool,
        msg: String,
        path: Option<PathBuf>,
        size: u64,
    },
}

impl App {
    fn new() -> Result<Self> {
        let db_path = paths::db_path()?;
        let db = Arc::new(Db::open(&db_path)?);
        let cache = Arc::new(Cache::new(db.clone())?);
        let registry = Arc::new(RecipeRegistry::load()?);
        let group_registry = Arc::new(GroupRegistry::load()?);
        let installer = Installer::new(cache.clone(), db.clone(), registry.clone());
        let config = Config::load()?;
        let profiles = Profile::list()?;
        let profiles_data = profiles
            .iter()
            .filter_map(|name| Profile::load(name).ok().flatten())
            .collect();
        let recipe_names: Vec<String> = registry.iter().map(|r| r.meta.name.clone()).collect();
        let group_names: Vec<String> = group_registry.names();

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
            screen: Screen::Groups,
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
            group_registry,
            group_names,
            groups_selected: 0,
            cache,
            cache_blobs: Vec::new(),
            cache_selected: 0,
            installer,
            db,
            should_quit: false,
            install_rx: None,
            installing: None,
            install_queue: VecDeque::new(),
            bundle_rx: None,
            bundle_creating: false,
            modal: Modal::None,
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

    fn refresh_cache(&mut self) -> Result<()> {
        self.cache_blobs = self.cache.list_blobs()?;
        if self.cache_selected >= self.cache_blobs.len() {
            self.cache_selected = 0;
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

    fn group_ready(&self, group: &Group) -> (usize, usize) {
        let total = group.toolchains.len();
        let ready = group
            .toolchains
            .iter()
            .filter(|t| self.is_in_system(t))
            .count();
        (ready, total)
    }

    fn spawn_install(&mut self, name: String) {
        self.enqueue_action(name, PendingAction::Install);
    }

    fn spawn_cache(&mut self, name: String) {
        self.enqueue_action(name, PendingAction::Cache);
    }

    fn enqueue_action(&mut self, name: String, action: PendingAction) {
        if self.installing.is_some() {
            if !self.install_queue.iter().any(|(n, _)| n == &name) {
                self.install_queue.push_back((name, action));
            }
            return;
        }
        self.start_action(name, action);
    }

    fn start_action(&mut self, name: String, action: PendingAction) {
        let (tx, rx) = mpsc::unbounded_channel();
        self.install_rx = Some(rx);
        self.installing = Some(InstallProgress {
            name: name.clone(),
            downloaded: 0,
            total: None,
        });
        match action {
            PendingAction::Install => self.push_log(format!("→ Устанавливаем {}", name)),
            PendingAction::Cache => self.push_log(format!("→ Кешируем {}", name)),
        }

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

        let was_install = matches!(action, PendingAction::Install);

        tokio::spawn(async move {
            match action {
                PendingAction::Install => {
                    let result = installer.install(&name, None, Some(progress), false).await;
                    match result {
                        Ok(tc) => {
                            let _ = tx.send(InstallMsg::Done {
                                name: tc.name,
                                ok: true,
                                msg: format!(
                                    "{} установлен ({})",
                                    tc.version,
                                    tc.install_dir.display()
                                ),
                                was_install,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(InstallMsg::Done {
                                name,
                                ok: false,
                                msg: format!("{}", e),
                                was_install,
                            });
                        }
                    }
                }
                PendingAction::Cache => {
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
                                was_install,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(InstallMsg::Done {
                                name,
                                ok: false,
                                msg: format!("{}", e),
                                was_install,
                            });
                        }
                    }
                }
            }
        });
    }

    fn spawn_bundle(&mut self) {
        if self.bundle_creating {
            self.push_log("⏳ Инсталлер уже создаётся...".into());
            return;
        }
        self.bundle_creating = true;
        self.push_log("📦 Создаём инсталлер...".into());
        let (tx, rx) = mpsc::unbounded_channel();
        self.bundle_rx = Some(rx);

        let db = self.db.clone();
        tokio::spawn(async move {
            let opts = BundleOptions::default();
            let result = tokio::task::spawn_blocking(move || create_bundle(&db, opts)).await;
            match result {
                Ok(Ok(report)) => {
                    let fname = report
                        .output_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("bundle")
                        .to_string();
                    let _ = tx.send(BundleMsg::Done {
                        ok: true,
                        msg: format!(
                            "{} · {:.2} MB · {} блобов · {} тулчейнов",
                            fname,
                            report.total_size as f64 / 1_048_576.0,
                            report.blob_count,
                            report.toolchain_count
                        ),
                        path: Some(report.output_path),
                        size: report.total_size,
                    });
                }
                Ok(Err(e)) => {
                    let _ = tx.send(BundleMsg::Done {
                        ok: false,
                        msg: format!("{}", e),
                        path: None,
                        size: 0,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BundleMsg::Done {
                        ok: false,
                        msg: format!("внутренняя ошибка: {}", e),
                        path: None,
                        size: 0,
                    });
                }
            }
        });
    }

    fn spawn_group_smart(&mut self) {
        let Some(group) = self
            .group_names
            .get(self.groups_selected)
            .and_then(|n| self.group_registry.get(n))
            .cloned()
        else {
            return;
        };

        let mut to_install = Vec::new();
        for tool in &group.toolchains {
            if !self.is_in_system(tool) {
                to_install.push(tool.clone());
            }
        }
        if !to_install.is_empty() {
            self.push_log(format!(
                "→ Устанавливаем группу '{}': {} тулчейнов",
                group.display_name,
                to_install.len()
            ));
            for tool in to_install {
                self.spawn_install(tool);
            }
            return;
        }

        let mut to_cache = Vec::new();
        for tool in &group.toolchains {
            if !self.is_cached(tool) {
                to_cache.push(tool.clone());
            }
        }
        if !to_cache.is_empty() {
            self.push_log(format!(
                "💾 Кешируем группу '{}': {} тулчейнов",
                group.display_name,
                to_cache.len()
            ));
            for tool in to_cache {
                self.spawn_cache(tool);
            }
            return;
        }

        self.push_log(format!("✅ Группа '{}' — всё готово", group.display_name));
    }

    fn spawn_group_cache(&mut self) {
        let Some(group) = self
            .group_names
            .get(self.groups_selected)
            .and_then(|n| self.group_registry.get(n))
            .cloned()
        else {
            return;
        };

        let mut to_cache = Vec::new();
        for tool in &group.toolchains {
            if !self.is_cached(tool) {
                to_cache.push(tool.clone());
            }
        }
        if to_cache.is_empty() {
            self.push_log(format!(
                "✅ Группа '{}' — всё уже в кеше",
                group.display_name
            ));
            return;
        }
        self.push_log(format!(
            "💾 Кешируем группу '{}': {} тулчейнов",
            group.display_name,
            to_cache.len()
        ));
        for tool in to_cache {
            self.spawn_cache(tool);
        }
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
                InstallMsg::Progress {
                    name,
                    downloaded,
                    total,
                } => {
                    if let Some(p) = self.installing.as_mut() {
                        if p.name == name {
                            p.downloaded = downloaded;
                            p.total = total;
                        }
                    }
                }
                InstallMsg::Done {
                    name,
                    ok,
                    msg,
                    was_install,
                } => {
                    self.installing = None;
                    self.install_rx = None;
                    if ok {
                        self.push_log(format!("✅ {}: {}", name, msg));
                        if was_install {
                            if let Some(pos) = self.probes.iter().position(|p| p.name == name) {
                                self.probes[pos].status = Status::Ok;
                                self.probes[pos].found_version =
                                    self.probes[pos].recommended_version.clone();
                                self.probes[pos].friendly_hint =
                                    Some("Установлено в fastinit".to_string());
                            }
                        }
                    } else {
                        self.push_log(format!("❌ {}: {}", name, msg));
                    }
                    if let Some((next_name, next_action)) = self.install_queue.pop_front() {
                        self.start_action(next_name, next_action);
                    }
                }
            }
        }
    }

    fn drain_bundle_msgs(&mut self) {
        let mut msgs = Vec::new();
        if let Some(rx) = self.bundle_rx.as_mut() {
            while let Ok(msg) = rx.try_recv() {
                msgs.push(msg);
            }
        }
        for msg in msgs {
            self.bundle_creating = false;
            self.bundle_rx = None;
            match msg {
                BundleMsg::Done {
                    ok,
                    msg,
                    path,
                    size,
                } => {
                    if ok {
                        self.push_log(format!("📦 {}", msg));
                    } else {
                        self.push_log(format!("❌ bundle: {}", msg));
                    }
                    self.modal = Modal::BundleResult {
                        ok,
                        msg,
                        path,
                        size,
                        copied: false,
                    };
                }
            }
        }
    }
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
    app.refresh_cache()?;

    loop {
        terminal.draw(|f| draw(f, &app))?;
        app.drain_install_msgs();
        app.drain_bundle_msgs();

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

    if !matches!(app.modal, Modal::None) {
        return handle_modal_key(app, key).await;
    }

    if let Some(step) = app.onboarding {
        return handle_onboarding_key(app, key, step).await;
    }

    match key.code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Char('1') => {
            app.screen = Screen::Groups;
        }
        KeyCode::Char('2') => app.screen = Screen::Dashboard,
        KeyCode::Char('3') => app.screen = Screen::Toolchains,
        KeyCode::Char('4') => app.screen = Screen::Profiles,
        KeyCode::Char('5') => {
            app.screen = Screen::Cache;
            let _ = app.refresh_cache();
        }
        KeyCode::Char('6') => app.screen = Screen::Settings,
        KeyCode::Tab => {
            app.screen = match app.screen {
                Screen::Groups => Screen::Dashboard,
                Screen::Dashboard => Screen::Toolchains,
                Screen::Toolchains => Screen::Profiles,
                Screen::Profiles => Screen::Cache,
                Screen::Cache => Screen::Settings,
                Screen::Settings => Screen::Groups,
            };
            if app.screen == Screen::Cache {
                let _ = app.refresh_cache();
            }
        }
        KeyCode::BackTab => {
            app.screen = match app.screen {
                Screen::Groups => Screen::Settings,
                Screen::Dashboard => Screen::Groups,
                Screen::Toolchains => Screen::Dashboard,
                Screen::Profiles => Screen::Toolchains,
                Screen::Cache => Screen::Profiles,
                Screen::Settings => Screen::Cache,
            };
            if app.screen == Screen::Cache {
                let _ = app.refresh_cache();
            }
        }
        KeyCode::Down | KeyCode::Char('j') => move_selection(app, 1),
        KeyCode::Up | KeyCode::Char('k') => move_selection(app, -1),
        KeyCode::Char('r') => {
            if app.screen == Screen::Cache {
                let _ = app.refresh_cache();
                app.push_log("Список кеша обновлён.".into());
            } else if !app.refreshing {
                app.push_log("Проверяем систему...".into());
                app.refresh_probes().await?;
                app.push_log("Проверка завершена.".into());
            }
        }
        KeyCode::Enter => handle_enter(app).await?,
        KeyCode::Delete | KeyCode::Char('d') if app.screen == Screen::Cache => {
            if let Some(blob) = app.cache_blobs.get(app.cache_selected).cloned() {
                app.modal = Modal::ConfirmDeleteBlob {
                    sha256: blob.sha256.clone(),
                    url: blob.url.clone(),
                    size: blob.size,
                    used_by: blob.used_by.clone(),
                };
            }
        }
        KeyCode::Char('g') if app.screen == Screen::Cache => match app.cache.gc() {
            Ok(r) => {
                app.push_log(format!(
                    "🧹 GC: удалено {}, освобождено {:.2} MB",
                    r.removed,
                    r.freed_bytes as f64 / 1_048_576.0
                ));
                let _ = app.refresh_cache();
            }
            Err(e) => app.push_log(format!("❌ GC: {}", e)),
        },
        KeyCode::Char('x') if app.screen == Screen::Cache => {
            if !app.cache_blobs.is_empty() {
                app.modal = Modal::ConfirmClearCache;
            }
        }
        KeyCode::Char('b') if app.screen == Screen::Cache => {
            app.spawn_bundle();
        }
        KeyCode::Char('c') if app.screen == Screen::Groups => {
            app.spawn_group_cache();
        }
        _ => {}
    }
    Ok(())
}

async fn handle_modal_key(app: &mut App, key: KeyEvent) -> Result<()> {
    let snapshot = app.modal.clone();
    match snapshot {
        Modal::None => Ok(()),
        Modal::ConfirmClearCache => match key.code {
            KeyCode::Enter => {
                match app.cache.clear_all() {
                    Ok(r) => app.push_log(format!(
                        "🗑️ Кеш очищен: удалено {}, освобождено {:.2} MB",
                        r.removed,
                        r.freed_bytes as f64 / 1_048_576.0
                    )),
                    Err(e) => app.push_log(format!("❌ Очистка: {}", e)),
                }
                let _ = app.refresh_cache();
                app.modal = Modal::None;
                Ok(())
            }
            KeyCode::Esc | KeyCode::Char('q') => {
                app.modal = Modal::None;
                Ok(())
            }
            _ => Ok(()),
        },
        Modal::ConfirmDeleteBlob { sha256, .. } => match key.code {
            KeyCode::Enter => {
                match app.cache.delete_blob(&sha256) {
                    Ok(_) => {
                        let short = if sha256.len() >= 12 {
                            &sha256[..12]
                        } else {
                            &sha256[..]
                        };
                        app.push_log(format!("🗑️ Удалён блоб {}…", short));
                    }
                    Err(e) => app.push_log(format!("❌ Удаление: {}", e)),
                }
                let _ = app.refresh_cache();
                app.modal = Modal::None;
                Ok(())
            }
            KeyCode::Esc | KeyCode::Char('q') => {
                app.modal = Modal::None;
                Ok(())
            }
            _ => Ok(()),
        },
        Modal::BundleResult {
            ok,
            msg,
            path,
            size,
            copied: _,
        } => match key.code {
            KeyCode::Char('c') => {
                let path_str = path.as_ref().map(|p| p.display().to_string());
                if let Some(s) = path_str {
                    match copy_to_clipboard(&s) {
                        Ok(()) => {
                            app.push_log(format!("📋 Скопировано: {}", s));
                            app.modal = Modal::BundleResult {
                                ok,
                                msg,
                                path,
                                size,
                                copied: true,
                            };
                        }
                        Err(e) => {
                            app.push_log(format!("❌ Не удалось скопировать: {}", e));
                        }
                    }
                }
                Ok(())
            }
            KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') => {
                app.modal = Modal::None;
                Ok(())
            }
            _ => Ok(()),
        },
    }
}

fn move_selection(app: &mut App, delta: i32) {
    match app.screen {
        Screen::Groups => {
            if app.group_names.is_empty() {
                return;
            }
            let len = app.group_names.len() as i32;
            let new = (app.groups_selected as i32 + delta).max(0).min(len - 1);
            app.groups_selected = new as usize;
        }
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
        Screen::Cache => {
            if app.cache_blobs.is_empty() {
                return;
            }
            let len = app.cache_blobs.len() as i32;
            let new = (app.cache_selected as i32 + delta).max(0).min(len - 1);
            app.cache_selected = new as usize;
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
        Screen::Groups => {
            app.spawn_group_smart();
        }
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
        Screen::Cache => {
            if let Some(blob) = app.cache_blobs.get(app.cache_selected).cloned() {
                app.modal = Modal::ConfirmDeleteBlob {
                    sha256: blob.sha256.clone(),
                    url: blob.url.clone(),
                    size: blob.size,
                    used_by: blob.used_by.clone(),
                };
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
        Screen::Groups => draw_groups(f, app, chunks[1]),
        Screen::Dashboard => draw_dashboard(f, app, chunks[1]),
        Screen::Profiles => draw_profiles(f, app, chunks[1]),
        Screen::Toolchains => draw_toolchains(f, app, chunks[1]),
        Screen::Cache => draw_cache(f, app, chunks[1]),
        Screen::Settings => draw_settings(f, app, chunks[1]),
    }
    draw_log(f, app, chunks[2]);
    draw_footer(f, app, chunks[3]);

    if !matches!(app.modal, Modal::None) {
        draw_modal(f, app);
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let titles: Vec<Line> = vec![
        Line::from("1 Groups"),
        Line::from("2 Dashboard"),
        Line::from("3 Toolchains"),
        Line::from("4 Profiles"),
        Line::from("5 Cache"),
        Line::from("6 Settings"),
    ];
    let idx = match app.screen {
        Screen::Groups => 0,
        Screen::Dashboard => 1,
        Screen::Toolchains => 2,
        Screen::Profiles => 3,
        Screen::Cache => 4,
        Screen::Settings => 5,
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
                    Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
                ))
                .style(Style::default().bg(PANEL)),
        );
    f.render_widget(tabs, area);
}

fn draw_groups(f: &mut Frame, app: &App, area: Rect) {
    let block = cyber_block("Groups");
    let inner = block.inner(area);
    f.render_widget(block, area);

    if app.group_names.is_empty() {
        f.render_widget(
            Paragraph::new("Групп нет. Создайте через `fastinit group create <name>`.")
                .style(Style::default().fg(MUTED)),
            inner,
        );
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(32), Constraint::Min(40)])
        .split(inner);

    let items: Vec<ListItem> = app
        .group_names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let group = app.group_registry.get(name);
            let (ready, total) = match group {
                Some(g) => app.group_ready(g),
                None => (0, 0),
            };
            let (status, status_color) = if total == 0 {
                ("—".to_string(), MUTED)
            } else if ready == total {
                (format!("✓ {}/{}", ready, total), LIME)
            } else if ready == 0 {
                (format!("  {}/{}", ready, total), MUTED)
            } else {
                (format!("  {}/{}", ready, total), AMBER)
            };
            let style = if i == app.groups_selected {
                Style::default()
                    .bg(BG_HIGHLIGHT)
                    .fg(CYAN)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT)
            };
            let marker = if i == app.groups_selected {
                "▶ "
            } else {
                "  "
            };
            let display = group
                .map(|g| g.display_name.as_str())
                .unwrap_or(name.as_str());
            let src_badge = group
                .and_then(|g| g.source.as_deref())
                .map(|s| if s == "user" { " ★" } else { "" })
                .unwrap_or("");
            ListItem::new(Line::from(vec![
                Span::raw(marker),
                Span::styled(format!("{:18}", display), Style::default().fg(TEXT)),
                Span::styled(src_badge, Style::default().fg(MAGENTA)),
                Span::raw(" "),
                Span::styled(status, Style::default().fg(status_color)),
            ]))
            .style(style)
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(CYAN))
            .title(Span::styled(
                " Группы ",
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(list, chunks[0]);

    let Some(group) = app
        .group_names
        .get(app.groups_selected)
        .and_then(|n| app.group_registry.get(n))
    else {
        f.render_widget(
            Paragraph::new("Выберите группу").style(Style::default().fg(MUTED)),
            chunks[1],
        );
        return;
    };

    let right_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(3),
            Constraint::Length(3),
        ])
        .split(chunks[1]);

    let header_lines = vec![
        Line::from(Span::styled(
            format!("  {}", group.display_name),
            Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!("  {}", group.description),
            Style::default().fg(MUTED),
        )),
    ];
    f.render_widget(
        Paragraph::new(header_lines).wrap(Wrap { trim: false }),
        right_chunks[0],
    );

    let header_row = Row::new(vec!["#", "Имя", "Версия", "Система", "Кеш", "Действие"])
        .style(Style::default().fg(CYAN).add_modifier(Modifier::BOLD));

    let rows: Vec<Row> = group
        .toolchains
        .iter()
        .enumerate()
        .map(|(i, tool_name)| {
            let recipe = app.registry.get(tool_name);
            let ver = recipe
                .and_then(|r| r.latest_version())
                .unwrap_or("?")
                .to_string();
            let probe = app.probes.iter().find(|p| p.name == *tool_name);
            let (sys_icon, sys_color) = match probe.map(|p| p.status) {
                Some(Status::Ok) => ("✅", LIME),
                Some(Status::Outdated) => ("⚠️", AMBER),
                Some(Status::Missing) => ("❌", MAGENTA),
                Some(Status::ProbeFailed) => ("🔍", CYAN),
                None => ("…", MUTED),
            };
            let cached = app.is_cached(tool_name);
            let (cache_icon, cache_color) = if cached {
                ("💾", LIME)
            } else {
                ("—", MUTED)
            };
            let in_sys = app.is_in_system(tool_name);
            let action = if in_sys && cached {
                "✓ готово"
            } else if in_sys {
                "кешировать"
            } else {
                "установить"
            };
            Row::new(vec![
                Cell::from(format!("{}", i + 1)),
                Cell::from(tool_name.clone()),
                Cell::from(ver),
                Cell::from(sys_icon).style(Style::default().fg(sys_color)),
                Cell::from(cache_icon).style(Style::default().fg(cache_color)),
                Cell::from(action),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(3),
        Constraint::Length(22),
        Constraint::Length(10),
        Constraint::Length(8),
        Constraint::Length(5),
        Constraint::Min(12),
    ];
    let table = Table::new(rows, widths).header(header_row);
    f.render_widget(table, right_chunks[1]);

    let hints = vec![
        Line::from(vec![
            Span::styled(
                "  Enter ",
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "— установить всё отсутствующее (или докачать в кеш)",
                Style::default().fg(MUTED),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                "  c ",
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "— закешировать всё, чего нет в кеше",
                Style::default().fg(MUTED),
            ),
        ]),
    ];
    f.render_widget(Paragraph::new(hints), right_chunks[2]);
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
    let outdated = app
        .probes
        .iter()
        .filter(|p| p.status == Status::Outdated)
        .count();
    let missing = app
        .probes
        .iter()
        .filter(|p| p.status == Status::Missing)
        .count();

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
            Span::styled(
                format!("· всего {}", app.probes.len()),
                Style::default().fg(MUTED),
            ),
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
                Style::default()
                    .bg(BG_HIGHLIGHT)
                    .fg(CYAN)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT)
            };
            Row::new(vec![
                Cell::from(if i == app.dashboard_selected {
                    "▶"
                } else {
                    " "
                }),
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
                Style::default()
                    .bg(BG_HIGHLIGHT)
                    .fg(CYAN)
                    .add_modifier(Modifier::BOLD)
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
        text.push(Line::from(Span::styled(
            "Активация:",
            Style::default().fg(MUTED),
        )));
        text.push(Line::from(Span::styled(
            format!("  eval \"$(fastinit profile env {})\"", p.name),
            Style::default().fg(LIME),
        )));
        f.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), chunks[1]);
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
                Style::default()
                    .bg(BG_HIGHLIGHT)
                    .fg(CYAN)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(TEXT)
            };

            Row::new(vec![
                Cell::from(if i == app.toolchains_selected {
                    "▶"
                } else {
                    " "
                }),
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

fn draw_cache(f: &mut Frame, app: &App, area: Rect) {
    let block = cyber_block("Cache");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(3),
            Constraint::Length(2),
        ])
        .split(inner);

    let total_size: i64 = app.cache_blobs.iter().map(|b| b.size).sum();
    let used_count = app
        .cache_blobs
        .iter()
        .filter(|b| !b.used_by.is_empty())
        .count();
    let unused_count = app.cache_blobs.len().saturating_sub(used_count);

    let status_line = Line::from(vec![
        Span::styled("Итого: ", Style::default().fg(MUTED)),
        Span::styled(
            format!("{:.2} MB", total_size as f64 / 1_048_576.0),
            Style::default().fg(CYAN),
        ),
        Span::raw("  ·  "),
        Span::styled(
            format!("{} блобов", app.cache_blobs.len()),
            Style::default().fg(TEXT),
        ),
        Span::raw("  ·  "),
        Span::styled(format!("{} исп.", used_count), Style::default().fg(LIME)),
        Span::raw("  ·  "),
        Span::styled(
            format!("{} не исп.", unused_count),
            Style::default().fg(AMBER),
        ),
        Span::raw("  ·  "),
        Span::styled(
            app.cache.root().display().to_string(),
            Style::default().fg(MUTED),
        ),
    ]);
    f.render_widget(Paragraph::new(status_line), chunks[0]);

    if app.cache_blobs.is_empty() {
        f.render_widget(
            Paragraph::new("Кеш пуст. Установите что-нибудь — появится кеш.")
                .style(Style::default().fg(MUTED)),
            chunks[1],
        );
    } else {
        let header = Row::new(vec!["", "SHA", "URL", "Размер", "Исп."])
            .style(Style::default().fg(CYAN).add_modifier(Modifier::BOLD));

        let rows: Vec<Row> = app
            .cache_blobs
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let short_sha = if b.sha256.len() >= 12 {
                    format!("{}…", &b.sha256[..12])
                } else {
                    b.sha256.clone()
                };
                let short_url = short_url_name(&b.url);
                let (used_icon, used_color) = if b.used_by.is_empty() {
                    ("—", MUTED)
                } else {
                    ("✓", LIME)
                };
                let style = if i == app.cache_selected {
                    Style::default()
                        .bg(BG_HIGHLIGHT)
                        .fg(CYAN)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(TEXT)
                };
                Row::new(vec![
                    Cell::from(if i == app.cache_selected { "▶" } else { " " }),
                    Cell::from(short_sha).style(Style::default().fg(CYAN)),
                    Cell::from(short_url),
                    Cell::from(format!("{:.2} MB", b.size as f64 / 1_048_576.0)),
                    Cell::from(used_icon).style(Style::default().fg(used_color)),
                ])
                .style(style)
            })
            .collect();

        let widths = [
            Constraint::Length(2),
            Constraint::Length(16),
            Constraint::Min(30),
            Constraint::Length(12),
            Constraint::Length(4),
        ];
        let table = Table::new(rows, widths).header(header);
        f.render_widget(table, chunks[1]);
    }

    let hints = Line::from(vec![
        Span::styled(" Enter/Del ", Style::default().fg(CYAN)),
        Span::raw("удалить · "),
        Span::styled("g ", Style::default().fg(CYAN)),
        Span::raw("GC (только неиспользуемые) · "),
        Span::styled("x ", Style::default().fg(CYAN)),
        Span::raw("очистить всё · "),
        Span::styled("b ", Style::default().fg(CYAN)),
        Span::raw("создать инсталлер · "),
        Span::styled("r ", Style::default().fg(CYAN)),
        Span::raw("обновить"),
    ]);
    f.render_widget(
        Paragraph::new(hints).style(Style::default().fg(MUTED)),
        chunks[2],
    );
}

fn short_url_name(url: &str) -> String {
    let name = url.rsplit('/').next().unwrap_or(url);
    if name.len() > 45 {
        format!("{}…", &name[..42])
    } else {
        name.to_string()
    }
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
            if app.config.ui.animations {
                "вкл"
            } else {
                "выкл"
            }
        )),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, item)| {
        let style = if i == app.settings_selected {
            Style::default()
                .bg(BG_HIGHLIGHT)
                .fg(CYAN)
                .add_modifier(Modifier::BOLD)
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
            } else if s.starts_with("→")
                || s.starts_with("💾")
                || s.starts_with("📦")
                || s.starts_with("🧹")
            {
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
    if let Some(p) = &app.installing {
        let pct = p
            .total
            .map(|t| {
                if t > 0 {
                    (p.downloaded as f64 / t as f64 * 100.0) as u16
                } else {
                    0
                }
            })
            .unwrap_or(0);
        let text = format!(
            "⏳ {} · {}% · {:.1} MB{}",
            p.name,
            pct,
            p.downloaded as f64 / 1_048_576.0,
            if app.install_queue.is_empty() {
                String::new()
            } else {
                format!("  (+{} в очереди)", app.install_queue.len())
            }
        );
        let gauge = Gauge::default()
            .gauge_style(Style::default().fg(CYAN).bg(PANEL))
            .percent(pct.min(100))
            .label(text);
        f.render_widget(gauge, area);
        return;
    }

    if app.bundle_creating {
        let line = Line::from(Span::styled(
            "📦 Создаём инсталлер... (может занять несколько секунд)",
            Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
        ));
        f.render_widget(Paragraph::new(line), area);
        return;
    }

    let line = Line::from(vec![
        Span::styled(" Tab ", Style::default().fg(CYAN)),
        Span::raw("раздел · "),
        Span::styled("↑↓ ", Style::default().fg(CYAN)),
        Span::raw("навигация · "),
        Span::styled("Enter ", Style::default().fg(CYAN)),
        Span::raw("действие · "),
        Span::styled("r ", Style::default().fg(CYAN)),
        Span::raw("обновить · "),
        Span::styled("q ", Style::default().fg(CYAN)),
        Span::raw("выход"),
    ]);
    f.render_widget(Paragraph::new(line).style(Style::default().fg(MUTED)), area);
}

fn draw_modal(f: &mut Frame, app: &App) {
    let area = match &app.modal {
        Modal::BundleResult { .. } => centered_rect(72, 78, f.area()),
        _ => centered_rect(65, 45, f.area()),
    };
    f.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MAGENTA))
        .style(Style::default().bg(PANEL).fg(TEXT));

    match &app.modal {
        Modal::None => {}
        Modal::ConfirmClearCache => {
            let total_size: i64 = app.cache_blobs.iter().map(|b| b.size).sum();
            let lines = vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  Удалить ВЕСЬ кеш?",
                    Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(format!("  Блобов:      {}", app.cache_blobs.len())),
                Line::from(format!(
                    "  Освободится: {:.2} MB",
                    total_size as f64 / 1_048_576.0
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "  Тулчейны останутся на месте, но при",
                    Style::default().fg(MUTED),
                )),
                Line::from(Span::styled(
                    "  переустановке понадобится интернет.",
                    Style::default().fg(MUTED),
                )),
                Line::from(""),
                Line::from(vec![
                    Span::styled("  [ ", Style::default().fg(MUTED)),
                    Span::styled(
                        "Enter",
                        Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" ] Очистить   ", Style::default().fg(MUTED)),
                    Span::styled("[ ", Style::default().fg(MUTED)),
                    Span::styled(
                        "Esc",
                        Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" ] Отмена", Style::default().fg(MUTED)),
                ]),
            ];
            let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
                block.title(Span::styled(
                    " Очистка кеша ",
                    Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
                )),
            );
            f.render_widget(p, area);
        }
        Modal::ConfirmDeleteBlob {
            sha256,
            url,
            size,
            used_by,
        } => {
            let short_sha = if sha256.len() >= 16 {
                format!("{}…", &sha256[..16])
            } else {
                sha256.clone()
            };
            let mut lines = vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  Удалить блоб?",
                    Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(format!("  SHA:    {}", short_sha)),
                Line::from(format!("  URL:    {}", short_url_name(url))),
                Line::from(format!("  Размер: {:.2} MB", *size as f64 / 1_048_576.0)),
            ];
            if !used_by.is_empty() {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    format!("  ⚠ Используется: {}", used_by.join(", ")),
                    Style::default().fg(AMBER),
                )));
                lines.push(Line::from(Span::styled(
                    "  При переустановке понадобится интернет.",
                    Style::default().fg(MUTED),
                )));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled("  [ ", Style::default().fg(MUTED)),
                Span::styled(
                    "Enter",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" ] Удалить   ", Style::default().fg(MUTED)),
                Span::styled("[ ", Style::default().fg(MUTED)),
                Span::styled(
                    "Esc",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" ] Отмена", Style::default().fg(MUTED)),
            ]));
            let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
                block.title(Span::styled(
                    " Удаление блоба ",
                    Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
                )),
            );
            f.render_widget(p, area);
        }
        Modal::BundleResult {
            ok,
            msg,
            path,
            size,
            copied,
        } => {
            let mut lines = vec![
                Line::from(""),
                if *ok {
                    Line::from(Span::styled(
                        "  ✅ Инсталлер создан",
                        Style::default().fg(LIME).add_modifier(Modifier::BOLD),
                    ))
                } else {
                    Line::from(Span::styled(
                        "  ❌ Ошибка",
                        Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
                    ))
                },
                Line::from(""),
                Line::from(format!("  {}", msg)),
            ];

            if let Some(p) = path {
                let filename = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("bundle");

                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    "  ── Файл ─────────────────────────────────────",
                    Style::default().fg(MUTED),
                )));
                lines.push(Line::from(vec![
                    Span::styled("  Имя:    ", Style::default().fg(MUTED)),
                    Span::styled(
                        filename,
                        Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                    ),
                ]));
                lines.push(Line::from(Span::styled(
                    "  Путь:",
                    Style::default().fg(MUTED),
                )));
                lines.push(Line::from(Span::styled(
                    format!("  {}", p.display()),
                    Style::default().fg(CYAN),
                )));
                lines.push(Line::from(""));
                lines.push(Line::from(vec![
                    Span::styled("  Размер: ", Style::default().fg(MUTED)),
                    Span::styled(
                        format!("{:.2} MB", *size as f64 / 1_048_576.0),
                        Style::default().fg(TEXT),
                    ),
                ]));
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    "  ── Перенос на другую машину ─────────────────",
                    Style::default().fg(MUTED),
                )));
                if filename.ends_with(".zip") {
                    lines.push(Line::from(Span::styled(
                        "    Expand-Archive <файл> -DestinationPath fastinit-bundle",
                        Style::default().fg(MUTED),
                    )));
                    lines.push(Line::from(Span::styled(
                        "    cd fastinit-bundle ; .\\install.ps1",
                        Style::default().fg(MUTED),
                    )));
                } else {
                    lines.push(Line::from(Span::styled(
                        format!("    tar xzf {}", filename),
                        Style::default().fg(MUTED),
                    )));
                    lines.push(Line::from(Span::styled(
                        "    sh install.sh",
                        Style::default().fg(MUTED),
                    )));
                }
            }

            lines.push(Line::from(""));

            if *copied {
                lines.push(Line::from(Span::styled(
                    "  ✓ Путь скопирован в буфер обмена",
                    Style::default().fg(LIME).add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(""));
            }

            let mut actions: Vec<Span> = vec![Span::styled("  [ ", Style::default().fg(MUTED))];
            if path.is_some() && !*copied {
                actions.push(Span::styled(
                    "c",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                ));
                actions.push(Span::styled(
                    " ] Скопировать путь   ",
                    Style::default().fg(MUTED),
                ));
                actions.push(Span::styled("  [ ", Style::default().fg(MUTED)));
            }
            actions.push(Span::styled(
                "Enter",
                Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
            ));
            actions.push(Span::styled(" ] Закрыть", Style::default().fg(MUTED)));
            lines.push(Line::from(actions));

            let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
                block.title(Span::styled(
                    " Инсталлер ",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                )),
            );
            f.render_widget(p, area);
        }
    }
}

fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("не удалось открыть буфер обмена: {}", e))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("не удалось записать в буфер: {}", e))?;
    Ok(())
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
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
                Line::from(Span::styled(
                    "  ✓ Всё ставится в свою папку",
                    Style::default().fg(LIME),
                )),
                Line::from(Span::styled(
                    "  ✓ Система не трогается",
                    Style::default().fg(LIME),
                )),
                Line::from(Span::styled(
                    "  ✓ Никаких прав администратора",
                    Style::default().fg(LIME),
                )),
                Line::from(""),
                Line::from(""),
                Line::from(vec![
                    Span::styled("  [ ", Style::default().fg(MUTED)),
                    Span::styled(
                        "Enter",
                        Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" ] — Начать", Style::default().fg(MUTED)),
                    Span::raw("    "),
                    Span::styled("[ ", Style::default().fg(MUTED)),
                    Span::styled(
                        "Esc",
                        Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
                    ),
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
                Span::styled(
                    "Enter",
                    Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" ] — Установить выбранное", Style::default().fg(MUTED)),
                Span::raw("    "),
                Span::styled("[ ", Style::default().fg(MUTED)),
                Span::styled(
                    "Esc",
                    Style::default().fg(MAGENTA).add_modifier(Modifier::BOLD),
                ),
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
                    "  Установка запущена. Прогресс виден на Groups.",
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
                    Span::styled(
                        "Enter",
                        Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" ] — Перейти в Groups", Style::default().fg(MUTED)),
                ]),
            ];
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
    }
}

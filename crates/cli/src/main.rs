use anyhow::{anyhow, Result};
use clap::{CommandFactory, Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;

use fastinit_core::add::{add_from_url, delete_user_recipe, user_recipe_path, AddOptions};
use fastinit_core::bundle::{create_bundle, BundleFormat, BundleOptions};
use fastinit_core::cache::{Cache, ProgressFn};
use fastinit_core::config::Config;
use fastinit_core::db::Db;
use fastinit_core::env_detect::{detect, Environment};
use fastinit_core::group::{delete_user_group, save_user_group, Group, GroupRegistry};
use fastinit_core::installer::Installer;
use fastinit_core::paths;
use fastinit_core::probe::{probe_recipe, Status};
use fastinit_core::profile::Profile;
use fastinit_core::recipe::{current_platform, RecipeRegistry};
use fastinit_core::shell::{render_env_script, Shell};

#[derive(Parser)]
#[command(
    name = "fastinit",
    version = fastinit_core::VERSION,
    about = "fastinit — окружение за один запуск"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Принудительно выбрать UI: auto | tui | plain | gui
    #[arg(long, global = true, default_value = "auto")]
    ui: String,

    /// Пропустить онбординг
    #[arg(long, global = true)]
    no_onboarding: bool,
}

#[derive(Subcommand)]
enum Commands {
    Fasty,
    Check {
        #[arg(long)]
        json: bool,
    },
    Install {
        names: Vec<String>,
        #[arg(long)]
        skip_verify: bool,
    },
    List {
        #[arg(long)]
        json: bool,
    },
    Uninstall { name: String, version: String },
    Cache {
        #[command(subcommand)]
        sub: CacheCmd,
    },
    Recipes {
        #[command(subcommand)]
        sub: RecipesCmd,
    },
    Add {
        spec: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        version: Option<String>,
    },
    Profile {
        #[command(subcommand)]
        sub: ProfileCmd,
    },
    Group {
        #[command(subcommand)]
        sub: GroupCmd,
    },
    Bundle {
        #[command(subcommand)]
        sub: BundleCmd,
    },
    Info,
}

#[derive(Subcommand)]
enum CacheCmd {
    Stats,
    Gc,
}

#[derive(Subcommand)]
enum RecipesCmd {
    List,
    Show { name: String },
    Edit { name: String },
    Remove { name: String },
}

#[derive(Subcommand)]
enum ProfileCmd {
    Create { name: String },
    Delete { name: String },
    Rename { old: String, new: String },
    List,
    Show { name: String },
    Add { profile: String, tool: String },
    Remove { profile: String, tool: String },
    SetEnv { profile: String, key: String, value: String },
    UnsetEnv { profile: String, key: String },
    Env {
        name: String,
        #[arg(long)]
        shell: Option<String>,
    },
    Use { name: String },
}

#[derive(Subcommand)]
enum GroupCmd {
    List,
    Show { name: String },
    Create { name: String },
    Add { group: String, tool: String },
    Remove { group: String, tool: String },
    Delete { name: String },
    Install {
        name: String,
        #[arg(long)]
        skip_verify: bool,
    },
    Cache { name: String },
    Check { name: String },
}

#[derive(Subcommand)]
enum BundleCmd {
    /// Создать переносной инсталлер (bundle)
    Create {
        /// Путь к выходному файлу (по умолчанию ~/.fastinit/bundles/)
        #[arg(long, short)]
        output: Option<PathBuf>,
        /// Не включать неиспользуемые блобы
        #[arg(long)]
        exclude_unused: bool,
        /// Не включать установленные тулчейны
        #[arg(long)]
        exclude_toolchains: bool,
        /// Не включать бинарник fastinit
        #[arg(long)]
        exclude_binary: bool,
    },
    /// Список существующих bundles
    List,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Двойной клик по exe запускает процесс в новом консольном окне, и при
    // любой ошибке оно закрывается мгновенно — пользователь видит только
    // мелькнувшую «прогрузку». Запоминаем, что консоль наша собственная.
    let launched_by_double_click = is_double_click_launch();

    let env_filter = std::env::var("FASTINIT_LOG")
        .ok()
        .and_then(|s| tracing_subscriber::EnvFilter::try_new(&s).ok())
        .unwrap_or_else(|| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_target(false)
        .init();

    let cli = Cli::parse();

    if cli.no_onboarding {
        if let Ok(mut cfg) = Config::load() {
            cfg.onboarding_done = true;
            let _ = cfg.save();
        }
    }

    let result = run(cli).await;

    if let Err(err) = &result {
        if launched_by_double_click {
            // Окно закрылось бы вместе с текстом ошибки, поэтому держим его
            // открытым и дублируем ошибку в файл журнала.
            let _ = report_startup_failure(err);
        }
    }

    result
}

async fn run(cli: Cli) -> Result<()> {
    if cli.command.is_none() {
        return dispatch_ui(&cli.ui).await;
    }

    let db_path = paths::db_path()?;
    let db = Arc::new(Db::open(&db_path)?);
    let cache = Arc::new(Cache::new(db.clone())?);
    let registry = Arc::new(RecipeRegistry::load()?);
    let installer = Installer::new(cache.clone(), db.clone(), registry.clone());

    match cli.command.unwrap() {
        Commands::Fasty => dispatch_ui(&cli.ui).await,
        Commands::Check { json } => cmd_check(registry, json).await,
        Commands::Install { names, skip_verify } => {
            cmd_install(installer, registry, names, skip_verify).await
        }
        Commands::List { json } => cmd_list(db, json),
        Commands::Uninstall { name, version } => {
            cmd_uninstall(installer, &name, &version).await
        }
        Commands::Cache { sub } => cmd_cache(sub, cache),
        Commands::Recipes { sub } => cmd_recipes(sub, registry),
        Commands::Add { spec, name, url, version } => {
            cmd_add(cache, spec, name, url, version).await
        }
        Commands::Profile { sub } => cmd_profile(sub, registry),
        Commands::Group { sub } => cmd_group(sub, cache, registry, installer).await,
        Commands::Bundle { sub } => cmd_bundle(sub, db).await,
        Commands::Info => cmd_info(),
    }
}

/// Запущен ли процесс двойным кликом по exe, а не из существующего терминала.
///
/// При двойном клике Explorer создаёт процессу собственную консоль, в которой
/// он один. Если запуск идёт из терминала, консоль унаследована, и в списке
/// процессов консоли есть ещё хотя бы один.
#[cfg(windows)]
fn is_double_click_launch() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
    }

    let mut list = [0u32; 8];
    let count = unsafe { GetConsoleProcessList(list.as_mut_ptr(), list.len() as u32) };
    // 0 — нет консоли вовсе (запуск с detached-потоком), не наш случай.
    count == 1
}

#[cfg(not(windows))]
fn is_double_click_launch() -> bool {
    false
}

/// Печатает ошибку запуска и ждёт нажатия клавиши, чтобы окно не закрылось.
fn report_startup_failure(err: &anyhow::Error) -> Result<()> {
    let text = format!("{err:#}");
    eprintln!();
    eprintln!("fastinit не смог запуститься:");
    eprintln!();
    for line in text.lines() {
        eprintln!("  {line}");
    }
    eprintln!();

    // Журнал рядом с базой: если каталог недоступен на запись, пробуем
    // пользовательский профиль, а потом временный каталог.
    let entry = format!("{}\n{text}\n\n", chrono_like_timestamp());
    for path in log_candidates() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            if file.write_all(entry.as_bytes()).is_ok() {
                eprintln!("Подробности записаны в {}", path.display());
                break;
            }
        }
    }

    eprintln!("Нажмите Enter, чтобы закрыть окно...");
    let mut buf = String::new();
    let _ = std::io::stdin().read_line(&mut buf);
    Ok(())
}

/// Куда попытаться записать журнал ошибок запуска.
fn log_candidates() -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    if let Ok(home) = fastinit_core::paths::fastinit_home() {
        paths.push(home.join("fastinit.log"));
    }
    if let Ok(home) = fastinit_core::paths::home_dir() {
        paths.push(home.join(".fastinit.log"));
    }
    paths.push(std::env::temp_dir().join("fastinit.log"));
    paths
}

/// Отметка времени без внешних зависимостей: `YYYY-MM-DD HH:MM:SS UTC`.
fn chrono_like_timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let days = secs / 86_400;
    let time_of_day = secs % 86_400;

    // Гражданская дата из числа дней от эпохи (алгоритм Хиннанта).
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!(
        "{year:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",
        time_of_day / 3600,
        (time_of_day % 3600) / 60,
        time_of_day % 60
    )
}

async fn dispatch_ui(ui_flag: &str) -> Result<()> {
    let env = match ui_flag {
        "tui" => Environment::TerminalTui,
        "plain" => Environment::Ci,
        "gui" => Environment::DesktopGui,
        _ => detect(),
    };

    match env {
        Environment::DesktopGui | Environment::TerminalTui => fastinit_tui::run().await,
        Environment::Ci | Environment::Server => {
            Cli::command().print_help()?;
            println!();
            println!("Доступные команды: check, install, list, uninstall, add, profile, group, bundle, cache, recipes, info");
            Ok(())
        }
    }
}

fn cmd_info() -> Result<()> {
    let env = detect();
    let env_str = match env {
        Environment::DesktopGui => "DesktopGui",
        Environment::TerminalTui => "TerminalTui",
        Environment::Ci => "Ci",
        Environment::Server => "Server",
    };
    println!("Среда:         {}", env_str);
    println!("Версия:        {}", fastinit_core::VERSION);
    println!("Платформа:     {}", current_platform());
    println!(
        "OS/ARCH:       {}/{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("FASTINIT_HOME: {}", paths::fastinit_home()?.display());
    println!("Shell:         {}", Shell::detect().name());
    if let Ok(cfg) = Config::load() {
        println!("Профиль:       {}", cfg.default_profile);
        println!(
            "Onboarding:    {}",
            if cfg.onboarding_done {
                "пройден"
            } else {
                "не пройден"
            }
        );
    }
    Ok(())
}

async fn cmd_check(registry: Arc<RecipeRegistry>, json: bool) -> Result<()> {
    let mut results = Vec::new();
    for recipe in registry.iter_for_current_platform() {
        results.push(probe_recipe(recipe).await);
    }
    let missing = results.iter().any(|r| r.status == Status::Missing);
    if json {
        println!("{}", serde_json::to_string_pretty(&results)?);
    } else {
        for r in &results {
            let icon = match r.status {
                Status::Ok => "✅",
                Status::Outdated => "⚠️",
                Status::Missing => "❌",
                Status::ProbeFailed => "🔍",
            };
            let ver = r.found_version.as_deref().unwrap_or("—");
            let rec = r.recommended_version.as_deref().unwrap_or("—");
            println!("{} {:22} {}  (рекомендуем {})", icon, r.name, ver, rec);
        }
    }
    if missing {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }
    Ok(())
}

async fn cmd_install(
    installer: Installer,
    registry: Arc<RecipeRegistry>,
    specs: Vec<String>,
    skip_verify: bool,
) -> Result<()> {
    let to_install: Vec<(String, Option<String>)> = if specs.is_empty() {
        let mut out = Vec::new();
        for recipe in registry.iter_for_current_platform() {
            let res = probe_recipe(recipe).await;
            if res.status == Status::Missing {
                out.push((recipe.meta.name.clone(), None));
            }
        }
        out
    } else {
        specs
            .into_iter()
            .map(|s| match s.split_once('@') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (s, None),
            })
            .collect()
    };

    if to_install.is_empty() {
        println!("✅ Всё уже установлено.");
        return Ok(());
    }

    let progress: ProgressFn = Arc::new(|downloaded, total| match total {
        Some(t) if t > 0 => {
            let pct = (downloaded as f64 / t as f64 * 100.0) as u32;
            eprint!(
                "\r  скачивание... {}%  ({:.1} MB / {:.1} MB)   ",
                pct,
                downloaded as f64 / 1_048_576.0,
                t as f64 / 1_048_576.0,
            );
        }
        _ => {
            eprint!(
                "\r  скачивание... {:.1} MB   ",
                downloaded as f64 / 1_048_576.0,
            );
        }
    });

    let mut failed = 0;
    for (name, version) in to_install {
        println!("\n→ Устанавливаем {}", name);
        match installer
            .install(&name, version.as_deref(), Some(progress.clone()), skip_verify)
            .await
        {
            Ok(tc) => {
                eprintln!();
                println!(
                    "✅ {} {} установлен в {}",
                    tc.name,
                    tc.version,
                    tc.install_dir.display()
                );
                if tc.blob_sha256.len() == 64 {
                    println!("   sha256: {}", tc.blob_sha256);
                }
            }
            Err(e) => {
                eprintln!();
                eprintln!("❌ Не удалось установить {}: {}", name, e);
                failed += 1;
            }
        }
    }
    if failed > 0 {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }
    Ok(())
}

fn cmd_list(db: Arc<Db>, json: bool) -> Result<()> {
    let rows = db.list_toolchains()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else if rows.is_empty() {
        println!("Пока ничего не установлено. Запустите `fastinit install`.");
    } else {
        for r in rows {
            let p = paths::toolchains_dir()
                .ok()
                .map(|d| d.join(&r.name).join(&r.version))
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| r.install_path.clone());
            println!("{} {} — {}", r.name, r.version, p);
        }
    }
    Ok(())
}

async fn cmd_uninstall(installer: Installer, name: &str, version: &str) -> Result<()> {
    if installer.uninstall(name, version).await? {
        println!("Удалён {} {}", name, version);
    } else {
        println!("Не найдено: {} {}", name, version);
    }
    Ok(())
}

fn cmd_cache(sub: CacheCmd, cache: Arc<Cache>) -> Result<()> {
    match sub {
        CacheCmd::Stats => {
            let blobs = cache.list_blobs()?;
            let total: i64 = blobs.iter().map(|b| b.size).sum();
            let used = blobs.iter().filter(|b| !b.used_by.is_empty()).count();
            println!("Файлов в кеше: {}", blobs.len());
            println!("Используются:  {}", used);
            println!(
                "Не используются: {}",
                blobs.len().saturating_sub(used)
            );
            println!("Размер:        {:.2} MB", total as f64 / 1_048_576.0);
            println!("Директория:    {}", cache.root().display());
        }
        CacheCmd::Gc => {
            let report = cache.gc()?;
            println!(
                "Удалено {} файлов, освобождено {:.2} MB",
                report.removed,
                report.freed_bytes as f64 / 1_048_576.0
            );
        }
    }
    Ok(())
}

fn cmd_recipes(sub: RecipesCmd, registry: Arc<RecipeRegistry>) -> Result<()> {
    match sub {
        RecipesCmd::List => {
            for name in registry.names() {
                let r = registry.get(&name).unwrap();
                let src = r
                    .meta
                    .source
                    .clone()
                    .unwrap_or_else(|| "builtin".to_string());
                let plat = if r.has_platform(current_platform()) {
                    "✓"
                } else {
                    "—"
                };
                println!("{} [{}] {}", plat, src, name);
            }
        }
        RecipesCmd::Show { name } => {
            let raw = registry
                .get_raw(&name)
                .ok_or_else(|| anyhow!("Рецепт '{}' не найден", name))?;
            println!("{}", raw);
        }
        RecipesCmd::Edit { name } => {
            let path = user_recipe_path(&name)?;
            if !path.exists() {
                return Err(anyhow!(
                    "Пользовательский рецепт '{}' не найден. Встроенные рецепты не редактируются.",
                    name
                ));
            }
            let editor = std::env::var("EDITOR")
                .or_else(|_| std::env::var("VISUAL"))
                .unwrap_or_else(|_| "nano".to_string());
            let status = std::process::Command::new(&editor).arg(&path).status()?;
            if !status.success() {
                return Err(anyhow!("Редактор {} завершился с ошибкой", editor));
            }
            println!("Рецепт '{}' обновлён: {}", name, path.display());
        }
        RecipesCmd::Remove { name } => {
            if delete_user_recipe(&name)? {
                println!("Рецепт '{}' удалён", name);
            } else {
                println!(
                    "Пользовательский рецепт '{}' не найден (встроенные не удаляются)",
                    name
                );
            }
        }
    }
    Ok(())
}

async fn cmd_add(
    cache: Arc<Cache>,
    spec: Option<String>,
    name: Option<String>,
    url: Option<String>,
    version: Option<String>,
) -> Result<()> {
    let (n, u) = match (spec, name, url) {
        (Some(s), None, None) => {
            let Some((a, b)) = s.split_once('=') else {
                return Err(anyhow!("Формат: name=url или --name X --url Y"));
            };
            (a.to_string(), b.to_string())
        }
        (None, Some(n), Some(u)) => (n, u),
        _ => return Err(anyhow!("Укажите name=url или --name X --url Y")),
    };

    println!("→ Добавляем {} из {}", n, u);
    if u.contains("github.com/")
        && !u.contains("/releases/")
        && !u.ends_with(".zip")
        && !u.ends_with(".tar.gz")
        && !u.ends_with(".tar.xz")
    {
        println!("   GitHub-репозиторий: ищем latest release...");
    }

    let progress: ProgressFn = Arc::new(|downloaded, total| match total {
        Some(t) if t > 0 => {
            let pct = (downloaded as f64 / t as f64 * 100.0) as u32;
            eprint!(
                "\r   скачивание... {}%  ({:.1} MB / {:.1} MB)   ",
                pct,
                downloaded as f64 / 1_048_576.0,
                t as f64 / 1_048_576.0,
            );
        }
        _ => {
            eprint!(
                "\r   скачивание... {:.1} MB   ",
                downloaded as f64 / 1_048_576.0,
            );
        }
    });

    let outcome = add_from_url(
        AddOptions {
            name: n,
            url: u,
            version,
        },
        &cache,
        Some(progress),
    )
    .await?;

    eprintln!();
    println!("✅ Рецепт '{}' добавлен", outcome.recipe_name);
    println!("   Версия:     {}", outcome.version);
    println!("   URL:        {}", outcome.asset_url);
    println!("   SHA-256:    {}", outcome.sha256);
    println!(
        "   Размер:     {:.2} MB",
        outcome.downloaded_size as f64 / 1_048_576.0
    );
    if let Some(sr) = &outcome.strip_root {
        if !sr.is_empty() {
            println!("   strip_root: {}", sr);
        }
    }
    println!("   Файл:       {}", outcome.recipe_path.display());
    if outcome.from_cache {
        println!("   (взято из кеша — без скачивания)");
    }
    println!();
    println!("Установить: fastinit install {}", outcome.recipe_name);
    Ok(())
}

fn cmd_profile(sub: ProfileCmd, registry: Arc<RecipeRegistry>) -> Result<()> {
    match sub {
        ProfileCmd::Create { name } => {
            Profile::create(&name)?;
            println!("✅ Профиль '{}' создан", name);
            println!();
            println!("Добавить тулчейн:");
            println!("    fastinit profile add {} python", name);
        }
        ProfileCmd::Delete { name } => {
            if Profile::delete_and_fix_config(&name)? {
                println!("✅ Профиль '{}' удалён", name);
            } else {
                println!("Профиль '{}' не найден", name);
            }
        }
        ProfileCmd::Rename { old, new } => {
            Profile::rename_and_fix_config(&old, &new)?;
            println!("✅ Профиль '{}' переименован в '{}'", old, new);
        }
        ProfileCmd::List => {
            let list = Profile::list()?;
            if list.is_empty() {
                println!("Профилей нет. Создайте: fastinit profile create default");
            } else {
                let active = Config::load().map(|c| c.default_profile).unwrap_or_default();
                for name in list {
                    if name == active {
                        println!("* {}", name);
                    } else {
                        println!("  {}", name);
                    }
                }
            }
        }
        ProfileCmd::Show { name } => {
            let Some(p) = Profile::load(&name)? else {
                return Err(anyhow!("Профиль '{}' не найден", name));
            };
            println!("Профиль: {}", p.name);
            if Config::load().map(|c| c.default_profile).unwrap_or_default() == p.name {
                println!("Активный: да");
            }
            println!("Тулчейны:");
            if p.toolchains.is_empty() {
                println!("  (пусто)");
            } else {
                for tc in &p.toolchains {
                    println!("  · {} {}", tc.name, tc.version);
                }
            }
            if !p.env.is_empty() {
                println!("Env:");
                for (k, v) in &p.env {
                    println!("  {}={}", k, v);
                }
            }
        }
        ProfileCmd::Add { profile, tool } => {
            cmd_profile_add(&profile, tool, &registry)?;
        }
        ProfileCmd::Remove { profile, tool } => {
            let Some(mut p) = Profile::load(&profile)? else {
                return Err(anyhow!("Профиль '{}' не найден", profile));
            };
            if p.remove_toolchain(&tool) {
                p.save()?;
                println!("✅ {} удалён из профиля '{}'", tool, profile);
            } else {
                println!("Тулчейн '{}' не найден в профиле '{}'", tool, profile);
            }
        }
        ProfileCmd::SetEnv { profile, key, value } => {
            let Some(mut p) = Profile::load(&profile)? else {
                return Err(anyhow!("Профиль '{}' не найден", profile));
            };
            p.set_env(&key, &value)?;
            p.save()?;
            println!("✅ {}={} добавлено в профиль '{}'", key, value, profile);
        }
        ProfileCmd::UnsetEnv { profile, key } => {
            let Some(mut p) = Profile::load(&profile)? else {
                return Err(anyhow!("Профиль '{}' не найден", profile));
            };
            if p.unset_env(&key) {
                p.save()?;
                println!("✅ {} удалено из профиля '{}'", key, profile);
            } else {
                println!("Переменная '{}' не найдена в профиле '{}'", key, profile);
            }
        }
        ProfileCmd::Env { name, shell } => {
            let Some(p) = Profile::load(&name)? else {
                return Err(anyhow!("Профиль '{}' не найден", name));
            };
            let sh = match shell {
                Some(s) => Shell::parse(&s).ok_or_else(|| {
                    anyhow!(
                        "Неизвестный shell: '{}'. Доступно: bash, zsh, fish, powershell, cmd",
                        s
                    )
                })?,
                None => Shell::detect(),
            };
            println!("{}", render_env_script(&p, sh, Some(&registry)));
        }
        ProfileCmd::Use { name } => {
            Profile::set_default(&name)?;
            println!("Активный профиль: {}", name);
            println!();
            println!("Чтобы применить в текущей сессии, выполните:");
            println!(
                "    {}",
                fastinit_core::shell::activation_hint(&name, Shell::detect())
            );
        }
    }
    Ok(())
}

fn cmd_profile_add(
    profile_name: &str,
    tool_spec: String,
    registry: &RecipeRegistry,
) -> Result<()> {
    Profile::validate_name(profile_name)?;
    let (tool, requested) = match tool_spec.split_once('@') {
        Some((t, v)) => (t.to_string(), Some(v.to_string())),
        None => (tool_spec.clone(), None),
    };

    let recipe = registry.get(&tool).ok_or_else(|| {
        anyhow!(
            "Рецепт '{}' не найден. Добавьте его через `fastinit add`.",
            tool
        )
    })?;
    let version = match requested.as_deref() {
        None | Some("latest") => recipe
            .latest_version()
            .map(|s| s.to_string())
            .ok_or_else(|| anyhow!("В рецепте '{}' не указано ни одной версии", tool))?,
        Some(v) => {
            if recipe.version(v).is_none() {
                let available: Vec<&str> = recipe.versions.keys().map(|s| s.as_str()).collect();
                return Err(anyhow!(
                    "Версия '{}' для '{}' не найдена. Доступно: {}",
                    v,
                    tool,
                    available.join(", ")
                ));
            }
            v.to_string()
        }
    };

    let mut profile = match Profile::load(profile_name)? {
        Some(p) => p,
        None => Profile::create_empty(profile_name)?,
    };

    profile.add_toolchain(&tool, &version);
    profile.save()?;
    println!(
        "✅ {}@{} добавлен в профиль '{}'",
        tool, version, profile_name
    );
    Ok(())
}

async fn cmd_group(
    sub: GroupCmd,
    cache: Arc<Cache>,
    registry: Arc<RecipeRegistry>,
    installer: Installer,
) -> Result<()> {
    match sub {
        GroupCmd::List => {
            let groups = GroupRegistry::load()?;
            if groups.names().is_empty() {
                println!("Групп нет.");
                return Ok(());
            }
            for g in groups.iter() {
                let src = g
                    .source
                    .clone()
                    .unwrap_or_else(|| "builtin".to_string());
                println!(
                    "{:18} [{}]  ({} тулчейнов) — {}",
                    g.name,
                    src,
                    g.toolchains.len(),
                    g.display_name
                );
            }
        }
        GroupCmd::Show { name } => {
            let groups = GroupRegistry::load()?;
            let Some(g) = groups.get(&name) else {
                return Err(anyhow!("Группа '{}' не найдена", name));
            };
            println!("Группа:        {} ({})", g.display_name, g.name);
            println!("Источник:      {}", g.source.as_deref().unwrap_or("?"));
            if !g.description.is_empty() {
                println!("Описание:      {}", g.description);
            }
            println!("Тулчейны:");
            if g.toolchains.is_empty() {
                println!("  (пусто)");
            } else {
                for tool in &g.toolchains {
                    println!("  · {}", tool);
                }
            }
        }
        GroupCmd::Create { name } => {
            let groups = GroupRegistry::load()?;
            if groups.get(&name).is_some() {
                return Err(anyhow!("Группа '{}' уже существует", name));
            }
            let g = Group {
                name: name.clone(),
                display_name: name.clone(),
                description: String::new(),
                source: Some("user".to_string()),
                toolchains: Vec::new(),
            };
            save_user_group(&g)?;
            println!("✅ Группа '{}' создана", name);
            println!();
            println!("Добавить тулчейн:");
            println!("    fastinit group add {} python", name);
        }
        GroupCmd::Add { group, tool } => {
            if registry.get(&tool).is_none() {
                return Err(anyhow!(
                    "Рецепт '{}' не найден. Добавьте его через `fastinit add`.",
                    tool
                ));
            }
            let groups = GroupRegistry::load()?;
            if groups.is_builtin(&group) {
                return Err(anyhow!(
                    "Группа '{}' встроенная — её нельзя менять. Создайте копию через `fastinit group create <name>`.",
                    group
                ));
            }
            let mut g = match groups.get(&group).cloned() {
                Some(g) => g,
                None => Group {
                    name: group.clone(),
                    display_name: group.clone(),
                    description: String::new(),
                    source: Some("user".to_string()),
                    toolchains: Vec::new(),
                },
            };
            if !g.toolchains.contains(&tool) {
                g.toolchains.push(tool.clone());
                save_user_group(&g)?;
                println!("✅ {} добавлен в группу '{}'", tool, group);
            } else {
                println!("Тулчейн '{}' уже в группе '{}'", tool, group);
            }
        }
        GroupCmd::Remove { group, tool } => {
            let groups = GroupRegistry::load()?;
            if groups.is_builtin(&group) {
                return Err(anyhow!(
                    "Группа '{}' встроенная — её нельзя менять.",
                    group
                ));
            }
            let Some(mut g) = groups.get(&group).cloned() else {
                return Err(anyhow!("Группа '{}' не найдена", group));
            };
            let before = g.toolchains.len();
            g.toolchains.retain(|t| t != &tool);
            if g.toolchains.len() < before {
                save_user_group(&g)?;
                println!("✅ {} удалён из группы '{}'", tool, group);
            } else {
                println!("Тулчейн '{}' не найден в группе '{}'", tool, group);
            }
        }
        GroupCmd::Delete { name } => {
            let groups = GroupRegistry::load()?;
            if groups.is_builtin(&name) {
                return Err(anyhow!(
                    "Группа '{}' встроенная — её нельзя удалить.",
                    name
                ));
            }
            if delete_user_group(&name)? {
                println!("✅ Группа '{}' удалена", name);
            } else {
                println!("Пользовательская группа '{}' не найдена", name);
            }
        }
        GroupCmd::Install { name, skip_verify } => {
            let groups = GroupRegistry::load()?;
            let Some(g) = groups.get(&name).cloned() else {
                return Err(anyhow!("Группа '{}' не найдена", name));
            };
            let mut to_install: Vec<String> = Vec::new();
            for tool in &g.toolchains {
                let Some(recipe) = registry.get(tool) else {
                    println!("⚠️  Рецепт '{}' не найден — пропускаем", tool);
                    continue;
                };
                let res = probe_recipe(recipe).await;
                match res.status {
                    Status::Missing => to_install.push(tool.clone()),
                    Status::Outdated => {
                        println!("⚠️  {} устарел — обновим", tool);
                        to_install.push(tool.clone());
                    }
                    Status::Ok => println!("✅ {} уже в системе", tool),
                    Status::ProbeFailed => println!("🔍 {} — не удалось проверить", tool),
                }
            }
            if to_install.is_empty() {
                println!();
                println!("✅ Группа '{}' уже готова", name);
                return Ok(());
            }
            println!();
            println!("→ Установка: {}", to_install.join(", "));
            cmd_install(installer, registry, to_install, skip_verify).await?;
        }
        GroupCmd::Cache { name } => {
            let groups = GroupRegistry::load()?;
            let Some(g) = groups.get(&name).cloned() else {
                return Err(anyhow!("Группа '{}' не найдена", name));
            };
            let mut need: Vec<String> = Vec::new();
            for tool in &g.toolchains {
                let Some(recipe) = registry.get(tool) else {
                    println!("⚠️  Рецепт '{}' не найден — пропускаем", tool);
                    continue;
                };
                let Some(version) = recipe.latest_version() else {
                    continue;
                };
                let Some(asset) = recipe.asset_for_platform(version, current_platform()) else {
                    println!("⚠️  {} — нет ассета для платформы", tool);
                    continue;
                };
                if cache.find_cached_by_url(&asset.url)?.is_some() {
                    println!("💾 {} уже в кеше", tool);
                } else {
                    need.push(tool.clone());
                }
            }
            if need.is_empty() {
                println!();
                println!("✅ Группа '{}' уже полностью в кеше", name);
                return Ok(());
            }
            println!();
            println!("→ Кешируем: {}", need.join(", "));
            let progress: ProgressFn = Arc::new(|downloaded, total| match total {
                Some(t) if t > 0 => {
                    let pct = (downloaded as f64 / t as f64 * 100.0) as u32;
                    eprint!(
                        "\r  скачивание... {}%  ({:.1} MB / {:.1} MB)   ",
                        pct,
                        downloaded as f64 / 1_048_576.0,
                        t as f64 / 1_048_576.0,
                    );
                }
                _ => {
                    eprint!(
                        "\r  скачивание... {:.1} MB   ",
                        downloaded as f64 / 1_048_576.0,
                    );
                }
            });
            let mut failed = 0;
            for tool in need {
                println!("\n→ Кешируем {}", tool);
                match installer.cache_only(&tool, None, Some(progress.clone())).await {
                    Ok(blob) => {
                        eprintln!();
                        println!(
                            "✅ {} ({:.2} MB, sha256: {}…)",
                            tool,
                            blob.size as f64 / 1_048_576.0,
                            &blob.sha256[..blob.sha256.len().min(12)]
                        );
                    }
                    Err(e) => {
                        eprintln!();
                        eprintln!("❌ {}: {}", tool, e);
                        failed += 1;
                    }
                }
            }
            if failed > 0 {
                use std::io::Write;
                let _ = std::io::stdout().flush();
                std::process::exit(1);
            }
        }
        GroupCmd::Check { name } => {
            let groups = GroupRegistry::load()?;
            let Some(g) = groups.get(&name).cloned() else {
                return Err(anyhow!("Группа '{}' не найдена", name));
            };
            println!("Группа: {} ({})", g.display_name, g.name);
            println!();
            let mut ready = 0;
            let mut missing = 0;
            for tool in &g.toolchains {
                let Some(recipe) = registry.get(tool) else {
                    println!("🔍 {:22} рецепт не найден", tool);
                    continue;
                };
                let res = probe_recipe(recipe).await;
                let icon = match res.status {
                    Status::Ok => {
                        ready += 1;
                        "✅"
                    }
                    Status::Outdated => {
                        ready += 1;
                        "⚠️"
                    }
                    Status::Missing => {
                        missing += 1;
                        "❌"
                    }
                    Status::ProbeFailed => "🔍",
                };
                let ver = res.found_version.as_deref().unwrap_or("—");
                println!("{} {:22} {}", icon, tool, ver);
            }
            println!();
            println!(
                "Готово: {}/{}  ·  Отсутствует: {}",
                ready,
                g.toolchains.len(),
                missing
            );
            if missing > 0 {
                use std::io::Write;
                let _ = std::io::stdout().flush();
                std::process::exit(1);
            }
        }
    }
    Ok(())
}

async fn cmd_bundle(sub: BundleCmd, db: Arc<Db>) -> Result<()> {
    match sub {
        BundleCmd::Create {
            output,
            exclude_unused,
            exclude_toolchains,
            exclude_binary,
        } => {
            println!("→ Создаём инсталлер...");
            let opts = BundleOptions {
                output_path: output,
                include_unused_blobs: !exclude_unused,
                include_toolchains: !exclude_toolchains,
                include_binary: !exclude_binary,
                format: None,
            };
            let report = create_bundle(&db, opts)?;
            println!("✅ Готово");
            println!("   Файл:       {}", report.output_path.display());
            println!("   Формат:     {:?}", report.format);
            println!(
                "   Размер:     {:.2} MB",
                report.total_size as f64 / 1_048_576.0
            );
            println!(
                "   Блобов:     {} ({:.2} MB)",
                report.blob_count,
                report.blob_size as f64 / 1_048_576.0
            );
            println!(
                "   Тулчейнов:  {} ({:.2} MB)",
                report.toolchain_count,
                report.toolchain_size as f64 / 1_048_576.0
            );
            println!("   SHA-256:    {}", report.sha256);
            println!();
            println!("Скопируйте на другую машину и распакуйте:");
            if matches!(report.format, BundleFormat::Zip) {
                println!("    Expand-Archive <файл> -DestinationPath fastinit-bundle");
                println!("    cd fastinit-bundle");
                println!("    .\\install.ps1");
            } else {
                let fname = report
                    .output_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("fastinit-bundle.tar.gz");
                println!("    tar xzf {}", fname);
                println!("    sh install.sh");
            }
        }
        BundleCmd::List => {
            let dir = paths::fastinit_home()?.join("bundles");
            if !dir.exists() {
                println!("Инсталлеров ещё нет. Создайте: fastinit bundle create");
                return Ok(());
            }
            let mut count = 0;
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let meta = entry.metadata()?;
                if meta.is_file() {
                    println!(
                        "{:45} {:.2} MB",
                        entry.file_name().to_string_lossy(),
                        meta.len() as f64 / 1_048_576.0
                    );
                    count += 1;
                }
            }
            if count == 0 {
                println!("Инсталлеров ещё нет. Создайте: fastinit bundle create");
            }
        }
    }
    Ok(())
}

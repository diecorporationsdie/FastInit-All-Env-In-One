//! Авто-повышение версии воркспейса при `cargo build --release`.
//!
//! Build-скрипт `fastinit-core` поднимает patch-версию в `[workspace.package]`
//! до компиляции крейтов. Cargo фиксирует `CARGO_PKG_VERSION` пакета до запуска
//! его build-скрипта, поэтому новый номер пробрасывается в код через
//! `cargo:rustc-env=FASTINIT_VERSION` и читается из `fastinit_core::VERSION`.
//!
//! Чтобы релизные сборки одного и того же кода не наращивали патч на каждом
//! запуске, в `target/fastinit/` хранится отпечаток дерева исходников: bump
//! происходит только когда исходники изменились с прошлого раза.
//!
//! Управление:
//! - `FASTINIT_SKIP_VERSION_BUMP=1` — не трогать версию;
//! - `FASTINIT_VERSION_BUMP=major|minor|patch` — что инкрементировать
//!   (по умолчанию patch).

use std::collections::hash_map::DefaultHasher;
use std::env;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};

use crate::target_dir;

/// Что именно инкрементировать.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BumpKind {
    Major,
    Minor,
    Patch,
}

impl BumpKind {
    /// Разбирает значение `FASTINIT_VERSION_BUMP`.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "major" => Some(Self::Major),
            "minor" => Some(Self::Minor),
            "patch" | "1" | "true" | "yes" => Some(Self::Patch),
            _ => None,
        }
    }
}

/// Смещение и длина значения `version = "..."` внутри `[workspace.package]`.
pub fn find_workspace_version(text: &str) -> Option<(usize, usize)> {
    const HEADER: &str = "[workspace.package]";
    let after_header = text.find(HEADER)? + HEADER.len();

    // Секция кончается на следующей строке, начинающейся с '['.
    let rest = &text[after_header..];
    let section_len = rest
        .match_indices('\n')
        .find_map(|(index, _)| {
            let next_line = rest[index + 1..].lines().next().unwrap_or("");
            next_line.trim_start().starts_with('[').then_some(index)
        })
        .unwrap_or(rest.len());

    let section = &text[after_header..after_header + section_len];
    let key = section.find("version")?;
    let quote_open = section[key..].find('"')? + key + 1;
    let quote_close = section[quote_open..].find('"')? + quote_open;
    Some((after_header + quote_open, quote_close - quote_open))
}

/// `0.1.0` -> `0.1.1`, `0.1.9` -> `0.1.10`. Суффиксы не поддерживаются.
pub fn next_version(version: &str, kind: BumpKind) -> Option<String> {
    if version.contains('-') || version.contains('+') {
        return None;
    }
    let mut parts = version.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(match kind {
        BumpKind::Major => format!("{}.0.0", major + 1),
        BumpKind::Minor => format!("{}.{}.0", major, minor + 1),
        BumpKind::Patch => format!("{major}.{minor}.{}", patch + 1),
    })
}

/// Каталоги, содержимое которых вкомпилировано в бинарь.
///
/// Используется и для отпечатка, и для `cargo:rerun-if-changed`.
const TRACKED_DIRS: [&str; 3] = ["crates", "recipes", "groups"];

/// Пути, которые build-скрипт должен объявить через `cargo:rerun-if-changed`.
///
/// Без этого cargo не перезапускает build-скрипт при правке кода, и bump
/// молча не срабатывает: собранный один раз `fastinit-core` больше не зовётся.
pub fn watched_paths(root: &Path) -> Vec<PathBuf> {
    TRACKED_DIRS
        .iter()
        .map(|dir| root.join(dir))
        .filter(|path| path.is_dir())
        .collect()
}

/// Отпечаток того, что реально попадает в бинарь.
///
/// Хешируется содержимое `.rs` и `.toml` внутри `crates/`, `recipes/` и
/// `groups/` (последние два вкомпилированы через `include_str!`). README,
/// скриншоты и корневой `Cargo.toml` не учитываются: bump сам правит манифест, и
/// если бы его содержимое влияло на отпечаток, версия росла бы бесконечно.
///
/// Содержимое, а не mtime: файлы, восстановленные из архива или скопированные
/// с сохранением времени, иначе не отличались бы от изменённых.
pub fn source_fingerprint(root: &Path) -> u64 {
    const SKIP_DIRS: [&str; 6] = ["target", ".git", "node_modules", "dist", ".idea", ".vscode"];

    let mut hasher = DefaultHasher::new();
    // Порядок обхода фиксирован, иначе хеш зависел бы от порядка файловой системы.
    let mut files: Vec<PathBuf> = Vec::new();
    let mut stack: Vec<PathBuf> = TRACKED_DIRS.iter().map(|dir| root.join(dir)).collect();

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if SKIP_DIRS.iter().any(|skip| name == *skip) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
                continue;
            }
            let path = entry.path();
            let tracked = matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("rs") | Some("toml")
            );
            // Корневой манифест воркспейса не лежит внутри `crates/`, а манифесты
            // крейтов содержат только `version.workspace = true` — их хешировать
            // бессмысленно, но и вредно: bump их не трогает.
            if tracked {
                files.push(path);
            }
        }
    }

    files.sort();
    for path in files {
        path.hash(&mut hasher);
        if let Ok(bytes) = fs::read(&path) {
            // Хешируем длину и содержимое: пустой файл и отсутствующий различимы.
            bytes.len().hash(&mut hasher);
            bytes.hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Что сделал bump.
#[derive(Debug, PartialEq, Eq)]
pub struct BumpOutcome {
    pub previous: String,
    pub current: String,
    pub bumped: bool,
}

/// Состояние последнего bump: версия и отпечаток дерева.
///
/// Формат намеренно простой — две строки вместо JSON: у крейта нет внешних
/// зависимостей, чтобы build-скрипты собирались максимально быстро.
fn read_state(path: &Path) -> Option<(String, u64)> {
    let raw = fs::read_to_string(path).ok()?;
    let mut lines = raw.lines();
    let version = lines.next()?.trim().to_string();
    let fingerprint = lines.next()?.trim().parse().ok()?;
    Some((version, fingerprint))
}

fn write_state(path: &Path, version: &str, fingerprint: u64) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, format!("{version}\n{fingerprint}\n"));
}

/// Поднимает версию в `Cargo.toml` воркспейса, если дерево изменилось.
pub fn bump_workspace_version(
    root: &Path,
    kind: BumpKind,
    fingerprint: u64,
    state_path: &Path,
) -> io::Result<BumpOutcome> {
    let manifest = root.join("Cargo.toml");
    let text = fs::read_to_string(&manifest)?;
    let Some((start, len)) = find_workspace_version(&text) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "в {} нет секции [workspace.package] с version",
                manifest.display()
            ),
        ));
    };
    let previous = text[start..start + len].to_string();

    // Прошлый bump уже учёл ровно это дерево — версию не двигаем.
    if let Some((seen_version, seen_fingerprint)) = read_state(state_path) {
        if seen_version == previous && seen_fingerprint == fingerprint {
            return Ok(BumpOutcome {
                current: previous.clone(),
                previous,
                bumped: false,
            });
        }
    }

    let Some(next) = next_version(&previous, kind) else {
        return Ok(BumpOutcome {
            current: previous.clone(),
            previous,
            bumped: false,
        });
    };

    let updated = format!("{}{}{}", &text[..start], next, &text[start + len..]);
    fs::write(&manifest, updated)?;
    write_state(state_path, &next, fingerprint);

    Ok(BumpOutcome {
        previous,
        current: next,
        bumped: true,
    })
}

/// Версия из `[workspace.package]` без каких-либо изменений.
pub fn read_workspace_version(root: &Path) -> Option<String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).ok()?;
    let (start, len) = find_workspace_version(&text)?;
    Some(text[start..start + len].to_string())
}

/// Результат для build-скрипта: что напечатать и какую версию пробросить в код.
pub struct BuildVersion {
    pub lines: Vec<String>,
    pub version: Option<String>,
}

/// Файл состояния рядом с `target/`: версия и отпечаток прошлого bump.
pub fn state_path(manifest_dir: &Path) -> PathBuf {
    target_dir(manifest_dir)
        .join("fastinit")
        .join("version-bump.state")
}

/// Поднимает версию (только в release) и возвращает актуальный номер.
pub fn run_build_bump(root: &Path, manifest_dir: &Path) -> BuildVersion {
    let mut lines = Vec::new();
    let release = env::var("PROFILE").unwrap_or_default() == "release";
    let disabled = env::var_os("FASTINIT_SKIP_VERSION_BUMP").is_some();

    if disabled {
        lines.push("cargo:warning=версия: bump отключён (FASTINIT_SKIP_VERSION_BUMP)".into());
    } else if release {
        let kind = env::var("FASTINIT_VERSION_BUMP")
            .ok()
            .and_then(|raw| BumpKind::parse(&raw))
            .unwrap_or(BumpKind::Patch);

        match bump_workspace_version(
            root,
            kind,
            source_fingerprint(root),
            &state_path(manifest_dir),
        ) {
            Ok(outcome) if outcome.bumped => lines.push(format!(
                "cargo:warning=версия: {} -> {}",
                outcome.previous, outcome.current
            )),
            Ok(_) => {}
            Err(err) => lines.push(format!("cargo:warning=версия не поднята: {err}")),
        }
    }

    // Манифест читаем после возможного bump: именно этот номер попадает в код.
    let version = read_workspace_version(root).or_else(|| env::var("CARGO_PKG_VERSION").ok());
    if let Some(version) = &version {
        lines.push(format!("cargo:rustc-env=FASTINIT_VERSION={version}"));
    }

    BuildVersion { lines, version }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_scratch;

    const MANIFEST: &str = "\n[workspace]\nresolver = \"2\"\nmembers = [\"crates/core\"]\n\n[workspace.package]\nversion = \"1.4.9\"\nedition = \"2021\"\n\n[workspace.dependencies]\nversion = \"9.9.9\"\n";

    /// Мини-воркспейс: манифест с версией и один файл исходников.
    fn temp_workspace(tag: &str) -> PathBuf {
        let dir = test_scratch(tag);
        fs::create_dir_all(dir.join("crates/core/src")).unwrap();
        fs::write(dir.join("Cargo.toml"), MANIFEST).unwrap();
        fs::write(dir.join("crates/core/src/lib.rs"), "pub fn x() {}\n").unwrap();
        dir
    }

    #[test]
    fn finds_version_only_inside_workspace_package() {
        let (start, len) = find_workspace_version(MANIFEST).unwrap();
        assert_eq!(&MANIFEST[start..start + len], "1.4.9");
    }

    #[test]
    fn finds_version_when_section_is_last() {
        let text = "[workspace.package]\nversion = \"2.0.3\"\n";
        let (start, len) = find_workspace_version(text).unwrap();
        assert_eq!(&text[start..start + len], "2.0.3");
    }

    #[test]
    fn missing_version_returns_none() {
        assert!(find_workspace_version("[workspace]\nmembers = []\n").is_none());
        assert!(find_workspace_version("").is_none());
    }

    #[test]
    fn bumps_each_kind() {
        assert_eq!(
            next_version("0.1.0", BumpKind::Patch).as_deref(),
            Some("0.1.1")
        );
        assert_eq!(
            next_version("0.1.9", BumpKind::Patch).as_deref(),
            Some("0.1.10")
        );
        assert_eq!(
            next_version("1.9.9", BumpKind::Minor).as_deref(),
            Some("1.10.0")
        );
        assert_eq!(
            next_version("1.9.9", BumpKind::Major).as_deref(),
            Some("2.0.0")
        );
    }

    #[test]
    fn rejects_non_semver() {
        assert_eq!(next_version("0.1", BumpKind::Patch), None);
        assert_eq!(next_version("0.1.0-beta.1", BumpKind::Patch), None);
        assert_eq!(next_version("0.1.0.1", BumpKind::Patch), None);
        assert_eq!(next_version("x.y.z", BumpKind::Patch), None);
    }

    #[test]
    fn parses_bump_kind() {
        assert_eq!(BumpKind::parse("major"), Some(BumpKind::Major));
        assert_eq!(BumpKind::parse("MINOR"), Some(BumpKind::Minor));
        assert_eq!(BumpKind::parse("patch"), Some(BumpKind::Patch));
        assert_eq!(BumpKind::parse("true"), Some(BumpKind::Patch));
        assert_eq!(BumpKind::parse("nonsense"), None);
    }

    #[test]
    fn bumps_once_per_fingerprint() {
        let dir = temp_workspace("once");
        let state = dir.join("target/version-bump.state");

        let first = bump_workspace_version(&dir, BumpKind::Patch, 42, &state).unwrap();
        assert!(first.bumped);
        assert_eq!(first.previous, "1.4.9");
        assert_eq!(first.current, "1.4.10");

        // Тот же отпечаток — версия не двигается.
        let second = bump_workspace_version(&dir, BumpKind::Patch, 42, &state).unwrap();
        assert!(!second.bumped);
        assert_eq!(second.current, "1.4.10");

        // Дерево изменилось — bump снова.
        let third = bump_workspace_version(&dir, BumpKind::Patch, 43, &state).unwrap();
        assert!(third.bumped);
        assert_eq!(third.current, "1.4.11");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_rest_of_manifest() {
        let dir = temp_workspace("rewrite");
        let state = dir.join("target/version-bump.state");
        bump_workspace_version(&dir, BumpKind::Minor, 7, &state).unwrap();

        let text = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(text.contains("version = \"1.5.0\""));
        assert!(text.contains("[workspace.dependencies]\nversion = \"9.9.9\""));
        assert!(text.contains("members = [\"crates/core\"]"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_version_back() {
        let dir = temp_workspace("read");
        assert_eq!(read_workspace_version(&dir).as_deref(), Some("1.4.9"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Bump меняет mtime `Cargo.toml`; отпечаток не должен из-за этого меняться,
    /// иначе каждая релизная сборка поднимала бы версию.
    #[test]
    fn bump_does_not_change_fingerprint() {
        let dir = temp_workspace("stable");
        let state = dir.join("target/version-bump.state");
        let before = source_fingerprint(&dir);

        let outcome = bump_workspace_version(&dir, BumpKind::Patch, before, &state).unwrap();
        assert!(outcome.bumped);

        assert_eq!(before, source_fingerprint(&dir));
        let again = bump_workspace_version(&dir, BumpKind::Patch, before, &state).unwrap();
        assert!(!again.bumped);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprint_reacts_to_sources() {
        let dir = temp_workspace("fingerprint");
        let before = source_fingerprint(&dir);

        fs::write(dir.join("crates/core/src/extra.rs"), "pub fn y() {}\n").unwrap();
        assert_ne!(before, source_fingerprint(&dir));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprint_ignores_target_dir() {
        let dir = temp_workspace("ignored");
        let before = source_fingerprint(&dir);

        fs::create_dir_all(dir.join("target/debug")).unwrap();
        fs::write(dir.join("target/debug/artifact.bin"), b"binary").unwrap();
        assert_eq!(before, source_fingerprint(&dir));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_section_is_an_error() {
        let dir = temp_workspace("nosection");
        fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
        let err = bump_workspace_version(&dir, BumpKind::Patch, 1, &dir.join("state")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        let _ = fs::remove_dir_all(&dir);
    }

    /// README и скриншоты не попадают в бинарь, поэтому не должны двигать версию.
    #[test]
    fn fingerprint_ignores_docs_and_assets() {
        let dir = temp_workspace("docs");
        let before = source_fingerprint(&dir);

        fs::write(dir.join("readme.md"), "# docs\n").unwrap();
        fs::create_dir_all(dir.join("assets/screenshots")).unwrap();
        fs::write(dir.join("assets/screenshots/shot.png"), b"png").unwrap();
        assert_eq!(before, source_fingerprint(&dir));

        let _ = fs::remove_dir_all(&dir);
    }

    /// Рецепты вкомпилированы через `include_str!` — их правка обязана двигать версию.
    #[test]
    fn fingerprint_reacts_to_recipes() {
        let dir = temp_workspace("recipes");
        fs::create_dir_all(dir.join("recipes")).unwrap();
        fs::write(dir.join("recipes/python.toml"), "x = 1\n").unwrap();
        let before = source_fingerprint(&dir);

        fs::write(dir.join("recipes/python.toml"), "x = 2\n").unwrap();
        assert_ne!(before, source_fingerprint(&dir));

        let _ = fs::remove_dir_all(&dir);
    }

    /// Перезапись тем же содержимым меняет mtime, но не должна менять отпечаток:
    /// иначе `git checkout` или распаковка архива двигали бы версию.
    #[test]
    fn fingerprint_ignores_timestamps() {
        let dir = temp_workspace("timestamps");
        let source = dir.join("crates/core/src/lib.rs");
        let before = source_fingerprint(&dir);

        let content = fs::read(&source).unwrap();
        fs::write(&source, content).unwrap();
        assert_eq!(before, source_fingerprint(&dir));

        let _ = fs::remove_dir_all(&dir);
    }
}

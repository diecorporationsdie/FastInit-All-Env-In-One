//! Общий код для build-скриптов fastinit.
//!
//! Это не runtime-библиотека: крейт подключается только через
//! `[build-dependencies]`, поэтому не зависит от самого fastinit (иначе
//! получается цикл) и не тянет внешних зависимостей.
//!
//! Модули:
//! - [`version`] — авто-повышение версии воркспейса при `--release`;
//! - [`icon`] — встраивание иконки через `rc.exe` / `llvm-rc` / `windres`.

pub mod icon;
pub mod version;

use std::path::{Path, PathBuf};

/// Корень воркспейса по `CARGO_MANIFEST_DIR` крейта внутри `crates/`.
pub fn workspace_root(manifest_dir: &Path) -> PathBuf {
    manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| manifest_dir.to_path_buf())
}

/// Каталог сборки для служебных файлов (`target/` по умолчанию).
pub fn target_dir(manifest_dir: &Path) -> PathBuf {
    std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| workspace_root(manifest_dir).join("target"))
}

/// Временный каталог для тестов.
///
/// Именно внутри `target/`, а не в системном TEMP: под sandbox запись в TEMP
/// может быть запрещена, и тесты падали бы с `PermissionDenied`.
#[cfg(test)]
pub(crate) fn test_scratch(tag: &str) -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let dir = target_dir(&manifest_dir)
        .join("fastinit-test-scratch")
        .join(format!("{tag}-{}-{unique}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("не создаётся временный каталог теста");
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_root_walks_two_levels_up() {
        let manifest = Path::new("repo").join("crates").join("cli");
        assert_eq!(workspace_root(&manifest), Path::new("repo"));
    }

    #[test]
    fn workspace_root_falls_back_to_manifest_dir() {
        let manifest = PathBuf::from("cli");
        assert_eq!(workspace_root(&manifest), manifest);
    }

    #[test]
    fn scratch_dir_is_writable_under_target() {
        let dir = test_scratch("self");
        let target = target_dir(Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(
            dir.starts_with(&target),
            "{} вне {}",
            dir.display(),
            target.display()
        );
        std::fs::write(dir.join("probe.txt"), b"ok").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub mod add;
pub mod bundle;
pub mod cache;
pub mod config;
pub mod db;
pub mod env_detect;
pub mod group;
pub mod installer;
pub mod paths;
pub mod probe;
pub mod profile;
pub mod recipe;
pub mod shell;

/// Версия fastinit, которую сообщает эта сборка.
///
/// Выставляется build-скриптом (`cargo:rustc-env=FASTINIT_VERSION`). Нужен
/// именно он, а не `CARGO_PKG_VERSION`: при `cargo build --release` build-скрипт
/// поднимает версию воркспейса до компиляции кода, а `CARGO_PKG_VERSION` cargo
/// фиксирует раньше и оставил бы старый номер.
pub const VERSION: &str = env!("FASTINIT_VERSION");

/// Version of the `fastinit.db` schema understood by this build.
pub const SCHEMA_VERSION: i64 = 1;

/// Временный каталог для тестов.
///
/// Внутри `target/`, а не в системном TEMP: под sandbox запись в TEMP может
/// быть запрещена, и тесты падали бы с `PermissionDenied`.
#[cfg(test)]
pub(crate) fn test_scratch(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("target"))
        .unwrap_or_else(std::env::temp_dir)
        .join("fastinit-test-scratch")
        .join(format!("{tag}-{}-{unique}", std::process::id()));

    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("не создаётся временный каталог теста");
    dir
}
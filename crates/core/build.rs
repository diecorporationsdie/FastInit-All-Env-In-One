//! Поднимает версию воркспейса при `cargo build --release`.
//!
//! `fastinit-core` собирается раньше `fastinit` и `fastinit-tui`, а код берёт
//! версию из `fastinit_core::VERSION`. Версию поднимает только этот
//! build-скрипт: будь bump в нескольких крейтах, они бы гонялись за манифест.
//!
//! `cargo:rustc-env=FASTINIT_VERSION` обязателен: cargo фиксирует
//! `CARGO_PKG_VERSION` пакета до запуска его build-скрипта, поэтому без явной
//! передачи в коде остался бы старый номер.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string()));
    let root = fastinit_build::workspace_root(&manifest_dir);

    // Без этих строк build-скрипт не перезапускался бы при правке кода, и bump
    // просто не срабатывал бы. Корневой `Cargo.toml` не отслеживаем: bump сам
    // пишет в него, иначе сборка зацикливалась бы.
    for path in fastinit_build::version::watched_paths(&root) {
        println!("cargo:rerun-if-changed={}", path.display());
    }

    for line in fastinit_build::version::run_build_bump(&root, &manifest_dir).lines {
        println!("{line}");
    }
}
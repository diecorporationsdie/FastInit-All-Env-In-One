//! Встраивает иконку в исполняемый файл.
//!
//! Версию здесь не читаем и не поднимаем: bump делает build-скрипт
//! `fastinit-core`, а этот скрипт может выполняться параллельно с ним.
//! Код берёт версию из `fastinit_core::VERSION`.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    println!("cargo:rerun-if-changed=../../assets/icon.png");
    println!("cargo:rerun-if-changed=../../assets/icon.svg");

    #[cfg(windows)]
    {
        let manifest_dir =
            PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string()));
        let root = fastinit_build::workspace_root(&manifest_dir);
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_else(|_| ".".to_string()));
        let target_arch =
            std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "x86_64".to_string());

        for line in fastinit_build::icon::embed_icon(&root, &out_dir, &target_arch) {
            println!("{line}");
        }
    }
}

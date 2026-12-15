use anyhow::Result;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    println!("cargo:rerun-if-changed=../../assets/icon.png");
    println!("cargo:rerun-if-changed=../../assets/icon.svg");

    #[cfg(windows)]
    embed_windows_icon()?;

    println!(
        "cargo:warning=fastinit v{} — target {}-{}",
        env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "?".into()),
        env::var("CARGO_CFG_TARGET_OS").unwrap_or_else(|_| "?".into()),
        env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "?".into()),
    );

    Ok(())
}

fn workspace_root() -> PathBuf {
    // CARGO_MANIFEST_DIR = <repo>/crates/cli
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    manifest_dir
        .parent() // <repo>/crates
        .and_then(|p| p.parent()) // <repo>
        .map(|p| p.to_path_buf())
        .unwrap_or(manifest_dir)
}

fn find_icon() -> Option<PathBuf> {
    let candidates = [
        workspace_root().join("assets").join("icon.ico"),
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()))
            .join("assets")
            .join("icon.ico"),
        PathBuf::from("assets").join("icon.ico"),
    ];
    for c in &candidates {
        if c.is_file() {
            return Some(c.clone());
        }
    }
    None
}

#[cfg(windows)]
fn embed_windows_icon() -> Result<()> {
    let Some(ico_path) = find_icon() else {
        println!(
            "cargo:warning=assets/icon.ico не найден (искали в {}) — сборка без иконки",
            workspace_root().join("assets").display()
        );
        return Ok(());
    };
    println!("cargo:warning=иконка: {}", ico_path.display());

    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    let rc_path = out_dir.join("fastinit.rc");
    let res_path = out_dir.join("fastinit.res");

    let ico_abs = fs::canonicalize(&ico_path)?;
    // В .rc файлах backslash — обычный символ, экранировать не нужно.
    // Forward slash тоже валиден и читается надёжнее.
    let ico_for_rc = ico_abs.to_string_lossy().replace('\\', "/");

    let rc_content = format!("1 ICON \"{}\"\n", ico_for_rc);
    fs::write(&rc_path, &rc_content)?;

    let Some(rc_exe) = find_rc_compiler() else {
        println!(
            "cargo:warning=rc.exe / llvm-rc / windres не найдены — иконка не встроена. \
             Установите Windows SDK или LLVM (winget install LLVM.LLVM)."
        );
        return Ok(());
    };
    println!("cargo:warning=rc-компилятор: {}", rc_exe.display());

    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .output();

    match output {
        Ok(out) if out.status.success() => {
            if !res_path.exists() {
                println!("cargo:warning=rc.exe вернул 0, но .res не создан — пропускаем");
                return Ok(());
            }
            let res_size = fs::metadata(&res_path).map(|m| m.len()).unwrap_or(0);
            println!("cargo:warning=иконка встроена (.res {} байт)", res_size);
            println!("cargo:rustc-link-arg={}", res_path.display());
        }
        Ok(out) => {
            println!(
                "cargo:warning=rc.exe ошибка (код {}):\n  stdout: {}\n  stderr: {}",
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stdout).trim(),
                String::from_utf8_lossy(&out.stderr).trim(),
            );
        }
        Err(e) => {
            println!("cargo:warning=не удалось запустить rc.exe: {}", e);
        }
    }

    Ok(())
}

#[cfg(windows)]
fn find_rc_compiler() -> Option<PathBuf> {
    for name in ["rc.exe", "llvm-rc.exe", "windres.exe"] {
        if let Some(p) = which_path(name) {
            return Some(p);
        }
    }

    for base in [
        "C:\\Program Files (x86)\\Windows Kits\\10\\bin",
        "C:\\Program Files\\Windows Kits\\10\\bin",
    ] {
        let base_path = Path::new(base);
        if !base_path.exists() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(base_path) {
            for entry in entries.flatten() {
                let x64 = entry.path().join("x64");
                let candidate = x64.join("rc.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn which_path(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

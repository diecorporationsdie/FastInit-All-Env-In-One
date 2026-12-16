//! Компиляция `.rc` с иконкой для линковки в exe на Windows.
//!
//! Компиляторы ресурсов несовместимы по аргументам: `rc.exe` и `llvm-rc.exe`
//! понимают MSVC-стиль (`/nologo /fo`), а `windres` — GNU-стиль
//! (`--input/--output`). Раньше `windres.exe` из PATH вызывался с `/fo`, падал с
//! кодом 1, и иконка молча не встраивалась — хотя `rc.exe` из Windows SDK рядом.
//!
//! Порядок предпочтений: `rc.exe` из Windows SDK нужной архитектуры, затем
//! `rc.exe`/`llvm-rc` из PATH, затем `windres` подходящей разрядности —
//! 32-битный `windres` выпускает объект, который не слинкуется с 64-битным
//! MSVC-линкером.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Какой компилятор ресурсов нашли.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RcKind {
    /// `rc.exe` / `llvm-rc.exe`: MSVC-аргументы.
    Msvc,
    /// `windres`: GNU-аргументы.
    Windres,
}

/// Найденный компилятор ресурсов.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RcCompiler {
    pub path: PathBuf,
    pub kind: RcKind,
}

/// Аргументы командной строки под конкретный компилятор.
pub fn rc_args(kind: RcKind, rc: &Path, res: &Path) -> Vec<OsString> {
    match kind {
        RcKind::Msvc => vec!["/nologo".into(), "/fo".into(), res.into(), rc.into()],
        RcKind::Windres => vec![
            "--input".into(),
            rc.into(),
            "--output".into(),
            res.into(),
            // Без явного формата windres для `.res` может выдать не COFF.
            "--output-format=coff".into(),
        ],
    }
}

/// Каталог Windows SDK под архитектуру цели.
fn arch_dir_for(target_arch: &str) -> &'static str {
    match target_arch {
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "x64",
    }
}

/// Похож ли путь на 64-разрядную установку MinGW / Windows SDK.
fn looks_64bit(path: &Path) -> bool {
    let lowered = path
        .to_string_lossy()
        .to_ascii_lowercase()
        .replace('/', "\\");
    lowered.contains("mingw64") || lowered.contains("\\x64\\")
}

/// Ищет исполняемый файл в каталогах `PATH`.
fn find_in_path(path_var: &OsStr, name: &str) -> Option<PathBuf> {
    env::split_paths(path_var)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Собирает компиляторы ресурсов в порядке предпочтения.
///
/// Параметры передаются явно, чтобы функцию можно было покрыть тестами без
/// зависимости от установленного на машине ПО.
pub fn collect_compilers(
    path_var: &OsStr,
    sdk_bases: &[PathBuf],
    extra_windres: &[PathBuf],
    target_arch: &str,
) -> Vec<RcCompiler> {
    let arch = arch_dir_for(target_arch);
    let want_64bit = target_arch != "x86";
    let mut found: Vec<RcCompiler> = Vec::new();

    // 1. rc.exe из Windows SDK нужной архитектуры — родной для MSVC-линкера.
    for base in sdk_bases {
        if !base.is_dir() {
            continue;
        }
        let mut versions: Vec<PathBuf> = fs::read_dir(base)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        versions.sort();

        let mut candidates: Vec<PathBuf> = versions
            .iter()
            .rev()
            .map(|dir| dir.join(arch).join("rc.exe"))
            .collect();
        candidates.push(base.join(arch).join("rc.exe"));
        for candidate in candidates {
            push_unique(&mut found, candidate, RcKind::Msvc);
        }
    }

    // 2. rc.exe / llvm-rc.exe из PATH.
    for name in ["rc.exe", "llvm-rc.exe"] {
        if let Some(path) = find_in_path(path_var, name) {
            push_unique(&mut found, path, RcKind::Msvc);
        }
    }

    // 3. windres: сначала подходящей разрядности, затем остальные.
    let mut windres: Vec<PathBuf> = Vec::new();
    if let Some(path) = find_in_path(path_var, "windres.exe") {
        windres.push(path);
    }
    for path in extra_windres {
        if !windres.contains(path) {
            windres.push(path.clone());
        }
    }
    windres.retain(|path| path.is_file());
    windres.sort_by_key(|path| usize::from(looks_64bit(path) != want_64bit));
    for path in windres {
        push_unique(&mut found, path, RcKind::Windres);
    }

    found
}

/// Добавляет компилятор, если файл существует и ещё не добавлен.
fn push_unique(found: &mut Vec<RcCompiler>, path: PathBuf, kind: RcKind) {
    if path.is_file() && !found.iter().any(|existing| existing.path == path) {
        found.push(RcCompiler { path, kind });
    }
}

/// Встраивает `assets/icon.ico`, если он есть и найден компилятор ресурсов.
///
/// Возвращает `cargo:`-строки для печати из build-скрипта (включая
/// `rustc-link-arg`). Отсутствие иконки или компилятора сборку не ломает.
pub fn embed_icon(root: &Path, out_dir: &Path, target_arch: &str) -> Vec<String> {
    let mut lines = Vec::new();

    let ico = root.join("assets").join("icon.ico");
    if !ico.is_file() {
        lines.push(format!(
            "cargo:warning=assets/icon.ico не найден ({}) — сборка без иконки",
            ico.display()
        ));
        return lines;
    }

    let rc_path = out_dir.join("fastinit.rc");
    let res_path = out_dir.join("fastinit.res");

    let ico_abs = match fs::canonicalize(&ico) {
        Ok(path) => path,
        Err(err) => {
            lines.push(format!("cargo:warning=иконка: {err}"));
            return lines;
        }
    };
    // В .rc файлах backslash — обычный символ; forward slash читается надёжнее.
    let ico_for_rc = ico_abs.to_string_lossy().replace('\\', "/");
    if let Err(err) = fs::write(&rc_path, format!("1 ICON \"{ico_for_rc}\"\n")) {
        lines.push(format!("cargo:warning=иконка: не пишется .rc: {err}"));
        return lines;
    }

    let sdk_bases = [
        PathBuf::from("C:\\Program Files (x86)\\Windows Kits\\10\\bin"),
        PathBuf::from("C:\\Program Files\\Windows Kits\\10\\bin"),
    ];
    let extra_windres = [
        PathBuf::from("C:\\mingw64\\bin\\windres.exe"),
        PathBuf::from("C:\\mingw32\\bin\\windres.exe"),
    ];
    let compilers = collect_compilers(
        &env::var_os("PATH").unwrap_or_default(),
        &sdk_bases,
        &extra_windres,
        target_arch,
    );
    if compilers.is_empty() {
        lines.push(
            "cargo:warning=rc.exe / llvm-rc / windres не найдены — иконка не встроена \
             (нужен Windows SDK или LLVM)"
                .into(),
        );
        return lines;
    }

    for compiler in &compilers {
        match compile(compiler, &rc_path, &res_path) {
            Ok(size) => {
                lines.push(format!(
                    "cargo:warning=иконка встроена ({}, {} байт)",
                    compiler.path.display(),
                    size
                ));
                lines.push(format!("cargo:rustc-link-arg={}", res_path.display()));
                return lines;
            }
            Err(err) => lines.push(format!(
                "cargo:warning={} не сработал: {err}",
                compiler.path.display()
            )),
        }
    }

    lines.push("cargo:warning=иконка не встроена: ни один компилятор ресурсов не сработал".into());
    lines
}

fn compile(compiler: &RcCompiler, rc: &Path, res: &Path) -> Result<u64, String> {
    let out = Command::new(&compiler.path)
        .args(rc_args(compiler.kind, rc, res))
        .output()
        .map_err(|err| format!("не запускается: {err}"))?;

    if !out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail = format!("{}{}", stdout.trim(), stderr.trim());
        return Err(if detail.is_empty() {
            format!("код {}", out.status.code().unwrap_or(-1))
        } else {
            format!("код {}: {detail}", out.status.code().unwrap_or(-1))
        });
    }
    let size = fs::metadata(res).map(|meta| meta.len()).unwrap_or(0);
    if size == 0 {
        return Err("возвращён 0, но .res пуст".into());
    }
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_scratch;

    fn args_string(kind: RcKind) -> Vec<String> {
        rc_args(kind, Path::new("a.rc"), Path::new("a.res"))
            .into_iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect()
    }

    /// Создаёт заглушку исполняемого файла и возвращает её путь.
    fn stub(dir: &Path, relative: &str) -> PathBuf {
        let path = dir.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"stub").unwrap();
        path
    }

    #[test]
    fn msvc_args_use_rc_flags() {
        assert_eq!(
            args_string(RcKind::Msvc),
            vec!["/nologo", "/fo", "a.res", "a.rc"]
        );
    }

    #[test]
    fn windres_args_use_gnu_flags_and_coff() {
        let args = args_string(RcKind::Windres);
        assert_eq!(
            args,
            vec![
                "--input",
                "a.rc",
                "--output",
                "a.res",
                "--output-format=coff"
            ]
        );
        // Регрессия: MSVC-флаг /fo на windres давал «rc.exe ошибка (код 1)».
        assert!(!args.iter().any(|arg| arg.starts_with("/fo")));
    }

    #[test]
    fn arch_dirs_match_targets() {
        assert_eq!(arch_dir_for("x86_64"), "x64");
        assert_eq!(arch_dir_for("x86"), "x86");
        assert_eq!(arch_dir_for("aarch64"), "arm64");
        assert_eq!(arch_dir_for("other"), "x64");
    }

    #[test]
    fn bitness_detection() {
        assert!(looks_64bit(Path::new("C:\\mingw64\\bin\\windres.exe")));
        assert!(looks_64bit(Path::new(
            "C:\\Program Files (x86)\\Windows Kits\\10\\bin\\x64\\rc.exe"
        )));
        assert!(!looks_64bit(Path::new("C:\\mingw32\\bin\\windres.exe")));
        assert!(!looks_64bit(Path::new("C:\\Windows\\System32\\rc.exe")));
    }

    #[test]
    fn sdk_rc_comes_before_windres() {
        let dir = test_scratch("icon-sdk");
        let sdk = dir.join("kits");
        stub(&dir, "kits/10.0.1.0/x64/rc.exe");
        stub(&dir, "kits/10.0.2.0/x64/rc.exe");
        let windres = stub(&dir, "mingw32/bin/windres.exe");

        let path_var = OsString::from(windres.parent().unwrap().to_string_lossy().into_owned());
        let found = collect_compilers(&path_var, &[sdk], &[], "x86_64");

        assert_eq!(found.len(), 3);
        // Новейшая версия SDK — первой, windres замыкает список.
        assert!(found[0].path.to_string_lossy().contains("10.0.2.0"));
        assert!(found[..2].iter().all(|c| c.kind == RcKind::Msvc));
        assert_eq!(found[2].kind, RcKind::Windres);
        assert_eq!(found[2].path, windres);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefers_matching_bitness_for_windres() {
        let dir = test_scratch("icon-bitness");
        let m32 = stub(&dir, "mingw32/bin/windres.exe");
        let m64 = stub(&dir, "mingw64/bin/windres.exe");
        let extra = [m32.clone(), m64.clone()];

        let found = collect_compilers(OsStr::new(""), &[], &extra, "x86_64");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].path, m64);

        // Для 32-битной цели порядок обратный.
        let found32 = collect_compilers(OsStr::new(""), &[], &extra, "x86");
        assert_eq!(found32[0].path, m32);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deduplicates_compilers() {
        let dir = test_scratch("icon-dedup");
        let windres = stub(&dir, "bin/windres.exe");
        let path_var = OsString::from(windres.parent().unwrap().to_string_lossy().into_owned());
        let extra = [windres.clone()];

        let found = collect_compilers(&path_var, &[], &extra, "x86_64");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, windres);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_icon_is_not_an_error() {
        let dir = test_scratch("icon-missing");
        let out = dir.join("out");
        fs::create_dir_all(&out).unwrap();

        let lines = embed_icon(&dir, &out, "x86_64");
        assert!(lines.iter().any(|line| line.contains("icon.ico не найден")));
        assert!(!lines
            .iter()
            .any(|line| line.starts_with("cargo:rustc-link-arg")));

        let _ = fs::remove_dir_all(&dir);
    }

    /// Настоящая компиляция иконки, если на машине есть компилятор ресурсов.
    ///
    /// Проверяет главную регрессию: windres вызывается с GNU-аргументами и
    /// действительно создаёт непустой `.res`.
    #[test]
    fn embeds_real_icon_when_toolchain_available() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = crate::workspace_root(&manifest_dir);
        if !root.join("assets").join("icon.ico").is_file() {
            return;
        }
        let out = test_scratch("icon-real");
        let lines = embed_icon(&root, &out, "x86_64");

        assert!(
            lines.iter().any(|line| line.contains("иконка встроена")),
            "иконка не встроена: {lines:?}"
        );
        let link_arg = lines
            .iter()
            .find(|line| line.starts_with("cargo:rustc-link-arg="))
            .expect("нет rustc-link-arg");
        let res_path = PathBuf::from(link_arg.trim_start_matches("cargo:rustc-link-arg="));
        assert!(res_path.is_file());
        assert!(fs::metadata(&res_path).unwrap().len() > 0);

        let _ = fs::remove_dir_all(&out);
    }
}

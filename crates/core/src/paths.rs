use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};

/// Каталоги, в которых fastinit может хранить данные, в порядке приоритета.
///
/// `~/.fastinit` — привычный путь. Если домашний каталог недоступен на запись
/// (политики, перенесённый профиль, блокировка антивирусом), пробуем
/// `%LOCALAPPDATA%\fastinit`, затем `fastinit-data` рядом с исполняемым файлом
/// (портативный режим) и, в последнюю очередь, временный каталог.
pub fn home_candidates() -> Result<Vec<PathBuf>> {
    let base = directories::BaseDirs::new()
        .ok_or_else(|| anyhow!("Не удалось определить домашнюю директорию"))?;

    let mut candidates = vec![base.home_dir().join(".fastinit")];
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !candidates.contains(&path) {
            candidates.push(path);
        }
    };
    push(base.data_local_dir().join("fastinit"));
    // Портативный режим: данные рядом с exe, если каталог доступен на запись.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            push(dir.join("fastinit-data"));
        }
    }
    push(std::env::temp_dir().join("fastinit-data"));
    Ok(candidates)
}

/// Каталог данных: первый из [`home_candidates`], который удалось создать.
pub fn fastinit_home() -> Result<PathBuf> {
    // FASTINIT_HOME is also set by the bootstrap scripts and makes the
    // installation relocatable (and tests hermetic).
    if let Some(value) = std::env::var_os("FASTINIT_HOME") {
        if !value.is_empty() {
            return Ok(PathBuf::from(value));
        }
    }

    let candidates = home_candidates()?;

    // Проверяем именно возможность записи, а не существование каталога: старый
    // `~/.fastinit` может остаться на диске, но быть недоступным на запись.
    let mut failures = Vec::new();
    for candidate in &candidates {
        match create_writable_dir(candidate) {
            Ok(()) => return Ok(candidate.clone()),
            Err(err) => failures.push(format!("{} ({err})", candidate.display())),
        }
    }

    Err(anyhow!(
        "Не удалось создать каталог данных fastinit. Проверены: {}. \
         Укажите другой путь через FASTINIT_HOME.",
        failures.join("; ")
    ))
}

/// Создаёт каталог и проверяет, что в него действительно можно писать.
fn create_writable_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|err| {
        anyhow!("не создаётся каталог {}: {err}", dir.display())
    })?;
    let probe = dir.join(".write-probe");
    std::fs::write(&probe, b"ok").map_err(|err| {
        anyhow!("нет прав на запись в {}: {err}", dir.display())
    })?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

pub fn home_dir() -> Result<PathBuf> {
    let base = directories::BaseDirs::new()
        .ok_or_else(|| anyhow!("Не удалось определить домашнюю директорию"))?;
    Ok(base.home_dir().to_path_buf())
}

/// Expand a leading `~` in a user supplied path.
///
/// `~/.fastinit/...` указывает на каталог данных fastinit (он может лежать не в
/// домашнем каталоге), остальные пути с `~` — на домашний каталог.
pub fn expand_tilde(raw: &str) -> Result<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return fastinit_home();
    }
    if raw == "~" {
        return home_dir();
    }
    match split_tilde(raw) {
        Some((true, tail)) => Ok(fastinit_home()?.join(tail)),
        Some((false, tail)) => Ok(home_dir()?.join(tail)),
        None => {
            let path = PathBuf::from(raw);
            if path.is_absolute() {
                Ok(path)
            } else {
                Ok(fastinit_home()?.join(path))
            }
        }
    }
}

/// Чистый разбор `~`-пути без обращения к файловой системе.
///
/// `Ok(None)` — путь не начинается с `~` и должен обрабатываться как обычный.
/// `Ok(Some(PathBuf))` — путь внутри каталога данных (`~/.fastinit/...`).
/// `Err(())` — путь с `~`, но не в каталог данных: вычислять его должен
/// вызывающий, потому что домашний каталог — это отдельное понятие.
fn split_tilde(raw: &str) -> Option<(bool, PathBuf)> {
    let raw = raw.trim();
    let rest = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))?;
    let rest = rest.replace('\\', "/");
    if rest == ".fastinit" {
        return Some((true, PathBuf::new()));
    }
    if let Some(tail) = rest.strip_prefix(".fastinit/") {
        return Some((true, PathBuf::from(tail)));
    }
    Some((false, PathBuf::from(rest)))
}

/// Write a small text file atomically (best effort on Windows).
pub fn write_atomic(path: &std::path::Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp-{}",
        path.extension().and_then(|s| s.to_str()).unwrap_or("tmp"),
        std::process::id()
    ));
    std::fs::write(&tmp, content)?;
    if path.exists() {
        // std::fs::rename cannot replace an existing file on Windows.
        if cfg!(windows) {
            if let Err(e) = std::fs::remove_file(path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.into());
            }
        }
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

pub fn blobs_dir() -> Result<PathBuf> {
    Ok(fastinit_home()?.join("blobs"))
}

pub fn toolchains_dir() -> Result<PathBuf> {
    Ok(fastinit_home()?.join("toolchains"))
}

pub fn recipes_dir() -> Result<PathBuf> {
    Ok(fastinit_home()?.join("recipes"))
}

pub fn profiles_dir() -> Result<PathBuf> {
    Ok(fastinit_home()?.join("profiles"))
}

pub fn groups_dir() -> Result<PathBuf> {
    Ok(fastinit_home()?.join("groups"))
}

pub fn downloads_dir() -> Result<PathBuf> {
    Ok(fastinit_home()?.join("downloads"))
}

pub fn db_path() -> Result<PathBuf> {
    Ok(fastinit_home()?.join("fastinit.db"))
}

pub fn config_path() -> Result<PathBuf> {
    Ok(fastinit_home()?.join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Разбор `~`: каталог данных против домашнего каталога.
    ///
    /// Тест чистый — не трогает файловую систему, поэтому проходит и там, где
    /// профиль недоступен на запись.
    #[test]
    fn splits_tilde_paths() {
        assert_eq!(
            split_tilde("~/.fastinit/blobs"),
            Some((true, PathBuf::from("blobs")))
        );
        assert_eq!(
            split_tilde("~\\.fastinit\\blobs"),
            Some((true, PathBuf::from("blobs")))
        );
        assert_eq!(split_tilde("~/.fastinit"), Some((true, PathBuf::new())));
        assert_eq!(split_tilde("~/docs"), Some((false, PathBuf::from("docs"))));
        // Без завершающего слэша `~` разбирается отдельной ветвью.
        assert_eq!(split_tilde("~"), None);
        // Обычный путь — не наш случай.
        assert_eq!(split_tilde("/usr/bin"), None);
        assert_eq!(split_tilde("C:\\tools"), None);
    }

    /// `~/.fastinit/...` ведёт в каталог данных, остальные `~` — в домашний.
    #[test]
    fn expands_tilde_to_expected_base() {
        let data = fastinit_home().expect("каталог данных");
        let home = home_dir().expect("домашний каталог");

        assert_eq!(
            expand_tilde("~/.fastinit/blobs").expect("expand"),
            data.join("blobs")
        );
        assert_eq!(expand_tilde("~/docs").expect("expand"), home.join("docs"));
        assert_eq!(expand_tilde("~").expect("expand"), home);
    }

    /// Абсолютный путь используется как есть.
    #[test]
    fn keeps_absolute_paths() {
        let abs = std::env::temp_dir().join("fastinit-abs-probe");
        assert_eq!(expand_tilde(&abs.to_string_lossy()).expect("expand"), abs);
    }

    /// Каталог данных обязан быть доступен на запись, иначе запуск бессмыслен.
    #[test]
    fn data_dir_is_writable() {
        let home = fastinit_home().expect("каталог данных");
        let probe = home.join(".write-probe");
        std::fs::write(&probe, b"ok").expect("запись в каталог данных");
        let _ = std::fs::remove_file(&probe);
    }

    /// Существующий, но недоступный на запись `~/.fastinit` не должен выбираться.
    #[test]
    fn skips_unwritable_candidate() {
        let dir = crate::test_scratch("paths-skip");
        // Путь внутри обычного файла создать нельзя — это эмуляция
        // недоступного на запись каталога.
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"not a dir").expect("write blocker");
        assert!(
            create_writable_dir(&blocker.join("child")).is_err(),
            "вложенный путь внутри файла должен быть нерабочим"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

use anyhow::{anyhow, Context, Result};
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::db::Db;
use crate::paths;

#[derive(Debug, Clone)]
pub struct BundleOptions {
    pub output_path: Option<PathBuf>,
    pub include_unused_blobs: bool,
    pub include_toolchains: bool,
    pub include_binary: bool,
    pub format: Option<BundleFormat>,
}

impl Default for BundleOptions {
    fn default() -> Self {
        Self {
            output_path: None,
            include_unused_blobs: true,
            include_toolchains: true,
            include_binary: true,
            format: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BundleFormat {
    TarGz,
    Zip,
}

impl BundleFormat {
    pub fn extension(self) -> &'static str {
        match self {
            BundleFormat::TarGz => "tar.gz",
            BundleFormat::Zip => "zip",
        }
    }

    pub fn detect_default() -> Self {
        if cfg!(windows) {
            BundleFormat::Zip
        } else {
            BundleFormat::TarGz
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleReport {
    pub output_path: PathBuf,
    pub format: BundleFormat,
    pub total_size: u64,
    pub blob_count: usize,
    pub blob_size: u64,
    pub toolchain_count: usize,
    pub toolchain_size: u64,
    pub binary_size: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct BundleManifest {
    fastinit_version: String,
    created_at: String,
    platform: String,
    format: String,
    contents: BundleContents,
}

#[derive(Debug, Serialize, Deserialize)]
struct BundleContents {
    blobs: usize,
    toolchains: usize,
    profiles: usize,
    recipes: usize,
    groups: usize,
    binary_bytes: u64,
}

struct BundleEntry {
    source: EntrySource,
    dest_path: String,
    mode: u32,
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

enum EntrySource {
    File(PathBuf),
    Bytes(Vec<u8>),
}

impl BundleEntry {
    fn from_file(path: &Path, dest: String, mode: u32) -> Result<Self> {
        if !path.exists() {
            return Err(anyhow!("Файл не найден: {}", path.display()));
        }
        Ok(Self {
            source: EntrySource::File(path.to_path_buf()),
            dest_path: dest,
            mode,
        })
    }

    fn from_bytes(bytes: Vec<u8>, dest: String, mode: u32) -> Self {
        Self {
            source: EntrySource::Bytes(bytes),
            dest_path: dest,
            mode,
        }
    }

    fn size(&self) -> Result<u64> {
        match &self.source {
            EntrySource::File(p) => Ok(fs::metadata(p)?.len()),
            EntrySource::Bytes(b) => Ok(b.len() as u64),
        }
    }

    fn reader(&self) -> Result<Box<dyn Read + '_>> {
        match &self.source {
            EntrySource::File(p) => Ok(Box::new(fs::File::open(p)?)),
            EntrySource::Bytes(b) => Ok(Box::new(std::io::Cursor::new(b.as_slice()))),
        }
    }
}

/// Resolve fastinit binary path:
/// 1. FASTINIT_BINARY env var (override)
/// 2. sibling of current_exe with same name (release layout)
/// 3. current_exe (dev / debug layout)
pub fn resolve_binary() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("FASTINIT_BINARY") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }

    let name = if cfg!(windows) {
        "fastinit.exe"
    } else {
        "fastinit"
    };

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if exe.is_file() {
            return Some(exe);
        }
    }
    None
}

pub fn create_bundle(db: &Db, options: BundleOptions) -> Result<BundleReport> {
    let format = options.format.unwrap_or_else(BundleFormat::detect_default);
    let fastinit_home = paths::fastinit_home()?;
    let timestamp = timestamp_now();
    let output_path = match options.output_path {
        Some(p) => p,
        None => {
            let dir = fastinit_home.join("bundles");
            fs::create_dir_all(&dir)?;
            dir.join(format!(
                "fastinit-bundle-{}.{}",
                timestamp,
                format.extension()
            ))
        }
    };
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    // Collect first, then write; keep the temp DB cleanup guaranteed.

    let mut entries: Vec<BundleEntry> = Vec::new();

    // Binary
    let mut binary_size = 0u64;
    if options.include_binary {
        if let Some(exe) = resolve_binary() {
            if let Ok(meta) = fs::metadata(&exe) {
                binary_size = meta.len();
                let name = if cfg!(windows) {
                    "fastinit.exe"
                } else {
                    "fastinit"
                };
                entries.push(BundleEntry::from_file(
                    &exe,
                    format!("fastinit/bin/{}", name),
                    0o755,
                )?);
            }
        }
    }

    let (blob_count, blob_size) = collect_blobs(
        db,
        &fastinit_home,
        options.include_unused_blobs,
        &mut entries,
    )?;

    let (toolchain_count, toolchain_size) = if options.include_toolchains {
        collect_dir(
            &fastinit_home.join("toolchains"),
            "fastinit/toolchains",
            &mut entries,
        )?
    } else {
        (0, 0)
    };

    let config_path = fastinit_home.join("config.toml");
    if config_path.exists() {
        entries.push(BundleEntry::from_file(
            &config_path,
            "fastinit/config.toml".into(),
            0o644,
        )?);
    }
    // Snapshot the database instead of copying the live file: committed pages
    // may still be in the journal, and the copy would be inconsistent.
    let db_dest = fastinit_home.join("bundles").join(format!(
        ".fastinit-db-{}-{}.tmp",
        timestamp,
        std::process::id()
    ));
    db.backup_to(&db_dest)?;
    let _db_guard = TempFileGuard(db_dest.clone());
    entries.push(BundleEntry::from_file(
        &db_dest,
        "fastinit/fastinit.db".into(),
        0o644,
    )?);

    let (profiles, _) = collect_dir(
        &fastinit_home.join("profiles"),
        "fastinit/profiles",
        &mut entries,
    )?;
    let (recipes, _) = collect_dir(
        &fastinit_home.join("recipes"),
        "fastinit/recipes",
        &mut entries,
    )?;
    let (groups, _) = collect_dir(
        &fastinit_home.join("groups"),
        "fastinit/groups",
        &mut entries,
    )?;

    entries.push(BundleEntry::from_bytes(
        INSTALL_SH.as_bytes().to_vec(),
        "install.sh".into(),
        0o755,
    ));
    entries.push(BundleEntry::from_bytes(
        INSTALL_PS1.as_bytes().to_vec(),
        "install.ps1".into(),
        0o644,
    ));
    entries.push(BundleEntry::from_bytes(
        README_TXT.as_bytes().to_vec(),
        "README.txt".into(),
        0o644,
    ));
    entries.push(BundleEntry::from_bytes(
        format!("fastinit bundle {}\n", crate::VERSION).into_bytes(),
        "VERSION".into(),
        0o644,
    ));

    let manifest = BundleManifest {
        fastinit_version: crate::VERSION.to_string(),
        created_at: timestamp.clone(),
        platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        format: format!("{:?}", format),
        contents: BundleContents {
            blobs: blob_count,
            toolchains: toolchain_count,
            profiles,
            recipes,
            groups,
            binary_bytes: binary_size,
        },
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)?;
    entries.push(BundleEntry::from_bytes(
        manifest_json.into_bytes(),
        "manifest.json".into(),
        0o644,
    ));

    match format {
        BundleFormat::TarGz => write_tar_gz(&output_path, &entries)?,
        BundleFormat::Zip => write_zip(&output_path, &entries)?,
    }

    let sha256 = sha256_file(&output_path)?;
    let total_size = fs::metadata(&output_path)?.len();

    Ok(BundleReport {
        output_path,
        format,
        total_size,
        blob_count,
        blob_size,
        toolchain_count,
        toolchain_size,
        binary_size,
        sha256,
    })
}

fn collect_blobs(
    db: &Db,
    fastinit_home: &Path,
    include_unused: bool,
    entries: &mut Vec<BundleEntry>,
) -> Result<(usize, u64)> {
    let blobs_dir = fastinit_home.join("blobs");
    if !blobs_dir.exists() {
        return Ok((0, 0));
    }
    let used: HashSet<String> = if include_unused {
        HashSet::new()
    } else {
        db.used_blobs()?
    };

    let mut count = 0usize;
    let mut total = 0u64;
    for prefix_entry in fs::read_dir(&blobs_dir)? {
        let prefix_entry = prefix_entry?;
        let prefix_path = prefix_entry.path();
        if !prefix_path.is_dir() {
            continue;
        }
        let prefix_name = prefix_entry.file_name().to_string_lossy().to_string();
        for blob_entry in fs::read_dir(&prefix_path)? {
            let blob_entry = blob_entry?;
            let blob_path = blob_entry.path();
            if !blob_path.is_file() {
                continue;
            }
            let sha = blob_entry.file_name().to_string_lossy().to_string();
            if !include_unused && !used.contains(&sha) {
                continue;
            }
            let meta = blob_entry.metadata()?;
            let dest = format!("fastinit/blobs/{}/{}", prefix_name, sha);
            entries.push(BundleEntry::from_file(&blob_path, dest, 0o644)?);
            count += 1;
            total += meta.len();
        }
    }
    Ok((count, total))
}

fn collect_dir(
    src: &Path,
    dest_prefix: &str,
    entries: &mut Vec<BundleEntry>,
) -> Result<(usize, u64)> {
    if !src.exists() {
        return Ok((0, 0));
    }
    let mut count = 0usize;
    let mut total = 0u64;
    walk_dir(src, src, dest_prefix, &mut count, &mut total, entries)?;
    Ok((count, total))
}

fn walk_dir(
    root: &Path,
    current: &Path,
    dest_prefix: &str,
    count: &mut usize,
    total: &mut u64,
    entries: &mut Vec<BundleEntry>,
) -> Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let meta = entry.metadata()?;
        let rel = path
            .strip_prefix(root)?
            .to_string_lossy()
            .replace('\\', "/");
        let dest = format!("{}/{}", dest_prefix, rel);
        if meta.is_dir() {
            walk_dir(root, &path, dest_prefix, count, total, entries)?;
        } else if meta.is_file() {
            let size = meta.len();
            let mode = default_mode_for(&path);
            entries.push(BundleEntry::from_file(&path, dest, mode)?);
            *count += 1;
            *total += size;
        }
    }
    Ok(())
}

fn default_mode_for(path: &Path) -> u32 {
    if is_executable(path) {
        0o755
    } else {
        0o644
    }
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            return meta.permissions().mode() & 0o111 != 0;
        }
    }
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        if matches!(
            ext.to_lowercase().as_str(),
            "exe" | "bat" | "cmd" | "com"
        ) {
            return true;
        }
    }
    false
}

fn write_tar_gz(path: &Path, entries: &[BundleEntry]) -> Result<()> {
    let tmp_path = bundle_tmp_path(path);
    let file = fs::File::create(&tmp_path).with_context(|| format!("Создание {}", tmp_path.display()))?;
    let encoder = GzEncoder::new(file, Compression::default());
    let mut builder = tar::Builder::new(encoder);

    for entry in entries {
        let size = entry.size()?;
        let mut header = tar::Header::new_gnu();
        header.set_size(size);
        header.set_mode(entry.mode);
        header.set_mtime(current_unix_time());
        header.set_cksum();
        let mut reader = entry.reader()?;
        builder
            .append_data(&mut header, &entry.dest_path, &mut reader)
            .with_context(|| format!("Добавление {} в архив", entry.dest_path))?;
    }

    let encoder = builder.into_inner().context("Завершение tar")?;
    let mut file = encoder.finish().context("Завершение gzip")?;
    file.flush()?;
    drop(file);
    finish_bundle_tmp(&tmp_path, path)?;
    Ok(())
}

fn write_zip(path: &Path, entries: &[BundleEntry]) -> Result<()> {
    let tmp_path = bundle_tmp_path(path);
    let file = fs::File::create(&tmp_path).with_context(|| format!("Создание {}", tmp_path.display()))?;
    let mut zip = zip::ZipWriter::new(file);

    for entry in entries {
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(entry.mode);
        zip.start_file(&entry.dest_path, opts)
            .with_context(|| format!("Добавление {} в архив", entry.dest_path))?;
        let mut reader = entry.reader()?;
        std::io::copy(&mut reader, &mut zip)?;
    }
    zip.finish().context("Завершение zip")?;
    finish_bundle_tmp(&tmp_path, path)?;
    Ok(())
}

fn bundle_tmp_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(format!(".tmp-{}", std::process::id()));
    path.with_file_name(name)
}

fn finish_bundle_tmp(tmp: &Path, dest: &Path) -> Result<()> {
    if dest.exists() {
        fs::remove_file(dest).with_context(|| format!("Замена {}", dest.display()))?;
    }
    fs::rename(tmp, dest).with_context(|| format!("Сохранение {}", dest.display()))?;
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn timestamp_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{}", secs)
}

fn current_unix_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

const INSTALL_SH: &str = r#"#!/bin/sh
set -e

DEST="${HOME}/.fastinit"
BUNDLE_DIR="$(cd "$(dirname "$0")" && pwd)"

if [ ! -d "${BUNDLE_DIR}/fastinit" ]; then
    echo "Не найден каталог fastinit/ рядом с install.sh"
    exit 1
fi

if [ -d "${DEST}" ]; then
    echo "Каталог ${DEST} уже существует."
    printf "Перезаписать? [y/N]: "
    read answer
    case "$answer" in
        [yY]*) ;;
        *) echo "Отменено."; exit 0 ;;
    esac
    BACKUP="${DEST}.bak.$(date +%s)"
    mv "${DEST}" "${BACKUP}"
    echo "Старое сохранено: ${BACKUP}"
fi

mkdir -p "${DEST}"
cp -r "${BUNDLE_DIR}/fastinit/." "${DEST}/"

if [ -f "${DEST}/bin/fastinit" ]; then
    chmod +x "${DEST}/bin/fastinit"
fi

if [ -d "${DEST}/toolchains" ]; then
    find "${DEST}/toolchains" -type f -path "*/bin/*" -exec chmod +x {} \; 2>/dev/null || true
fi

echo ""
echo "Готово. Установлено в ${DEST}"
echo ""
echo "Добавьте в PATH:"
echo "    export PATH=\"${DEST}/bin:\$PATH\""
echo ""
echo "Затем:"
echo "    fastinit list"
echo "    eval \"\$(fastinit profile env default)\""
"#;

const INSTALL_PS1: &str = r#"$ErrorActionPreference = "Stop"

$Dest = Join-Path $env:USERPROFILE ".fastinit"
$BundleDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$Payload = Join-Path $BundleDir "fastinit"

if (-not (Test-Path $Payload)) {
    Write-Host "Не найден каталог fastinit/ рядом с install.ps1" -ForegroundColor Red
    exit 1
}

if (Test-Path $Dest) {
    Write-Host "Каталог $Dest уже существует." -ForegroundColor Yellow
    $answer = Read-Host "Перезаписать? [y/N]"
    if ($answer -ne "y" -and $answer -ne "Y") {
        Write-Host "Отменено."
        exit 0
    }
    $backup = "$Dest.bak.$(Get-Date -Format 'yyyyMMddHHmmss')"
    Move-Item $Dest $backup
    Write-Host "Старое сохранено: $backup"
}

New-Item -ItemType Directory -Force -Path $Dest | Out-Null
Copy-Item -Recurse -Force "$Payload\*" $Dest

Write-Host ""
Write-Host "Готово. Установлено в $Dest" -ForegroundColor Green
Write-Host ""
Write-Host "Добавьте в PATH:"
Write-Host "    `$env:PATH = `"$Dest\bin;`$env:PATH`""
Write-Host ""
Write-Host "Затем:"
Write-Host "    fastinit list"
Write-Host "    fastinit profile env default"
"#;

const README_TXT: &str = r#"FASTINIT BUNDLE
===============

Это переносной fast-installer: всё окружение (бинарник, кеш, тулчейны,
профили) упаковано в один архив.

УСТАНОВКА
---------
Linux / macOS:
    tar xzf fastinit-bundle-*.tar.gz
    cd <распакованная_папка>
    sh install.sh

Windows (PowerShell):
    Expand-Archive fastinit-bundle-*.zip -DestinationPath fastinit-bundle
    cd fastinit-bundle
    .\install.ps1

Скрипт распакует всё в ~/.fastinit/ (или %USERPROFILE%\.fastinit\).
Если там уже было что-то - предложит перезаписать и сохранит бэкап.

ПОСЛЕ УСТАНОВКИ
---------------
1. Добавьте ~/.fastinit/bin в PATH
2. Проверьте:  fastinit list
3. Активируйте окружение:  eval "$(fastinit profile env default)"

ЧТО ВНУТРИ
----------
- fastinit/bin/        - сам бинарник fastinit
- fastinit/blobs/      - кеш загруженных архивов
- fastinit/toolchains/ - распакованные тулчейны
- fastinit/profiles/   - профили
- fastinit/recipes/    - рецепты (в т.ч. пользовательские)
- fastinit/groups/     - группы
- fastinit/config.toml - настройки
- fastinit/fastinit.db - база данных (метаданные кеша и тулчейнов)

Полностью автономный офлайн-инсталлер: ничего не качается из интернета.
"#;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::cache::{Cache, FetchedBlob, ProgressFn};
use crate::paths;
use crate::recipe::{current_platform, Asset, Meta, Probe, Recipe, VersionEntry};

#[derive(Debug, Clone)]
pub struct AddOptions {
    pub name: String,
    pub url: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AddOutcome {
    pub recipe_name: String,
    pub recipe_path: PathBuf,
    pub version: String,
    pub asset_url: String,
    pub sha256: String,
    pub downloaded_size: u64,
    pub was_github: bool,
    pub from_cache: bool,
    pub strip_root: Option<String>,
}

pub async fn add_from_url(
    opts: AddOptions,
    cache: &Cache,
    progress: Option<ProgressFn>,
) -> Result<AddOutcome> {
    let name = opts.name.trim().to_lowercase();
    validate_recipe_name(&name)?;

    let platform = current_platform();
    let (version, asset_url, was_github) = if is_github_repo(&opts.url) {
        let gh = fetch_github_release(&opts.url, opts.version.as_deref()).await?;
        let asset = pick_github_asset(&gh.assets, platform).ok_or_else(|| {
            let names: Vec<&str> = gh.assets.iter().map(|a| a.name.as_str()).collect();
            anyhow!(
                "В релизе {} не найден ассет для платформы {}.\n\
                 Доступные ассеты: {}",
                gh.tag_name,
                platform,
                names.join(", ")
            )
        })?;
        (
            normalize_version(&gh.tag_name),
            asset.browser_download_url.clone(),
            true,
        )
    } else {
        let v = opts.version.clone().unwrap_or_else(|| "latest".to_string());
        (v, opts.url.clone(), false)
    };

    let blob = fetch_blob_for_add(cache, &asset_url, progress).await?;

    let archive_kind = guess_archive_kind(&asset_url);
    if !is_archive_kind(archive_kind) {
        bail!(
            "Не удалось определить формат архива по URL: {}\n\
             Поддерживаются: .zip, .tar, .tar.gz, .tgz, .tar.xz, .txz, .tar.zst",
            asset_url
        );
    }
    let strip_root = detect_strip_root(&blob.path, archive_kind);

    let mut versions = BTreeMap::new();
    versions.insert(
        version.clone(),
        VersionEntry {
            asset: vec![Asset {
                platform: platform.to_string(),
                url: asset_url.clone(),
                sha256: blob.sha256.clone(),
                archive: archive_kind.to_string(),
                strip_root: strip_root.clone(),
            }],
        },
    );

    let recipe = Recipe {
        meta: Meta {
            name: name.clone(),
            display_name: name.clone(),
            description: format!(
                "Добавлен пользователем ({})",
                if was_github { "github" } else { "direct" }
            ),
            homepage: opts.url.clone(),
            source: Some("user".to_string()),
        },
        probe: Some(Probe {
            commands: vec![format!("{} --version", name)],
            version_regex: "v?(\\d+\\.\\d+\\.\\d+)".to_string(),
            min_version: None,
        }),
        versions,
        env: BTreeMap::new(),
        path_prepend: vec![
            "{install_dir}/bin".to_string(),
            "{install_dir}".to_string(),
        ],
    };

    let recipe_path = save_user_recipe(&recipe)?;

    Ok(AddOutcome {
        recipe_name: name,
        recipe_path,
        version,
        asset_url,
        sha256: blob.sha256,
        downloaded_size: blob.size,
        was_github,
        from_cache: blob.from_cache,
        strip_root,
    })
}

pub fn save_user_recipe(recipe: &Recipe) -> Result<PathBuf> {
    let dir = paths::recipes_dir()?;
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.toml", recipe.meta.name));
    let content = toml::to_string_pretty(recipe)
        .with_context(|| format!("Сериализация рецепта {}", recipe.meta.name))?;
    std::fs::write(&path, content).with_context(|| format!("Запись {}", path.display()))?;
    Ok(path)
}

pub fn delete_user_recipe(name: &str) -> Result<bool> {
    let path = user_recipe_path(name)?;
    if path.exists() {
        std::fs::remove_file(&path).with_context(|| format!("Удаление {}", path.display()))?;
        return Ok(true);
    }
    Ok(false)
}

pub fn user_recipe_path(name: &str) -> Result<PathBuf> {
    validate_recipe_name(name)?;
    Ok(paths::recipes_dir()?.join(format!("{}.toml", name)))
}

pub fn validate_recipe_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("Имя не может быть пустым");
    }
    if name.len() > 64 {
        bail!("Имя слишком длинное (максимум 64 символа)");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("Имя может содержать только [a-z0-9_-]");
    }
    Ok(())
}

fn is_github_repo(url: &str) -> bool {
    let trimmed = url.trim_end_matches('/');
    let rest = if let Some(r) = trimmed.strip_prefix("https://github.com/") {
        r
    } else if let Some(r) = trimmed.strip_prefix("http://github.com/") {
        r
    } else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    parts.len() == 2
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

async fn fetch_github_release(repo_url: &str, version: Option<&str>) -> Result<GhRelease> {
    let trimmed = repo_url.trim_end_matches('/');
    let slug = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .ok_or_else(|| anyhow!("Не GitHub URL: {}", repo_url))?;
    let api_url = match version {
        Some(v) => format!("https://api.github.com/repos/{}/releases/tags/{}", slug, v),
        None => format!("https://api.github.com/repos/{}/releases/latest", slug),
    };
    let client = reqwest::Client::builder()
        .user_agent(format!("fastinit/{}", crate::VERSION))
        .build()
        .context("Создание HTTP-клиента")?;
    let resp = client
        .get(&api_url)
        .send()
        .await
        .with_context(|| format!("GET {}", api_url))?;
    if !resp.status().is_success() {
        bail!(
            "GitHub API {} на {}\nВозможно репозиторий не существует или нет релизов.",
            resp.status(),
            api_url
        );
    }
    let release: GhRelease = resp
        .json()
        .await
        .with_context(|| format!("Парсинг ответа GitHub API для {}", slug))?;
    Ok(release)
}

fn normalize_version(tag: &str) -> String {
    tag.trim_start_matches('v').trim_start_matches('V').to_string()
}

fn pick_github_asset<'a>(assets: &'a [GhAsset], platform: &str) -> Option<&'a GhAsset> {
    let matcher: fn(&str) -> bool = match platform {
        "linux-x86_64" => |n| {
            n.contains("linux")
                && (n.contains("x86_64") || n.contains("amd64") || n.contains("x64"))
        },
        "linux-aarch64" => |n| {
            n.contains("linux") && (n.contains("aarch64") || n.contains("arm64"))
        },
        "darwin-x86_64" => |n| {
            (n.contains("darwin") || n.contains("macos") || n.contains("osx"))
                && (n.contains("x86_64") || n.contains("amd64") || n.contains("x64"))
        },
        "darwin-aarch64" => |n| {
            (n.contains("darwin") || n.contains("macos") || n.contains("osx"))
                && (n.contains("aarch64") || n.contains("arm64"))
        },
        "windows-x86_64" => |n| {
            (n.contains("windows") || n.contains("win"))
                && (n.contains("x86_64") || n.contains("amd64") || n.contains("x64"))
        },
        "windows-aarch64" => |n| {
            (n.contains("windows") || n.contains("win"))
                && (n.contains("aarch64") || n.contains("arm64"))
        },
        _ => |_| false,
    };

    let archive_and_match = |a: &&GhAsset| {
        let n = a.name.to_lowercase();
        is_archive(&n) && matcher(&n)
    };

    if let Some(a) = assets.iter().find(archive_and_match) {
        return Some(a);
    }

    let platform_token = platform.split('-').next().unwrap_or("");
    assets.iter().find(|a| {
        let n = a.name.to_lowercase();
        is_archive(&n) && !platform_token.is_empty() && n.contains(platform_token)
    })
}

fn is_archive(name: &str) -> bool {
    name.ends_with(".tar.gz")
        || name.ends_with(".tgz")
        || name.ends_with(".tar.xz")
        || name.ends_with(".txz")
        || name.ends_with(".tar.zst")
        || name.ends_with(".zip")
        || name.ends_with(".tar")
}

fn is_archive_kind(kind: &str) -> bool {
    matches!(kind, "zip" | "tar" | "tar.gz" | "tar.xz" | "tar.zst")
}

fn guess_archive_kind(url: &str) -> &'static str {
    let u = url.to_lowercase();
    if u.ends_with(".zip") {
        "zip"
    } else if u.ends_with(".tar.gz") || u.ends_with(".tgz") {
        "tar.gz"
    } else if u.ends_with(".tar.xz") || u.ends_with(".txz") {
        "tar.xz"
    } else if u.ends_with(".tar.zst") {
        "tar.zst"
    } else {
        "tar"
    }
}

async fn fetch_blob_for_add(
    cache: &Cache,
    asset_url: &str,
    progress: Option<ProgressFn>,
) -> Result<FetchedBlob> {
    if asset_url.starts_with("http://") || asset_url.starts_with("https://") {
        cache.fetch(asset_url, None, progress).await
    } else {
        let path_str = asset_url.strip_prefix("file://").unwrap_or(asset_url);
        let path = Path::new(path_str);
        if !path.exists() {
            bail!("Локальный файл не найден: {}", path.display());
        }
        let mut file = std::fs::File::open(path)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 65536];
        let mut size = 0u64;
        loop {
            let n = std::io::Read::read(&mut file, &mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            size += n as u64;
        }
        let sha256 = hex::encode(hasher.finalize());
        let dest = cache.blob_path(&sha256);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if !dest.exists() {
            let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
            std::fs::copy(path, &tmp)?;
            if let Err(e) = std::fs::rename(&tmp, &dest) {
                let _ = std::fs::remove_file(&tmp);
                if !dest.exists() {
                    return Err(e.into());
                }
            }
        }
        drop(file);
        cache.record_blob(&sha256, asset_url, size as i64)?;
        Ok(FetchedBlob {
            sha256,
            path: dest,
            size,
            from_cache: false,
        })
    }
}

fn detect_strip_root(archive_path: &Path, kind: &str) -> Option<String> {
    if kind == "zip" {
        detect_strip_root_zip(archive_path)
    } else {
        detect_strip_root_tar(archive_path, kind)
    }
}

fn detect_strip_root_zip(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let mut first: Option<String> = None;
    for i in 0..zip.len().min(200) {
        let entry = zip.by_index(i).ok()?;
        let name = entry.name().to_string();
        let name = name.trim_start_matches("./").trim_start_matches('/');
        if name.is_empty() {
            continue;
        }
        if !name.contains('/') {
            return None;
        }
        let root = match name.split('/').next() {
            Some(r) if !r.is_empty() => r.to_string(),
            _ => continue,
        };
        match &first {
            None => first = Some(root),
            Some(f) if *f == root => continue,
            Some(_) => return None,
        }
    }
    first
}

fn detect_strip_root_tar(path: &Path, kind: &str) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let reader: Box<dyn std::io::Read> = match kind {
        "tar" => Box::new(file),
        "tar.gz" | "tgz" => Box::new(flate2::read::MultiGzDecoder::new(file)),
        "tar.xz" | "txz" => Box::new(xz2::read::XzDecoder::new(file)),
        "tar.zst" => Box::new(zstd::stream::read::Decoder::new(file).ok()?),
        _ => return None,
    };
    let mut tar = tar::Archive::new(reader);
    let entries = tar.entries().ok()?;
    let mut first: Option<String> = None;
    for entry in entries.take(200) {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => break,
        };
        let path_buf = match entry.path() {
            Ok(p) => p.to_path_buf(),
            Err(_) => continue,
        };
        let name = path_buf.to_string_lossy().to_string();
        let name = name.trim_start_matches("./").trim_start_matches('/');
        if name.is_empty() {
            continue;
        }
        if !name.contains('/') {
            return None;
        }
        let root = match name.split('/').next() {
            Some(r) if !r.is_empty() => r.to_string(),
            _ => continue,
        };
        match &first {
            None => first = Some(root),
            Some(f) if *f == root => continue,
            Some(_) => return None,
        }
    }
    first
}

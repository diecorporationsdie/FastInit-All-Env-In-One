use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cache::{Cache, FetchedBlob, ProgressFn};
use crate::db::Db;
use crate::paths;
use crate::recipe::{current_platform, RecipeRegistry};

#[derive(Clone)]
pub struct Installer {
    cache: Arc<Cache>,
    db: Arc<Db>,
    registry: Arc<RecipeRegistry>,
}

pub struct InstalledToolchain {
    pub name: String,
    pub version: String,
    pub install_dir: PathBuf,
    pub blob_sha256: String,
}

impl Installer {
    pub fn new(cache: Arc<Cache>, db: Arc<Db>, registry: Arc<RecipeRegistry>) -> Self {
        Self { cache, db, registry }
    }

    pub async fn install(
        &self,
        name: &str,
        version: Option<&str>,
        progress: Option<ProgressFn>,
        skip_verify: bool,
    ) -> Result<InstalledToolchain> {
        let recipe = self
            .registry
            .get(name)
            .ok_or_else(|| anyhow!("Рецепт '{}' не найден", name))?;

        let version = match version {
            Some(v) => v.to_string(),
            None => recipe
                .latest_version()
                .ok_or_else(|| anyhow!("В рецепте '{}' не указано ни одной версии", name))?
                .to_string(),
        };

        let platform = current_platform();
        let asset = recipe
            .asset_for_platform(&version, platform)
            .ok_or_else(|| {
                anyhow!(
                    "Нет ассета для '{}' версии {} на платформе {}",
                    name,
                    version,
                    platform
                )
            })?;

        let has_real_sha = !asset.sha256.is_empty() && asset.sha256 != "PLACEHOLDER";
        if !has_real_sha && !skip_verify {
            tracing::warn!(
                "sha256 не указан для {}@{} — скачиваем без проверки",
                name,
                version
            );
        }

        let expected_sha = if has_real_sha && !skip_verify {
            Some(asset.sha256.as_str())
        } else {
            None
        };

        let blob = self.cache.fetch(&asset.url, expected_sha, progress).await?;

        let install_dir = paths::toolchains_dir()?.join(name).join(&version);
        if install_dir.exists() {
            std::fs::remove_dir_all(&install_dir).ok();
        }
        std::fs::create_dir_all(&install_dir)?;

        let archive_type = detect_archive(&asset.url, &asset.archive);
        extract(
            &blob.path,
            &install_dir,
            archive_type,
            asset.strip_root.as_deref(),
        )?;

        self.db.insert_toolchain(
            name,
            &version,
            &install_dir.to_string_lossy(),
            &blob.sha256,
        )?;

        Ok(InstalledToolchain {
            name: name.to_string(),
            version,
            install_dir,
            blob_sha256: blob.sha256,
        })
    }

    pub async fn cache_only(
        &self,
        name: &str,
        version: Option<&str>,
        progress: Option<ProgressFn>,
    ) -> Result<FetchedBlob> {
        let recipe = self
            .registry
            .get(name)
            .ok_or_else(|| anyhow!("Рецепт '{}' не найден", name))?;
        let version = match version {
            Some(v) => v.to_string(),
            None => recipe
                .latest_version()
                .ok_or_else(|| anyhow!("В рецепте '{}' не указано ни одной версии", name))?
                .to_string(),
        };
        let platform = current_platform();
        let asset = recipe
            .asset_for_platform(&version, platform)
            .ok_or_else(|| {
                anyhow!(
                    "Нет ассета для '{}' версии {} на платформе {}",
                    name,
                    version,
                    platform
                )
            })?;
        let has_real_sha = !asset.sha256.is_empty() && asset.sha256 != "PLACEHOLDER";
        let expected_sha = if has_real_sha {
            Some(asset.sha256.as_str())
        } else {
            None
        };
        self.cache.fetch(&asset.url, expected_sha, progress).await
    }

    pub async fn uninstall(&self, name: &str, version: &str) -> Result<bool> {
        let row = self.db.find_toolchain(name, version)?;
        if row.is_some() {
            let p = paths::toolchains_dir()?.join(name).join(version);
            if p.exists() {
                std::fs::remove_dir_all(&p)
                    .with_context(|| format!("Удаление {}", p.display()))?;
            }
            self.db.delete_toolchain(name, version)?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[derive(Debug, Clone, Copy)]
enum ArchiveType {
    Tar,
    TarGz,
    TarXz,
    TarZst,
    Zip,
}

fn detect_archive(url: &str, hint: &str) -> ArchiveType {
    let h = hint.to_lowercase();
    match h.as_str() {
        "zip" => return ArchiveType::Zip,
        "tar.gz" | "tgz" => return ArchiveType::TarGz,
        "tar.xz" | "txz" => return ArchiveType::TarXz,
        "tar.zst" => return ArchiveType::TarZst,
        "tar" => return ArchiveType::Tar,
        _ => {}
    }
    let u = url.to_lowercase();
    if u.ends_with(".zip") {
        ArchiveType::Zip
    } else if u.ends_with(".tar.gz") || u.ends_with(".tgz") {
        ArchiveType::TarGz
    } else if u.ends_with(".tar.xz") || u.ends_with(".txz") {
        ArchiveType::TarXz
    } else if u.ends_with(".tar.zst") {
        ArchiveType::TarZst
    } else {
        ArchiveType::Tar
    }
}

fn extract(archive: &Path, dest: &Path, kind: ArchiveType, strip_root: Option<&str>) -> Result<()> {
    match kind {
        ArchiveType::Zip => extract_zip(archive, dest, strip_root),
        _ => extract_tar(archive, dest, kind, strip_root),
    }
}

fn extract_zip(archive: &Path, dest: &Path, strip_root: Option<&str>) -> Result<()> {
    let file = std::fs::File::open(archive)
        .with_context(|| format!("Открытие zip {}", archive.display()))?;
    let mut zip = zip::ZipArchive::new(file)
        .with_context(|| format!("Чтение zip {}", archive.display()))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let raw = entry.name().to_string();
        let Some(rel) = strip_root_path(&raw, strip_root) else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut f = std::fs::File::create(&out)?;
            std::io::copy(&mut entry, &mut f)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(mode) = entry.unix_mode() {
                    std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode))?;
                }
            }
        }
    }
    Ok(())
}

fn extract_tar(archive: &Path, dest: &Path, kind: ArchiveType, strip_root: Option<&str>) -> Result<()> {
    let file = std::fs::File::open(archive)
        .with_context(|| format!("Открытие архива {}", archive.display()))?;
    let reader: Box<dyn std::io::Read> = match kind {
        ArchiveType::Tar => Box::new(file),
        ArchiveType::TarGz => Box::new(flate2::read::MultiGzDecoder::new(file)),
        ArchiveType::TarXz => Box::new(xz2::read::XzDecoder::new(file)),
        ArchiveType::TarZst => Box::new(zstd::stream::read::Decoder::new(file)?),
        ArchiveType::Zip => unreachable!(),
    };
    let mut tar = tar::Archive::new(reader);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let raw = entry.path()?.to_string_lossy().to_string();
        let Some(rel) = strip_root_path(&raw, strip_root) else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = dest.join(&rel);
        if entry.header().entry_type().is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            entry.unpack(&out)?;
        }
    }
    Ok(())
}

fn strip_root_path(raw: &str, strip_root: Option<&str>) -> Option<PathBuf> {
    let raw = raw.trim_start_matches("./").trim_start_matches('/');
    if raw.is_empty() {
        return None;
    }
    match strip_root {
        Some(root) => {
            let mut parts: Vec<&str> = raw.split('/').collect();
            if parts.first().copied() == Some(root) {
                parts.remove(0);
                if parts.is_empty() {
                    return None;
                }
                Some(parts.iter().collect())
            } else {
                None
            }
        }
        None => Some(PathBuf::from(raw)),
    }
}

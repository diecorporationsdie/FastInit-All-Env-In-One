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

/// Build the install directory for a toolchain version, rejecting path
/// components that could escape `toolchains/`.
pub fn toolchain_install_dir(name: &str, version: &str) -> Result<PathBuf> {
    let safe = |s: &str| {
        !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', ':'])
    };
    if !safe(name) || !safe(version) {
        return Err(anyhow!("Некорректное имя тулчейна или версии"));
    }
    Ok(paths::toolchains_dir()?.join(name).join(version))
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

        let install_dir = toolchain_install_dir(name, &version)?;
        let archive_type = detect_archive(&asset.url, &asset.archive);

        // Extract into a sibling staging directory first. A failed extraction
        // must not destroy a previously working installation, and a running
        // executable must not block the update half-way.
        let staging_dir = paths::toolchains_dir()?
            .join(name)
            .join(format!(".staging-{}-{}", version, std::process::id()));
        // A concurrent install in the same process may use the same PID for a
        // different version; the suffix keeps them apart.
        if staging_dir.exists() {
            let _ = std::fs::remove_dir_all(&staging_dir);
        }
        std::fs::create_dir_all(&staging_dir)?;

        let extracted = extract(
            &blob.path,
            &staging_dir,
            archive_type,
            asset.strip_root.as_deref(),
        );
        if let Err(e) = extracted {
            let _ = std::fs::remove_dir_all(&staging_dir);
            return Err(e);
        }

        if install_dir.exists() {
            if let Err(e) = std::fs::remove_dir_all(&install_dir) {
                let _ = std::fs::remove_dir_all(&staging_dir);
                return Err(e).with_context(|| {
                    format!(
                        "Не удалось заменить установку {}. Возможно, файлы используются. \
                         Удаление: {}",
                        name,
                        install_dir.display()
                    )
                });
            }
        }
        if let Some(parent) = install_dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Err(e) = std::fs::rename(&staging_dir, &install_dir) {
            let _ = std::fs::remove_dir_all(&staging_dir);
            return Err(e).with_context(|| format!("Установка {}", install_dir.display()));
        }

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

    /// Return the asset URL and SHA for a specific toolchain version (or the
    /// latest one when `version` is `None`).
    pub fn asset_info(
        &self,
        name: &str,
        version: Option<&str>,
    ) -> Result<(String, String, String)> {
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
        let asset = recipe
            .asset_for_platform(&version, current_platform())
            .ok_or_else(|| {
                anyhow!(
                    "Нет ассета для '{}' версии {} на платформе {}",
                    name,
                    version,
                    current_platform()
                )
            })?;
        Ok((version, asset.url.clone(), asset.sha256.clone()))
    }

    pub async fn uninstall(&self, name: &str, version: &str) -> Result<bool> {
        self.uninstall_sync(name, version)
    }

    pub fn uninstall_sync(&self, name: &str, version: &str) -> Result<bool> {
        let row = self.db.find_toolchain(name, version)?;
        if row.is_some() {
            let p = toolchain_install_dir(name, version)?;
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
        } else if entry.unix_mode().map(|m| m & 0o170000 == 0o120000).unwrap_or(false) {
            continue;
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
        } else if entry.header().entry_type().is_symlink()
            || entry.header().entry_type().is_hard_link()
        {
            // Never create links from an archive; they can escape `dest`.
            continue;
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
    // Never let an archive entry escape the installation directory
    // ("../evil", absolute paths, drive prefixes).
    let mut safe = PathBuf::new();
    for part in raw.replace('\\', "/").split('/') {
        match part {
            "" | "." => continue,
            ".." => return None,
            _ => safe.push(part),
        }
    }
    if safe.as_os_str().is_empty() {
        return None;
    }
    match strip_root {
        Some(root) => {
            let root = root.replace('\\', "/");
            let root_parts: Vec<&str> = root
                .trim_start_matches("./")
                .trim_start_matches('/')
                .split('/')
                .filter(|p| !p.is_empty() && *p != ".")
                .collect();
            if root_parts.is_empty() {
                return Some(safe);
            }
            let safe_parts: Vec<String> = safe
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect();
            if safe_parts.len() <= root_parts.len() {
                return None;
            }
            if safe_parts
                .iter()
                .take(root_parts.len())
                .zip(root_parts.iter())
                .all(|(a, b)| a == b)
            {
                let rest: PathBuf = safe_parts[root_parts.len()..].iter().collect();
                if rest.as_os_str().is_empty() {
                    None
                } else {
                    Some(rest)
                }
            } else {
                None
            }
        }
        None => Some(safe),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_root_removes_nested_prefix() {
        let p = strip_root_path(
            "cmake-3.29.0-macos-universal/CMake.app/Contents/bin/cmake",
            Some("cmake-3.29.0-macos-universal/CMake.app/Contents"),
        );
        assert_eq!(p, Some(PathBuf::from("bin").join("cmake")));
    }

    #[test]
    fn strip_root_rejects_traversal() {
        assert!(strip_root_path("../evil", None).is_none());
        assert!(strip_root_path("root/../../evil", Some("root")).is_none());
        assert!(strip_root_path("a/../../evil", None).is_none());
    }

    #[test]
    fn strip_root_keeps_files_outside_prefix_out() {
        assert!(strip_root_path("root/keep", Some("root")).is_some());
        assert!(strip_root_path("other/file", Some("root")).is_none());
    }
}

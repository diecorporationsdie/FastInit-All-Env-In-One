use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::fs;
use tokio::io::AsyncWriteExt;

use crate::db::Db;
use crate::paths;
use crate::config::Config;

pub type ProgressFn = Arc<dyn Fn(u64, Option<u64>) + Send + Sync>;

pub struct Cache {
    root: PathBuf,
    db: Arc<Db>,
    client: reqwest::Client,
    /// Serializes downloads of the same artifact inside this process so
    /// parallel installs of the same toolchain do not race on the blob file.
    locks: std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

pub struct FetchedBlob {
    pub sha256: String,
    pub path: PathBuf,
    pub size: u64,
    pub from_cache: bool,
}

pub struct GcReport {
    pub removed: usize,
    pub freed_bytes: i64,
}

pub struct ClearReport {
    pub removed: usize,
    pub freed_bytes: i64,
}

#[derive(Debug, Clone)]
pub struct BlobInfo {
    pub sha256: String,
    pub url: String,
    pub size: i64,
    pub used_by: Vec<String>,
    /// Every URL this content was downloaded from.
    pub urls: Vec<String>,
}

impl Cache {
    pub fn new(db: Arc<Db>) -> Result<Self> {
        let root = Config::load()
            .ok()
            .and_then(|cfg| cfg.cache_root().ok())
            .unwrap_or(paths::blobs_dir()?);
        Self::with_root(db, root)
    }

    pub fn with_root(db: Arc<Db>, root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&root)
            .with_context(|| format!("Создание {}", root.display()))?;
        let client = reqwest::Client::builder()
            .user_agent(format!("fastinit/{}", crate::VERSION))
            .build()
            .context("Создание HTTP-клиента")?;
        Ok(Self {
            root,
            db,
            client,
            locks: std::sync::Mutex::new(std::collections::HashMap::new()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Record an externally created blob (e.g. from a local file) so it shows
    /// up in the cache list and GC.
    pub fn record_blob(&self, sha256: &str, url: &str, size: i64) -> Result<()> {
        self.db.insert_blob(sha256, url, size)
    }

    pub fn blob_path(&self, sha256: &str) -> PathBuf {
        let prefix = sha256.get(..2).unwrap_or("00");
        self.root.join(prefix).join(sha256)
    }

    fn lock_for(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        locks
            .entry(key.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub fn get(&self, sha256: &str) -> Option<PathBuf> {
        let p = self.blob_path(sha256);
        if p.exists() { Some(p) } else { None }
    }

    /// Return a cached blob for the URL recorded in the database, if the file
    /// is still present on disk.
    pub fn find_cached_by_url(&self, url: &str) -> Result<Option<PathBuf>> {
        let Some(sha) = self.db.find_blob_by_url(url)? else {
            return Ok(None);
        };
        Ok(self.get(&sha))
    }

    pub async fn fetch(
        &self,
        url: &str,
        expected_sha256: Option<&str>,
        progress: Option<ProgressFn>,
    ) -> Result<FetchedBlob> {
        if let Some(sha) = expected_sha256 {
            if let Some(p) = self.get(sha) {
                let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                // Remember this URL too: several recipe versions may share
                // the same content-addressed blob.
                let _ = self.db.insert_blob(sha, url, size as i64);
                return Ok(FetchedBlob {
                    sha256: sha.to_string(),
                    path: p,
                    size,
                    from_cache: true,
                });
            }
        }

        let lock_key = expected_sha256
            .filter(|s| !s.is_empty() && *s != "PLACEHOLDER")
            .map(|s| format!("sha:{}", s))
            .unwrap_or_else(|| format!("url:{}", url));
        let lock = self.lock_for(&lock_key);
        let _guard = lock.lock().await;
        // Another task may have finished the same download while we waited.
        if let Some(sha) = expected_sha256 {
            if let Some(p) = self.get(sha) {
                let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                let _ = self.db.insert_blob(sha, url, size as i64);
                return Ok(FetchedBlob {
                    sha256: sha.to_string(),
                    path: p,
                    size,
                    from_cache: true,
                });
            }
        }

        let tmp_dir = paths::downloads_dir()?;
        std::fs::create_dir_all(&tmp_dir)?;
        let tmp_path = tmp_dir.join(format!("dl-{}-{}.tmp", std::process::id(), now_nanos()));

        let resp = self
            .client
            .get(url)
            .send()
            .await
            .with_context(|| format!("Запрос {}", url))?;
        if !resp.status().is_success() {
            bail!("HTTP {} при скачивании {}", resp.status(), url);
        }
        let total = resp.content_length();
        let mut stream = resp.bytes_stream();

        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;

        {
            let mut file = fs::File::create(&tmp_path)
                .await
                .with_context(|| format!("Создание {}", tmp_path.display()))?;
            while let Some(chunk) = stream.next().await {
                let chunk = match chunk {
                    Ok(chunk) => chunk,
                    Err(e) => {
                        let _ = std::fs::remove_file(&tmp_path);
                        return Err(e).with_context(|| format!("Чтение потока {}", url));
                    }
                };
                if let Err(e) = file.write_all(&chunk).await {
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(e.into());
                }
                hasher.update(&chunk);
                downloaded += chunk.len() as u64;
                if let Some(cb) = &progress {
                    cb(downloaded, total);
                }
            }
            file.flush().await?;
        }

        let actual_sha = hex::encode(hasher.finalize());

        if let Some(expected) = expected_sha256 {
            if !expected.is_empty() && expected != "PLACEHOLDER" && expected != actual_sha {
                let _ = std::fs::remove_file(&tmp_path);
                bail!(
                    "SHA-256 не совпадает для {}\n  ожидалось: {}\n  получено:  {}",
                    url,
                    expected,
                    actual_sha
                );
            }
        }

        let dest = self.blob_path(&actual_sha);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if dest.exists() {
            // Already cached (e.g. by another process); drop the duplicate.
            let _ = std::fs::remove_file(&tmp_path);
        } else {
            fs::rename(&tmp_path, &dest)
                .await
                .with_context(|| format!("Перенос {} → {}", tmp_path.display(), dest.display()))?;
        }

        self.db.insert_blob(&actual_sha, url, downloaded as i64)?;

        Ok(FetchedBlob {
            sha256: actual_sha,
            path: dest,
            size: downloaded,
            from_cache: false,
        })
    }

    pub fn verify(&self, sha256: &str) -> Result<bool> {
        let p = match self.get(sha256) {
            Some(p) => p,
            None => return Ok(false),
        };
        let mut file = std::fs::File::open(&p)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 16384];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let actual = hex::encode(hasher.finalize());
        Ok(actual == sha256)
    }

    pub fn gc(&self) -> Result<GcReport> {
        let used = self.db.used_blobs()?;
        let all = self.db.all_blobs()?;
        let mut removed = 0usize;
        let mut freed_bytes: i64 = 0;
        for (sha, size) in all {
            if used.contains(&sha) {
                continue;
            }
            let p = self.blob_path(&sha);
            match std::fs::remove_file(&p) {
                Ok(()) => {
                    removed += 1;
                    freed_bytes += size;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    // Keep the DB row so a later gc can retry the deletion.
                    continue;
                }
            }
            let _ = self.db.delete_blob(&sha);
        }
        Ok(GcReport {
            removed,
            freed_bytes,
        })
    }

    pub fn list_blobs(&self) -> Result<Vec<BlobInfo>> {
        let raw = self.db.all_blobs_with_url()?;
        let usage = self.db.blob_usage()?;
        let urls = self.db.all_blob_urls()?;
        Ok(raw
            .into_iter()
            .map(|(sha256, url, size)| {
                let used_by = usage.get(&sha256).cloned().unwrap_or_default();
                let mut urls: Vec<String> = urls
                    .get(&sha256)
                    .cloned()
                    .unwrap_or_default();
                if !urls.contains(&url) {
                    urls.insert(0, url.clone());
                }
                BlobInfo {
                    sha256,
                    url,
                    size,
                    used_by,
                    urls,
                }
            })
            .collect())
    }

    pub fn delete_blob(&self, sha256: &str) -> Result<bool> {
        if self.db.used_blobs()?.contains(sha256) {
            bail!(
                "Блоб {} используется установленными тулчейнами. Удалите их сначала.",
                &sha256[..sha256.len().min(12)]
            );
        }
        let path = self.blob_path(sha256);
        let existed = if path.exists() {
            std::fs::remove_file(&path)
                .with_context(|| format!("Удаление {}", path.display()))?;
            true
        } else {
            false
        };
        let _ = self.db.delete_blob(sha256);
        Ok(existed)
    }

    pub fn clear_all(&self) -> Result<ClearReport> {
        let all = self.db.all_blobs()?;
        let used = self.db.used_blobs()?;
        let mut removed = 0usize;
        let mut freed_bytes: i64 = 0;
        for (sha, size) in all {
            if used.contains(&sha) {
                continue;
            }
            let path = self.blob_path(&sha);
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    removed += 1;
                    freed_bytes += size;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            let _ = self.db.delete_blob(&sha);
        }
        Ok(ClearReport {
            removed,
            freed_bytes,
        })
    }
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    fn temp_dir(tag: &str) -> PathBuf {
        crate::test_scratch(&format!("cache-{tag}"))
    }

    fn cache_with_blob(tag: &str, sha: &str, url: &str, used: bool) -> (Cache, PathBuf) {
        let root = temp_dir(tag);
        let db = Arc::new(Db::open(&root.join("fastinit.db")).unwrap());
        db.insert_blob(sha, url, 3).unwrap();
        let cache = Cache::with_root(db.clone(), root.join("blobs")).unwrap();
        let path = cache.blob_path(sha);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"abc").unwrap();
        if used {
            db.insert_toolchain("tool", "1.0.0", "x", sha).unwrap();
        }
        (cache, path)
    }

    #[test]
    fn gc_keeps_used_blobs_and_removes_unused() {
        let sha_used = "aa".repeat(32);
        let sha_free = "bb".repeat(32);
        let root = temp_dir("gc");
        let db = Arc::new(Db::open(&root.join("fastinit.db")).unwrap());
        let cache = Cache::with_root(db.clone(), root.join("blobs")).unwrap();

        db.insert_blob(&sha_used, "https://example.com/a", 3).unwrap();
        db.insert_blob(&sha_free, "https://example.com/b", 3).unwrap();
        db.insert_toolchain("tool", "1.0.0", "x", &sha_used).unwrap();
        for sha in [&sha_used, &sha_free] {
            let p = cache.blob_path(sha);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"abc").unwrap();
        }

        let report = cache.gc().unwrap();
        assert_eq!(report.removed, 1);
        assert!(cache.get(&sha_used).is_some());
        assert!(cache.get(&sha_free).is_none());
    }

    #[test]
    fn delete_blob_refuses_blob_in_use() {
        let sha = "cc".repeat(32);
        let (cache, path) = cache_with_blob("used", &sha, "https://example.com/c", true);
        assert!(cache.delete_blob(&sha).is_err());
        assert!(path.exists());
    }

    #[test]
    fn delete_blob_removes_unused_blob() {
        let sha = "dd".repeat(32);
        let (cache, path) = cache_with_blob("free", &sha, "https://example.com/d", false);
        assert!(cache.delete_blob(&sha).unwrap());
        assert!(!path.exists());
        assert!(cache.list_blobs().unwrap().is_empty());
    }

    #[test]
    fn clear_all_keeps_used_blobs() {
        let sha_used = "ee".repeat(32);
        let sha_free = "ff".repeat(32);
        let root = temp_dir("clear");
        let db = Arc::new(Db::open(&root.join("fastinit.db")).unwrap());
        let cache = Cache::with_root(db.clone(), root.join("blobs")).unwrap();
        db.insert_blob(&sha_used, "https://example.com/e", 3).unwrap();
        db.insert_blob(&sha_free, "https://example.com/f", 3).unwrap();
        db.insert_toolchain("tool", "1.0.0", "x", &sha_used).unwrap();
        for sha in [&sha_used, &sha_free] {
            let p = cache.blob_path(sha);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"abc").unwrap();
        }

        cache.clear_all().unwrap();
        assert!(cache.get(&sha_used).is_some());
        assert!(cache.get(&sha_free).is_none());
    }
}

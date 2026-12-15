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

pub type ProgressFn = Arc<dyn Fn(u64, Option<u64>) + Send + Sync>;

pub struct Cache {
    root: PathBuf,
    db: Arc<Db>,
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
}

impl Cache {
    pub fn new(db: Arc<Db>) -> Result<Self> {
        let root = paths::blobs_dir()?;
        std::fs::create_dir_all(&root)
            .with_context(|| format!("Создание {}", root.display()))?;
        Ok(Self { root, db })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn blob_path(&self, sha256: &str) -> PathBuf {
        let prefix = if sha256.len() >= 2 { &sha256[..2] } else { "00" };
        self.root.join(prefix).join(sha256)
    }

    pub fn get(&self, sha256: &str) -> Option<PathBuf> {
        let p = self.blob_path(sha256);
        if p.exists() { Some(p) } else { None }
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

        let client = reqwest::Client::builder()
            .user_agent(format!("fastinit/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .context("Создание HTTP-клиента")?;

        let resp = client
            .get(url)
            .send()
            .await
            .with_context(|| format!("Запрос {}", url))?;
        if !resp.status().is_success() {
            bail!("HTTP {} при скачивании {}", resp.status(), url);
        }
        let total = resp.content_length();
        let mut stream = resp.bytes_stream();

        let mut file = fs::File::create(&tmp_path)
            .await
            .with_context(|| format!("Создание {}", tmp_path.display()))?;
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;

        while let Some(chunk) = stream.next().await {
            let chunk = chunk.with_context(|| format!("Чтение потока {}", url))?;
            file.write_all(&chunk).await?;
            hasher.update(&chunk);
            downloaded += chunk.len() as u64;
            if let Some(cb) = &progress {
                cb(downloaded, total);
            }
        }
        file.flush().await?;
        drop(file);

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
        fs::rename(&tmp_path, &dest)
            .await
            .with_context(|| format!("Перенос {} → {}", tmp_path.display(), dest.display()))?;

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
            if p.exists() && std::fs::remove_file(&p).is_ok() {
                removed += 1;
                freed_bytes += size;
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
        Ok(raw
            .into_iter()
            .map(|(sha256, url, size)| {
                let used_by = usage.get(&sha256).cloned().unwrap_or_default();
                BlobInfo {
                    sha256,
                    url,
                    size,
                    used_by,
                }
            })
            .collect())
    }

    pub fn delete_blob(&self, sha256: &str) -> Result<bool> {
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
        let mut removed = 0usize;
        let mut freed_bytes: i64 = 0;
        for (sha, size) in all {
            let path = self.blob_path(&sha);
            if path.exists() {
                let _ = std::fs::remove_file(&path);
            }
            let _ = self.db.delete_blob(&sha);
            removed += 1;
            freed_bytes += size;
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

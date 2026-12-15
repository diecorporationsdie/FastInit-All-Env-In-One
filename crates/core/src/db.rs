use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolchainRow {
    pub name: String,
    pub version: String,
    pub install_path: String,
    pub blob_sha256: String,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Создание директории {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("Открытие базы данных {}", path.display()))?;
        Self::init_schema(&conn)?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    fn init_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS blobs (
                sha256 TEXT PRIMARY KEY,
                url TEXT NOT NULL,
                size INTEGER NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS toolchains (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                version TEXT NOT NULL,
                install_path TEXT NOT NULL,
                blob_sha256 TEXT NOT NULL,
                installed_at INTEGER NOT NULL,
                UNIQUE(name, version)
            );
            "#,
        )
        .context("Инициализация схемы БД")?;
        Ok(())
    }

    fn now_secs() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    pub fn insert_blob(&self, sha256: &str, url: &str, size: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR IGNORE INTO blobs (sha256, url, size, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![sha256, url, size, Self::now_secs()],
        )?;
        Ok(())
    }

    pub fn find_blob_by_url(&self, url: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT sha256 FROM blobs WHERE url = ?1",
                params![url],
                |r| r.get(0),
            )
            .optional()?;
        Ok(row)
    }

    pub fn all_blobs_with_url(&self) -> Result<Vec<(String, String, i64)>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt =
            conn.prepare("SELECT sha256, url, size FROM blobs ORDER BY size DESC")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn blob_usage(&self) -> Result<HashMap<String, Vec<String>>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT blob_sha256, name FROM toolchains")?;
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (sha, name) = row?;
            map.entry(sha).or_default().push(name);
        }
        Ok(map)
    }

    pub fn insert_toolchain(
        &self,
        name: &str,
        version: &str,
        install_path: &str,
        blob_sha256: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO toolchains (name, version, install_path, blob_sha256, installed_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![name, version, install_path, blob_sha256, Self::now_secs()],
        )?;
        Ok(())
    }

    pub fn list_toolchains(&self) -> Result<Vec<ToolchainRow>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT name, version, install_path, blob_sha256 FROM toolchains ORDER BY name, version",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ToolchainRow {
                    name: r.get(0)?,
                    version: r.get(1)?,
                    install_path: r.get(2)?,
                    blob_sha256: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn find_toolchain(&self, name: &str, version: &str) -> Result<Option<ToolchainRow>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT name, version, install_path, blob_sha256 FROM toolchains WHERE name = ?1 AND version = ?2",
                params![name, version],
                |r| {
                    Ok(ToolchainRow {
                        name: r.get(0)?,
                        version: r.get(1)?,
                        install_path: r.get(2)?,
                        blob_sha256: r.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn delete_toolchain(&self, name: &str, version: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let n = conn.execute(
            "DELETE FROM toolchains WHERE name = ?1 AND version = ?2",
            params![name, version],
        )?;
        Ok(n > 0)
    }

    pub fn used_blobs(&self) -> Result<HashSet<String>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT blob_sha256 FROM toolchains")?;
        let rows: HashSet<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<HashSet<_>, _>>()?;
        Ok(rows)
    }

    pub fn all_blobs(&self) -> Result<Vec<(String, i64)>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT sha256, size FROM blobs")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_blob(&self, sha256: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM blobs WHERE sha256 = ?1", params![sha256])?;
        Ok(())
    }
}

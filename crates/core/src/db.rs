use anyhow::{anyhow, Context, Result};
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

        // Схема уже есть — открываем строго на чтение. Так запуск не зависит от
        // того, можно ли писать в профиль (перенос на другой диск, «только
        // чтение», антивирус): раньше rusqlite открывал файл на запись и падал
        // даже на готовой базе.
        if path.is_file() {
            if let Ok(conn) = Self::open_existing(path) {
                return Ok(Self {
                    conn: Arc::new(Mutex::new(conn)),
                });
            }
        }

        let conn = Connection::open(path)
            .with_context(|| format!("Открытие базы данных {}", path.display()))?;
        // The TUI runs installs in background tasks that also touch the DB.
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Открывает существующую базу с готовой схемой, не требуя записи.
    fn open_existing(path: &Path) -> Result<Connection> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .or_else(|_| {
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        })
        .with_context(|| format!("Открытие базы данных {}", path.display()))?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));

        if !Self::is_schema_ready(&conn) {
            return Err(anyhow!(
                "в {} нет таблиц fastinit — база повреждена или создана другой версией",
                path.display()
            ));
        }
        Ok(conn)
    }

    /// Готова ли схема: все таблицы, которые читает код, на месте.
    fn is_schema_ready(conn: &Connection) -> bool {
        let count: rusqlite::Result<i64> = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name IN ('blobs', 'blob_urls', 'toolchains')",
            [],
            |row| row.get(0),
        );
        matches!(count, Ok(3))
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
            CREATE TABLE IF NOT EXISTS blob_urls (
                sha256 TEXT NOT NULL,
                url TEXT NOT NULL,
                PRIMARY KEY (sha256, url)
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
            INSERT OR IGNORE INTO blob_urls (sha256, url) SELECT sha256, url FROM blobs;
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
        conn.execute(
            "INSERT OR IGNORE INTO blob_urls (sha256, url) VALUES (?1, ?2)",
            params![sha256, url],
        )?;
        Ok(())
    }

    pub fn find_blob_by_url(&self, url: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row = conn
            .query_row(
                "SELECT b.sha256 FROM blobs b
                 JOIN blob_urls u ON u.sha256 = b.sha256
                 WHERE u.url = ?1",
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

    /// All known URLs for each blob (a blob can be referenced by several
    /// recipe versions).
    pub fn all_blob_urls(&self) -> Result<HashMap<String, Vec<String>>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT sha256, url FROM blob_urls")?;
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (sha, url) = row?;
            map.entry(sha).or_default().push(url);
        }
        Ok(map)
    }

    pub fn blob_usage(&self) -> Result<HashMap<String, Vec<String>>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT blob_sha256, name FROM toolchains")?;
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (sha, name) = row?;
            let names = map.entry(sha).or_default();
            if !names.contains(&name) {
                names.push(name);
            }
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
        conn.execute(
            "DELETE FROM blob_urls WHERE sha256 = ?1",
            params![sha256],
        )?;
        Ok(())
    }

    /// Write a consistent snapshot of the database to `dest`.
    ///
    /// A plain file copy can miss committed pages still sitting in a journal;
    /// `VACUUM INTO` produces a self-contained database file.
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Создание директории {}", parent.display()))?;
        }
        if dest.exists() {
            std::fs::remove_file(dest)?;
        }
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("VACUUM INTO ?1", params![dest.to_string_lossy()])
            .with_context(|| format!("Снимок БД в {}", dest.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(tag: &str) -> (Db, std::path::PathBuf) {
        let dir = crate::test_scratch(&format!("db-{tag}"));
        (Db::open(&dir.join("fastinit.db")).unwrap(), dir)
    }

    #[test]
    fn blob_can_have_multiple_urls() {
        let (db, _dir) = temp_db("urls");
        let sha = "ab".repeat(32);
        db.insert_blob(&sha, "https://example.com/a", 10).unwrap();
        db.insert_blob(&sha, "https://example.com/b", 10).unwrap();
        assert_eq!(
            db.find_blob_by_url("https://example.com/a").unwrap(),
            Some(sha.clone())
        );
        assert_eq!(
            db.find_blob_by_url("https://example.com/b").unwrap(),
            Some(sha.clone())
        );
        db.delete_blob(&sha).unwrap();
        assert_eq!(db.find_blob_by_url("https://example.com/a").unwrap(), None);
    }

    #[test]
    fn backup_produces_readable_database() {
        let (db, dir) = temp_db("backup");
        db.insert_blob("cd".repeat(32).as_str(), "https://example.com/c", 5)
            .unwrap();
        let dest = dir.join("snapshot.db");
        db.backup_to(&dest).unwrap();
        let copy = Db::open(&dest).unwrap();
        assert_eq!(copy.all_blobs().unwrap().len(), 1);
    }
}

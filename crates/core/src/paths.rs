use anyhow::{anyhow, Result};
use std::path::PathBuf;

pub fn fastinit_home() -> Result<PathBuf> {
    let base = directories::BaseDirs::new()
        .ok_or_else(|| anyhow!("Не удалось определить домашнюю директорию"))?;
    Ok(base.home_dir().join(".fastinit"))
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

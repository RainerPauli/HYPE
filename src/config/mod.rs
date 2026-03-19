// HYPE/src/config/mod.rs
pub mod live_params;
pub mod profile_builder;
pub mod static_config;

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    PathBuf::from("data")
}

pub fn db_path() -> PathBuf {
    data_dir().join("hype.db")
}

pub fn probes_dir() -> PathBuf {
    data_dir().join("probes")
}

pub fn ensure_dirs() -> anyhow::Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::create_dir_all(probes_dir())?;
    Ok(())
}
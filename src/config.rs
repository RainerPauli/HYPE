// HYPE/src/config.rs
// Pfad-Verwaltung — alle Daten landen unter /data relativ zum Projekt-Root

use std::path::PathBuf;

fn project_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent()?.parent()?.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir()   -> PathBuf { project_root().join("data") }
pub fn db_path()    -> PathBuf { data_dir().join("hype.db") }
pub fn probes_dir() -> PathBuf { data_dir().join("probes") }

pub fn ensure_dirs() -> anyhow::Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::create_dir_all(probes_dir())?;
    Ok(())
}

//! Gemeinsamer Kern von Dienst (`hindsight`) und Oberfläche (`hindsight-gui`).
pub mod config;
pub mod hypr;
pub mod ipc;
pub mod media;
pub mod niri;
pub mod portal;

use std::path::PathBuf;

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

pub fn config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("hindsight")
}

pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("hindsight")
}

/// Laufzeitordner für die Sockets. Nur der eigene Benutzer kommt hinein.
pub fn runtime_dir() -> PathBuf {
    xdg("XDG_RUNTIME_DIR", ".cache").join("hindsight")
}

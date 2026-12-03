//! The settings app's own preferences (not umbriel's config), shared by both interfaces.

use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct Prefs {
    /// `auto`, `en` or `zh_CN`.
    pub language: Option<String>,
}

/// `$XDG_CONFIG_HOME/umbriel-settings/settings.toml` (`~/.config` by default).
fn path() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .or_else(|| env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join("umbriel-settings/settings.toml"))
}

pub fn load() -> Prefs {
    path().and_then(|p| fs::read_to_string(p).ok()).and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
}

pub fn save(prefs: &Prefs) {
    let Some(path) = path() else { return };
    let result = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|_| fs::write(&path, toml::to_string(prefs).unwrap_or_default()));
    if let Err(e) = result {
        eprintln!("{}: {e}", path.display());
    }
}

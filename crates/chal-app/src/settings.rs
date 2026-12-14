// SPDX-License-Identifier: GPL-3.0-or-later
//! User settings, kept as TOML in the platform's config folder.

use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The Stockfish the user chose or Chal found; checked again at startup.
    pub engine_path: Option<PathBuf>,
}

impl Settings {
    /// Reads settings, falling back to defaults when the file is missing or
    /// unreadable, so a bad file never stops the app from starting.
    pub fn load() -> Self {
        settings_file().map_or_else(Self::default, |path| Self::load_from(&path))
    }

    pub fn save(&self) -> std::io::Result<()> {
        match settings_file() {
            Some(path) => self.save_to(&path),
            None => Ok(()),
        }
    }

    fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }
}

fn project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", "Chal")
}

fn settings_file() -> Option<PathBuf> {
    project_dirs().map(|dirs| dirs.config_dir().join("settings.toml"))
}

/// Chal's own data folder, where downloaded engines will go (M3.3).
pub fn engines_dir() -> Option<PathBuf> {
    project_dirs().map(|dirs| dirs.data_dir().join("engines"))
}

/// Where Chal keeps its game databases.
pub fn databases_dir() -> Option<PathBuf> {
    project_dirs().map(|dirs| dirs.data_dir().join("databases"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.toml");
        let settings = Settings {
            engine_path: Some(PathBuf::from("/opt/homebrew/bin/stockfish")),
        };
        settings.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), settings);
    }

    #[test]
    fn missing_or_broken_files_give_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        assert_eq!(Settings::load_from(&path), Settings::default());
        std::fs::write(&path, "engine_path = [not toml").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
    }
}

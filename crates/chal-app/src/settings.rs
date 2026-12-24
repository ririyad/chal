// SPDX-License-Identifier: GPL-3.0-or-later
//! User settings, kept as TOML in the platform's config folder.

use std::path::{Path, PathBuf};

use chal_sync::Site;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The Stockfish the user chose or Chal found; checked again at startup.
    pub engine_path: Option<PathBuf>,
    /// Engine threads for live analysis and reviews.
    pub threads: u32,
    /// Engine hash table size in MB.
    pub hash_mb: u32,
    /// Lines shown in live analysis (MultiPV).
    pub lines: u32,
    /// A review searches each position to this depth…
    pub review_depth: u32,
    /// …or for this many milliseconds, whichever comes first.
    pub review_ms: u32,
    /// Play a sound for each move on the board.
    pub sounds: bool,
    /// The name of the board colour, one of those offered in Settings.
    pub board_colour: String,
    /// The user's Lichess and Chess.com usernames, if they want to sync;
    /// empty until they add one.
    pub lichess_username: String,
    pub chesscom_username: String,
    /// Whose games Openings and Reports count: a player's name, or empty for
    /// everyone. Without it Chal picks the user.
    pub player: Option<String>,
}

/// Hash sizes offered in Settings, in MB.
pub const HASH_SIZES: [u32; 8] = [16, 32, 64, 128, 256, 512, 1024, 2048];
/// Review times offered in Settings, in milliseconds.
pub const REVIEW_TIMES: [u32; 6] = [500, 1000, 2000, 3000, 5000, 10_000];
pub const MAX_LINES: u32 = 5;
pub const REVIEW_DEPTHS: std::ops::RangeInclusive<u32> = 8..=30;

impl Default for Settings {
    fn default() -> Self {
        Self {
            engine_path: None,
            threads: default_threads(),
            hash_mb: 128,
            lines: 3,
            review_depth: 18,
            review_ms: 1000,
            sounds: true,
            board_colour: crate::board_colours::known("").to_owned(),
            lichess_username: String::new(),
            chesscom_username: String::new(),
            player: None,
        }
    }
}

/// The computer's logical cores, as Stockfish's Threads option counts them.
pub fn cores() -> u32 {
    std::thread::available_parallelism()
        .ok()
        .and_then(|n| u32::try_from(n.get()).ok())
        .unwrap_or(1)
}

/// Half the cores, so analysis leaves room for the rest of the computer.
fn default_threads() -> u32 {
    (cores() / 2).max(1)
}

impl Settings {
    /// Reads settings, falling back to defaults when the file is missing or
    /// unreadable, so a bad file never stops the app from starting.
    pub fn load() -> Self {
        settings_file().map_or_else(Self::default, |path| Self::load_from(&path))
    }

    /// The username to sync from `site`, if the user added one.
    pub fn account(&self, site: Site) -> Option<&str> {
        let username = match site {
            Site::Lichess => &self.lichess_username,
            Site::ChessCom => &self.chesscom_username,
        };
        Some(username.as_str()).filter(|name| !name.is_empty())
    }

    /// Sets the username to sync from `site`; empty for none.
    pub fn set_account(&mut self, site: Site, username: &str) {
        let slot = match site {
            Site::Lichess => &mut self.lichess_username,
            Site::ChessCom => &mut self.chesscom_username,
        };
        username.clone_into(slot);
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
            .and_then(|text| toml::from_str::<Self>(&text).ok())
            .unwrap_or_default()
            .clamped()
    }

    /// Brings hand-edited values back into the ranges Settings offers.
    pub fn clamped(mut self) -> Self {
        self.threads = self.threads.clamp(1, cores());
        self.hash_mb = nearest(&HASH_SIZES, self.hash_mb);
        self.lines = self.lines.clamp(1, MAX_LINES);
        self.review_depth = self
            .review_depth
            .clamp(*REVIEW_DEPTHS.start(), *REVIEW_DEPTHS.end());
        self.review_ms = nearest(&REVIEW_TIMES, self.review_ms);
        self.board_colour = crate::board_colours::known(&self.board_colour).to_owned();
        self
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }
}

/// The offered value closest to `value`.
fn nearest(offered: &[u32], value: u32) -> u32 {
    offered
        .iter()
        .copied()
        .min_by_key(|&option| option.abs_diff(value))
        .unwrap_or(value)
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
            threads: 1,
            hash_mb: 256,
            lines: 2,
            review_depth: 22,
            review_ms: 3000,
            sounds: false,
            board_colour: "Green".to_owned(),
            lichess_username: "rook_fan".to_owned(),
            chesscom_username: String::new(),
            player: Some("Friend".to_owned()),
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

    #[test]
    fn older_files_keep_the_engine_and_get_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "engine_path = \"/usr/bin/stockfish\"\n").unwrap();
        let settings = Settings::load_from(&path);
        assert_eq!(
            settings.engine_path,
            Some(PathBuf::from("/usr/bin/stockfish"))
        );
        assert_eq!(settings.review_depth, 18);
        assert_eq!(settings.review_ms, 1000);
        assert_eq!(settings.lines, 3);
        assert!(settings.sounds);
        assert_eq!(settings.board_colour, "Blue");
        assert!(
            Site::ALL
                .iter()
                .all(|&site| settings.account(site).is_none())
        );
    }

    #[test]
    fn an_unknown_board_colour_keeps_the_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "sounds = false\nboard_colour = \"tartan\"\n").unwrap();
        let settings = Settings::load_from(&path);
        assert_eq!(settings.board_colour, "Blue");
        assert!(!settings.sounds);
    }

    #[test]
    fn hand_edited_values_are_clamped() {
        let settings = Settings {
            engine_path: None,
            threads: 0,
            hash_mb: 100,
            lines: 9,
            review_depth: 99,
            review_ms: 1,
            ..Settings::default()
        }
        .clamped();
        assert_eq!(settings.threads, 1);
        assert_eq!(settings.hash_mb, 128);
        assert_eq!(settings.lines, MAX_LINES);
        assert_eq!(settings.review_depth, 30);
        assert_eq!(settings.review_ms, 500);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Finds an installed Stockfish. A file only counts if it starts, answers
//! the UCI handshake and calls itself Stockfish.

use std::env;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::{Engine, EngineError};

/// A Stockfish that answered the handshake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundEngine {
    pub path: PathBuf,
    /// The `id name`, such as `Stockfish 17.1`.
    pub name: String,
}

#[derive(Debug, Error)]
pub enum VerifyError {
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("this engine is \"{0}\", not Stockfish")]
    NotStockfish(String),
}

/// Starts `path` and checks that it is Stockfish.
pub fn verify(path: &Path) -> Result<FoundEngine, VerifyError> {
    let engine = Engine::start(path)?;
    let name = engine.name().to_owned();
    if !name.starts_with("Stockfish") {
        return Err(VerifyError::NotStockfish(name));
    }
    Ok(FoundEngine {
        path: path.to_owned(),
        name,
    })
}

/// Looks in `PATH`, the usual install folders and `extra_dirs` (such as
/// Chal's own data folder), and returns the first Stockfish that verifies.
pub fn find_stockfish(extra_dirs: &[PathBuf]) -> Option<FoundEngine> {
    let mut dirs: Vec<PathBuf> = extra_dirs.to_vec();
    if let Some(path) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path));
    }
    dirs.extend(install_dirs());
    candidates_in(&dirs)
        .into_iter()
        .find_map(|path| verify(&path).ok())
}

/// Files in `dirs` (and their direct subfolders named like Stockfish) whose
/// names start with "stockfish", in folder order, without repeats.
pub fn candidates_in(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in dirs {
        for entry in entries_named_stockfish(dir) {
            if entry.is_dir() {
                found.extend(
                    entries_named_stockfish(&entry)
                        .into_iter()
                        .filter(|p| p.is_file()),
                );
            } else if entry.is_file() {
                found.push(entry);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    found.retain(|path| seen.insert(path.clone()));
    found.retain(|path| is_program(path));
    found
}

fn entries_named_stockfish(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.to_ascii_lowercase().starts_with("stockfish"))
        })
        .collect();
    paths.sort();
    paths
}

#[cfg(unix)]
fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

#[cfg(windows)]
fn is_program(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

#[cfg(not(any(unix, windows)))]
fn is_program(_path: &Path) -> bool {
    true
}

/// Where installers and package managers usually put Stockfish.
fn install_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/Applications"));
    }
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(dir) = env::var_os(var) {
                let dir = PathBuf::from(dir);
                dirs.push(dir.join("Stockfish"));
                dirs.push(dir.join("Programs"));
                dirs.push(dir);
            }
        }
        if let Some(home) = env::var_os("USERPROFILE") {
            dirs.push(PathBuf::from(&home).join("Downloads"));
            dirs.push(PathBuf::from(home).join("Desktop"));
        }
    }
    if cfg!(target_os = "linux") {
        dirs.push(PathBuf::from("/usr/games"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    dirs
}

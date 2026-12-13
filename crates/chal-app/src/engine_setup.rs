// SPDX-License-Identifier: GPL-3.0-or-later
//! Finds Stockfish at startup, or lets the user pick it, in the background.

use std::path::PathBuf;
use std::sync::Mutex;

use chal_engine::{FoundEngine, find_stockfish, verify};
use slint::{ComponentHandle, Weak};

use crate::settings::{Settings, engines_dir};
use crate::ui::MainWindow;

/// The verified engine's path, for analysis to start from.
static ENGINE_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn engine_path() -> Option<PathBuf> {
    ENGINE_PATH.lock().ok().and_then(|path| path.clone())
}

/// Checks the saved engine, or searches for one if there is none or it no
/// longer works.
pub fn detect_at_startup(window: &MainWindow) {
    window.set_engine_status("Looking for Stockfish…".into());
    let saved = Settings::load().engine_path;
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let found = saved
            .and_then(|path| verify(&path).ok())
            .or_else(|| find_stockfish(&engines_dir().into_iter().collect::<Vec<_>>()));
        match found {
            Some(engine) => use_engine(&weak, engine),
            None => show(
                &weak,
                "No Stockfish found. Install it or choose its file.".into(),
            ),
        }
    });
}

/// Asks for an engine file, then checks it in the background.
pub fn choose_file(window: &MainWindow) {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Choose Stockfish")
        .pick_file()
    else {
        return;
    };
    window.set_engine_status(format!("Checking {}…", path.display()).into());
    let weak = window.as_weak();
    std::thread::spawn(move || check_chosen(&weak, path));
}

fn check_chosen(weak: &Weak<MainWindow>, path: PathBuf) {
    match verify(&path) {
        Ok(engine) => use_engine(weak, engine),
        Err(err) => show(weak, format!("Can't use {}: {err}.", path.display())),
    }
}

fn use_engine(weak: &Weak<MainWindow>, engine: FoundEngine) {
    let status = format!("{} ({})", engine.name, engine.path.display());
    if let Ok(mut current) = ENGINE_PATH.lock() {
        *current = Some(engine.path.clone());
    }
    let settings = Settings {
        engine_path: Some(engine.path),
    };
    let saved = settings.save();
    let status = match saved {
        Ok(()) => status,
        Err(err) => format!("{status}. Could not save the choice: {err}"),
    };
    show(weak, status);
}

fn show(weak: &Weak<MainWindow>, status: String) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        window.set_engine_status(status.into());
    });
}

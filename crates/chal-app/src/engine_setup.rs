// SPDX-License-Identifier: GPL-3.0-or-later
//! Finds Stockfish at startup, or lets the user pick it, in the background.

use std::path::PathBuf;
use std::sync::Mutex;

use chal_engine::{
    DownloadError, FoundEngine, STOCKFISH_RELEASE, StockfishAsset, download_stockfish,
    engine_version, find_stockfish, latest_stockfish_release, release_version, verify,
};
use slint::{ComponentHandle, Weak};

use crate::file_picker;
use crate::settings::{Settings, engines_dir};
use crate::ui::MainWindow;

/// The verified engine's path, for analysis to start from.
static ENGINE_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Its `id name`, such as "Stockfish 17.1", to compare with new releases.
static ENGINE_NAME: Mutex<Option<String>> = Mutex::new(None);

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
            None => show_missing(&weak, no_engine_text()),
        }
    });
}

/// What to say when no engine was found, depending on whether Chal can
/// download one for this computer.
fn no_engine_text() -> String {
    if StockfishAsset::for_this_computer().is_some() {
        "No Stockfish found. Download it with one click, or choose its file.".into()
    } else {
        "No Stockfish found. Install it, then choose its file.".into()
    }
}

/// Downloads Stockfish from its official releases into Chal's data folder,
/// on a worker thread, and uses it once it answers `uci`.
/// The pinned release, or a newer one the user found with "Check for a
/// newer Stockfish".
pub fn download(window: &MainWindow) {
    let offered = window.get_stockfish_update().to_string();
    let release = if offered.is_empty() {
        STOCKFISH_RELEASE.to_owned()
    } else {
        offered
    };
    let Some(dir) = engines_dir() else {
        window.set_engine_status("There is no data folder to download Stockfish into.".into());
        return;
    };
    window.set_engine_downloading(true);
    window.set_stockfish_update("".into());
    window.set_update_status("".into());
    window.set_engine_status(format!("Downloading Stockfish ({release}) from GitHub…").into());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let mut shown_mb = u64::MAX;
        let result = download_stockfish(&dir, &release, |received, total| {
            let mb = received / 1_000_000;
            if mb != shown_mb {
                shown_mb = mb;
                show(&weak, progress_text(&release, received, total));
            }
        });
        let finished = weak.clone();
        let _ = finished.upgrade_in_event_loop(|window| window.set_engine_downloading(false));
        match result {
            Ok(engine) => {
                let source = "downloaded from the official release".to_owned();
                use_engine_noting(&weak, engine, &source);
            }
            Err(err) => show_problem(
                &weak,
                format!("Download failed: {err}. Try again, or choose an engine file."),
            ),
        }
    });
}

fn progress_text(release: &str, received: u64, total: Option<u64>) -> String {
    let mb = |bytes: u64| bytes / 1_000_000;
    match total {
        Some(total) if total > 0 => format!(
            "Downloading Stockfish ({release}) from GitHub: {} of {} MB…",
            mb(received),
            mb(total)
        ),
        _ => format!(
            "Downloading Stockfish ({release}) from GitHub: {} MB…",
            mb(received)
        ),
    }
}

/// Asks GitHub for Stockfish's latest release in the background and offers
/// it when it is newer than the engine in use.
pub fn check_for_update(window: &MainWindow) {
    window.set_update_status("Checking GitHub for the latest Stockfish…".into());
    window.set_stockfish_update("".into());
    let current = ENGINE_NAME.lock().ok().and_then(|name| name.clone());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let latest = latest_stockfish_release();
        let _ = weak.upgrade_in_event_loop(move |window| match latest {
            Ok(tag) => {
                let (status, offer) = update_text(&tag, current.as_deref());
                window.set_update_status(status.into());
                window.set_stockfish_update(if offer { tag.into() } else { "".into() });
            }
            Err(DownloadError::Http(reason)) => {
                window.set_update_status(format!("Could not reach GitHub: {reason}.").into());
            }
            Err(err) => window.set_update_status(format!("Could not check: {err}.").into()),
        });
    });
}

/// What to say about release `tag` given the engine in use, and whether to
/// offer the download. An engine whose version can't be read (a
/// development build, or no engine) is offered the release too.
fn update_text(tag: &str, current: Option<&str>) -> (String, bool) {
    let latest = tag.trim_start_matches("sf_");
    let Some(name) = current else {
        return (format!("The latest Stockfish is {latest}."), true);
    };
    match (release_version(tag), engine_version(name)) {
        (Some(new), Some(old)) if new <= old => (format!("{name} is the latest release."), false),
        (Some(_), Some(_)) => (format!("Stockfish {latest} is out. You have {name}."), true),
        _ => (
            format!("The latest Stockfish release is {latest}. You have {name}."),
            true,
        ),
    }
}

/// Asks for an engine file, then checks it in the background.
pub fn choose_file(window: &MainWindow) {
    let dialog = rfd::AsyncFileDialog::new().set_title("Choose Stockfish");
    file_picker::pick_file(window, dialog, check_in_background);
}

fn check_in_background(window: &MainWindow, path: PathBuf) {
    window.set_engine_status(format!("Checking {}…", file_name(&path)).into());
    let weak = window.as_weak();
    std::thread::spawn(move || check_chosen(&weak, path));
}

fn check_chosen(weak: &Weak<MainWindow>, path: PathBuf) {
    match verify(&path) {
        Ok(engine) => use_engine(weak, engine),
        Err(err) => {
            show_problem(weak, format!("Can't use {}: {err}.", file_name(&path)));
        }
    }
}

fn use_engine(weak: &Weak<MainWindow>, engine: FoundEngine) {
    use_engine_noting(weak, engine, "");
}

/// Uses `engine`, saving the choice; `note` (such as where it came from)
/// is added to the status line.
fn use_engine_noting(weak: &Weak<MainWindow>, engine: FoundEngine, note: &str) {
    // The name is enough; the path is in settings.toml for anyone who
    // needs it.
    let status = if note.is_empty() {
        format!("{} ready", engine.name)
    } else {
        format!("{} ready, {note}", engine.name)
    };
    if let Ok(mut current) = ENGINE_PATH.lock() {
        *current = Some(engine.path.clone());
    }
    if let Ok(mut current) = ENGINE_NAME.lock() {
        *current = Some(engine.name.clone());
    }
    let name = engine.name.clone();
    let _ = weak.upgrade_in_event_loop(move |window| window.set_engine_name(name.into()));
    let settings = Settings {
        engine_path: Some(engine.path),
        ..Settings::load()
    };
    let saved = settings.save();
    let status = match saved {
        Ok(()) => status,
        Err(err) => format!("{status}. Could not save the choice: {err}"),
    };
    show(weak, status);
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn show(weak: &Weak<MainWindow>, status: String) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        window.set_engine_missing(false);
        window.set_engine_status(status.into());
    });
}

/// Shows `status` and offers the download button.
fn show_missing(weak: &Weak<MainWindow>, status: String) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        window.set_engine_missing(StockfishAsset::for_this_computer().is_some());
        window.set_engine_status(status.into());
    });
}

/// Shows what went wrong; an engine found before stays in use.
fn show_problem(weak: &Weak<MainWindow>, status: String) {
    if engine_path().is_some() {
        show(weak, status);
    } else {
        show_missing(weak, status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_counts_megabytes() {
        assert_eq!(
            progress_text("sf_19", 34_500_000, Some(81_388_977)),
            "Downloading Stockfish (sf_19) from GitHub: 34 of 81 MB…"
        );
        assert_eq!(
            progress_text("sf_19", 2_000_000, None),
            "Downloading Stockfish (sf_19) from GitHub: 2 MB…"
        );
    }

    #[test]
    fn offers_only_newer_releases() {
        assert_eq!(
            update_text("sf_19", Some("Stockfish 19")),
            ("Stockfish 19 is the latest release.".to_owned(), false)
        );
        assert_eq!(
            update_text("sf_19", Some("Stockfish 17.1")),
            (
                "Stockfish 19 is out. You have Stockfish 17.1.".to_owned(),
                true
            )
        );
        assert!(update_text("sf_19", Some("Stockfish dev-20250101-abc")).1);
        assert!(update_text("sf_19", None).1);
    }
}

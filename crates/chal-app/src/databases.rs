// SPDX-License-Identifier: GPL-3.0-or-later
//! The default databases, My games and Reference games, opened at startup from
//! Chal's data folder.

use std::cell::RefCell;
use std::fs::File;
use std::io::BufReader;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chal_db::{Database, DbError, ImportProgress, ImportReport};
use slint::ComponentHandle;

use crate::file_picker;
use crate::settings::databases_dir;
use crate::ui::MainWindow;

/// Skipped games named in the import message; the rest are in the log file.
const ERRORS_SHOWN: usize = 2;
const ERROR_LOG: &str = "import-errors.log";

pub const MY_GAMES: &str = "My games";
pub const REFERENCE: &str = "Reference games";

// Keep the original filenames so upgrades reuse games, reviews and queues.
const DEFAULTS: [(&str, &str); 2] = [
    (MY_GAMES, "my-games.chal.sqlite"),
    (REFERENCE, "masters.chal.sqlite"),
];

pub struct OpenDatabase {
    pub name: &'static str,
    pub db: Database,
}

thread_local! {
    static OPEN: RefCell<Vec<OpenDatabase>> = const { RefCell::new(Vec::new()) };
    /// Set while an import runs; storing true asks it to stop.
    static IMPORT_CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Opens (creating if needed) the default databases and shows them in the
/// window. A database that fails to open is reported and left out, so the
/// rest of the app still works.
pub fn open_defaults(window: &MainWindow) {
    let Some(dir) = databases_dir() else {
        window.set_database_status("no data folder on this system".into());
        return;
    };
    let problems = open_in(&dir);
    window.set_database_status(problems.join("; ").into());
    refresh_status(window);
}

pub(super) fn open_in(dir: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let opened: Vec<OpenDatabase> = DEFAULTS
        .iter()
        .filter_map(|&(name, file)| match Database::open(&dir.join(file)) {
            Ok(db) => Some(OpenDatabase { name, db }),
            Err(error) => {
                problems.push(format!("{name} could not open: {error}"));
                None
            }
        })
        .collect();
    OPEN.with(|open| *open.borrow_mut() = opened);
    problems
}

/// The file of the open database called `name`.
pub fn path_of(name: &str) -> Option<PathBuf> {
    OPEN.with(|open| {
        open.borrow()
            .iter()
            .find(|entry| entry.name == name)
            .and_then(|entry| entry.db.path().map(Path::to_path_buf))
    })
}

/// Runs `read` on the open database called `name`, on this thread. Only
/// for quick lookups; searches run on a worker with their own connection.
pub fn with_database<T>(name: &str, read: impl FnOnce(&Database) -> T) -> Option<T> {
    OPEN.with(|open| {
        open.borrow()
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| read(&entry.db))
    })
}

/// Only a database provides a save destination. A standalone file or a
/// new board must never silently default to the personal database.
pub fn save_target(source: &str) -> Option<&'static str> {
    DEFAULTS
        .iter()
        .find_map(|&(name, _)| (name == source).then_some(name))
}

/// The database an import goes to: the one listed, or My games while a
/// PGN file is listed. Keep in step with the button text in `database.slint`.
fn import_target(list_source: &str) -> &'static str {
    save_target(list_source).unwrap_or(MY_GAMES)
}

/// Starts an import into the listed database, or stops the one running.
pub fn import_clicked(window: &MainWindow) {
    if let Some(cancel) = IMPORT_CANCEL.with(|c| c.borrow().clone()) {
        cancel.store(true, Ordering::Relaxed);
        window.set_import_status("Stopping the import…".into());
        return;
    }
    if window.get_syncing() {
        return;
    }
    let name = import_target(&window.get_list_source());
    let Some(target) = OPEN.with(|open| {
        let open = open.borrow();
        open.iter()
            .find(|entry| entry.name == name)
            .and_then(|entry| entry.db.path().map(|path| (entry.name, path.to_path_buf())))
    }) else {
        window.set_import_status(
            format!("{name} is not open, so there is nowhere to import to.").into(),
        );
        return;
    };
    file_picker::pick_file(window, file_picker::pgn_dialog(), move |window, source| {
        start_import(window, target, source);
    });
}

fn start_import(window: &MainWindow, (name, db_path): (&'static str, PathBuf), source: PathBuf) {
    let cancel = Arc::new(AtomicBool::new(false));
    IMPORT_CANCEL.with(|c| *c.borrow_mut() = Some(Arc::clone(&cancel)));
    window.set_importing(true);
    window.set_import_progress(0.0);
    window.set_import_status(format!("Importing into {name}…").into());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let outcome = import_file(
            &db_path,
            &source,
            name == REFERENCE,
            &cancel,
            |progress, total| {
                let text = progress_text(name, progress, total);
                let fraction = progress_fraction(progress, total);
                let _ = weak.upgrade_in_event_loop(move |window| {
                    if window.get_importing() {
                        window.set_import_status(text.into());
                        window.set_import_progress(fraction);
                    }
                });
            },
        );
        let log = db_path.with_file_name(ERROR_LOG);
        let text = match outcome {
            Ok(report) => {
                let logged = write_error_log(&log, &source, &report).is_ok();
                report_text(name, &report, logged.then_some(log.as_path()))
            }
            Err(error) => format!("Import into {name} failed: {error}"),
        };
        let _ = weak.upgrade_in_event_loop(move |window| {
            IMPORT_CANCEL.with(|c| *c.borrow_mut() = None);
            window.set_importing(false);
            window.set_import_status(text.into());
            refresh_status(&window);
            crate::db_list::refresh_if_showing(&window, name);
        });
    });
}

fn import_file(
    db_path: &Path,
    source: &Path,
    bulk: bool,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(ImportProgress, u64),
) -> Result<ImportReport, DbError> {
    let file = File::open(source)?;
    let total = file.metadata().map_or(0, |meta| meta.len());
    let mut db = Database::open_another(db_path)?;
    let progress = |progress| {
        on_progress(progress, total);
        if cancel.load(Ordering::Relaxed) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    // Reference collections run to millions of games: rebuild the position
    // index once at the end instead of game by game.
    if bulk {
        db.import_pgn_bulk(BufReader::new(file), progress)
    } else {
        db.import_pgn(BufReader::new(file), progress)
    }
}

/// Shows each database's game count on its source button.
pub fn refresh_status(window: &MainWindow) {
    let count = |name: &str| {
        OPEN.with(|open| {
            open.borrow()
                .iter()
                .find(|entry| entry.name == name)
                .map(|entry| count_text(entry.db.game_count().ok()))
                .unwrap_or_default()
        })
    };
    window.set_my_games_count(count(MY_GAMES).into());
    window.set_reference_count(count(REFERENCE).into());
    let games = with_database(MY_GAMES, |db| db.game_count().ok()).flatten();
    window.set_my_games_empty(games == Some(0));
}

/// How far an import is, 0 to 1 by bytes read; full while the index is
/// rebuilt; -1 when the file's size is unknown.
fn progress_fraction(progress: ImportProgress, total: u64) -> f32 {
    if progress.indexing {
        1.0
    } else if total == 0 {
        -1.0
    } else {
        (progress.bytes.min(total) as f64 / total as f64) as f32
    }
}

fn progress_text(name: &str, progress: ImportProgress, total: u64) -> String {
    let games = plural(progress.games, "game");
    if progress.indexing {
        return format!("{games} read. Building the position index for {name}…");
    }
    if total == 0 {
        return format!("Importing into {name}: {games} read…");
    }
    let percent = (progress.bytes.min(total) * 100) / total;
    format!("Importing into {name}: {games} read ({percent}%)…")
}

fn report_text(name: &str, report: &ImportReport, log: Option<&Path>) -> String {
    let verb = if report.cancelled {
        "Stopped. Imported"
    } else {
        "Imported"
    };
    let mut text = format!("{verb} {} into {name}", plural(report.added, "game"));
    let mut extras = Vec::new();
    if report.duplicates > 0 {
        extras.push(format!("{} already there", report.duplicates));
    }
    if !report.skipped.is_empty() {
        extras.push(format!("{} skipped", report.skipped.len()));
    }
    if !extras.is_empty() {
        text = format!("{text} ({})", extras.join(", "));
    }
    text.push('.');
    for error in report.skipped.iter().take(ERRORS_SHOWN) {
        text.push_str(&format!(" Game {}: {}.", error.number, error.reason));
    }
    if let (Some(log), false) = (log, report.skipped.is_empty()) {
        text.push_str(&format!(
            " Every skipped game is listed in {}.",
            log.display()
        ));
    }
    text
}

/// Writes the skipped games of the last import, one per line. An import
/// with nothing skipped removes the old log so it never misleads.
fn write_error_log(log: &Path, source: &Path, report: &ImportReport) -> std::io::Result<()> {
    if report.skipped.is_empty() {
        return match std::fs::remove_file(log) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let mut text = format!("Skipped games from {}\n", source.display());
    for error in &report.skipped {
        text.push_str(&format!("{error}\n"));
    }
    std::fs::write(log, text)
}

pub(crate) fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// "35,275", or "?" when the count cannot be read.
pub(crate) fn count_text(games: Option<u64>) -> String {
    let Some(games) = games else {
        return "?".to_owned();
    };
    let digits = games.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_reports_read_plainly() {
        let mut report = ImportReport {
            added: 120,
            duplicates: 3,
            ..ImportReport::default()
        };
        assert_eq!(
            report_text("My games", &report, None),
            "Imported 120 games into My games (3 already there)."
        );
        report.skipped.push(chal_db::GameError {
            number: 7,
            reason: "illegal move Ke9".into(),
        });
        report.cancelled = true;
        let text = report_text("My games", &report, Some(Path::new("/d/import-errors.log")));
        assert_eq!(
            text,
            "Stopped. Imported 120 games into My games (3 already there, 1 skipped). \
             Game 7: illegal move Ke9. Every skipped game is listed in /d/import-errors.log."
        );
    }

    #[test]
    fn progress_fraction_follows_bytes() {
        let at = |bytes, indexing| ImportProgress {
            games: 1,
            bytes,
            indexing,
        };
        assert_eq!(progress_fraction(at(50, false), 200), 0.25);
        assert_eq!(progress_fraction(at(500, false), 200), 1.0);
        assert_eq!(progress_fraction(at(50, true), 200), 1.0);
        assert_eq!(progress_fraction(at(50, false), 0), -1.0);
    }

    #[test]
    fn progress_shows_a_percentage_when_the_size_is_known() {
        let progress = ImportProgress {
            games: 500,
            bytes: 250,
            indexing: false,
        };
        assert_eq!(
            progress_text("Reference games", progress, 1000),
            "Importing into Reference games: 500 games read (25%)…"
        );
        assert_eq!(
            progress_text("Reference games", progress, 0),
            "Importing into Reference games: 500 games read…"
        );
    }

    #[test]
    fn only_pasting_from_a_database_suggests_a_save_destination() {
        assert_eq!(save_target("My games"), Some(MY_GAMES));
        assert_eq!(save_target("Reference games"), Some(REFERENCE));
        assert_eq!(save_target("file"), None);
        assert_eq!(save_target(""), None);
        assert_eq!(save_target("unknown"), None);
    }

    #[test]
    fn imports_go_to_the_listed_database() {
        assert_eq!(import_target("Reference games"), "Reference games");
        assert_eq!(import_target("My games"), "My games");
        assert_eq!(import_target("file"), "My games");
        let indexing = ImportProgress {
            games: 1,
            bytes: 9,
            indexing: true,
        };
        assert_eq!(
            progress_text("Reference games", indexing, 9),
            "1 game read. Building the position index for Reference games…"
        );
    }

    #[test]
    fn summaries_count_games() {
        assert_eq!(count_text(Some(0)), "0");
        assert_eq!(count_text(Some(999)), "999");
        assert_eq!(count_text(Some(35_275)), "35,275");
        assert_eq!(count_text(Some(1_234_567)), "1,234,567");
        assert_eq!(count_text(None), "?");
    }
}

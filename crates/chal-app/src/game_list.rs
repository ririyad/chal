// SPDX-License-Identifier: GPL-3.0-or-later
//! Opens a PGN file on a worker thread and fills the game list.

use std::cell::RefCell;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use chal_core::Game;
use chal_pgn::{GameError, GameSummary, read_game_at, read_summaries};
use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};

use crate::databases::plural;
use crate::file_picker;
use crate::players;
use crate::ui::{GameRow, MainWindow};

/// Games are sent to the UI in batches so a large file shows up gradually
/// without flooding the event loop.
const BATCH: usize = 500;
/// Skipped games listed by reason above the game list; the rest are counted.
const ERRORS_SHOWN: usize = 3;

thread_local! {
    /// The PGN file whose games are listed, so a clicked row can be loaded.
    static OPEN_FILE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Asks for a PGN file, then lists its games.
pub fn choose_and_open(window: &MainWindow) {
    file_picker::pick_file(window, file_picker::pgn_dialog(), open);
}

/// Lists the games of the PGN file at `path` in the background.
pub fn open(window: &MainWindow, path: PathBuf) {
    OPEN_FILE.with(|file| *file.borrow_mut() = Some(path.clone()));
    window.set_has_file(true);
    window.set_list_source("file".into());
    crate::open_page(window, "database");
    window.set_selected_game(0);
    crate::preview::show_selected(window);
    let rows = Rc::new(VecModel::<GameRow>::default());
    window.set_games(ModelRc::from(Rc::clone(&rows)));
    crate::remove_games::listed(window, "file");
    window.set_games_status(format!("Reading {}…", file_name(&path)).into());

    let weak = window.as_weak();
    std::thread::spawn(move || read_in_background(&path, &weak));
}

/// Shows the opened file's games again after a database was listed.
pub fn reopen(window: &MainWindow) {
    if let Some(path) = OPEN_FILE.with(|file| file.borrow().clone()) {
        open(window, path);
    }
}

/// The PGN file whose games are listed.
pub fn open_file() -> Option<PathBuf> {
    OPEN_FILE.with(|file| file.borrow().clone())
}

/// Reads game `number` of the PGN file at `path`, or says why it can't.
pub fn read(path: &Path, number: usize) -> Result<Game, String> {
    match File::open(path).and_then(|file| read_game_at(BufReader::new(file), number)) {
        Ok(Some(Ok(game))) => Ok(game),
        Ok(Some(Err(error))) => Err(format!("Could not load {error}.")),
        Ok(None) => Err(format!("Game {number} is no longer in the file.")),
        Err(error) => Err(format!("Could not read the file: {error}")),
    }
}

/// Loads game `number` of the open file onto the board, `ply` moves in, in
/// the background.
pub fn load_game(window: &MainWindow, number: usize, ply: usize) {
    let Some(path) = open_file() else {
        return;
    };
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let loaded = read(&path, number);
        let _ = weak.upgrade_in_event_loop(move |window| match loaded {
            Ok(game) => {
                let node = crate::reports::main_line_node(&game, ply);
                crate::show_game(&window, game, usize::MAX);
                crate::update_board(&window, |state| state.go_to(node));
            }
            Err(problem) => window.set_game_title(problem.into()),
        });
    });
}

fn read_in_background(path: &Path, weak: &Weak<MainWindow>) {
    let mut loaded = 0;
    let mut errors: Vec<GameError> = Vec::new();
    let mut batch: Vec<GameSummary> = Vec::new();

    let outcome = File::open(path).and_then(|file| {
        for item in read_summaries(BufReader::new(file)) {
            match item? {
                Ok(game) => batch.push(game),
                Err(err) => errors.push(err),
            }
            if batch.len() == BATCH {
                loaded += batch.len();
                send_rows(weak, std::mem::take(&mut batch));
            }
        }
        Ok(())
    });
    loaded += batch.len();
    send_rows(weak, batch);

    let file = file_name(path);
    let status = format!("{file}: {}", plural(loaded, "game"));
    let problem = match outcome {
        Ok(()) => skipped_text(&file, &errors),
        Err(err) => format!("Could not read {file}: {err}"),
    };
    let _ = weak.upgrade_in_event_loop(move |window| {
        window.set_games_status(status.into());
        if !problem.is_empty() {
            window.set_import_status(problem.into());
        }
    });
}

fn send_rows(weak: &Weak<MainWindow>, games: Vec<GameSummary>) {
    if games.is_empty() {
        return;
    }
    let _ = weak.upgrade_in_event_loop(move |window| {
        let model = window.get_games();
        if let Some(rows) = model.as_any().downcast_ref::<VecModel<GameRow>>() {
            let first = rows.row_count() == 0;
            rows.extend(games.iter().map(game_row));
            if first {
                crate::db_list::keep_selection(&window);
            }
        }
    });
}

fn game_row(game: &GameSummary) -> GameRow {
    RowParts {
        number: i64::try_from(game.number).unwrap_or(i64::MAX),
        white: &game.white,
        white_elo: game.white_elo,
        black: &game.black,
        black_elo: game.black_elo,
        result: &game.result,
        date: &game.date,
        event: &game.event,
        eco: &game.eco,
        ply_count: game.ply_count,
        reviewed: false,
        is_new: false,
        queue: "",
    }
    .row()
}

/// What a row of the game list shows, from a file or a database.
pub(crate) struct RowParts<'a> {
    pub number: i64,
    pub white: &'a str,
    pub white_elo: Option<u32>,
    pub black: &'a str,
    pub black_elo: Option<u32>,
    pub result: &'a str,
    pub date: &'a str,
    pub event: &'a str,
    pub eco: &'a str,
    pub ply_count: usize,
    pub reviewed: bool,
    pub is_new: bool,
    pub queue: &'a str,
}

impl RowParts<'_> {
    pub(crate) fn row(self) -> GameRow {
        let name = |name: &str| {
            if known(name) {
                name.to_owned()
            } else {
                "?".to_owned()
            }
        };
        let elo = |elo: Option<u32>| elo.map(|e| e.to_string()).unwrap_or_default();
        GameRow {
            number: i32::try_from(self.number).unwrap_or(i32::MAX),
            white: name(self.white).into(),
            white_elo: elo(self.white_elo).into(),
            black: name(self.black).into(),
            black_elo: elo(self.black_elo).into(),
            result: result_text(self.result).into(),
            date: players::date(self.date).into(),
            event: if known(self.event) { self.event } else { "" }.into(),
            eco: if known(self.eco) { self.eco } else { "" }.into(),
            moves: self.ply_count.div_ceil(2).to_string().into(),
            reviewed: self.reviewed,
            is_new: self.is_new,
            ticked: false,
            queue: self.queue.into(),
        }
    }
}

/// The result as the badge shows it: "1-0", "0-1", "½-½" or "*".
pub(crate) fn result_text(result: &str) -> &'static str {
    match result {
        "1-0" => "1-0",
        "0-1" => "0-1",
        "1/2-1/2" => "½-½",
        _ => "*",
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// PGN writes unknown values as "?" or with "?" digits, like "????.??.??".
pub(crate) fn known(value: &str) -> bool {
    !value.is_empty() && !value.chars().all(|c| matches!(c, '?' | '.'))
}

/// What was left out of the list and why; empty when nothing was.
fn skipped_text(file: &str, errors: &[GameError]) -> String {
    if errors.is_empty() {
        return String::new();
    }
    let mut text = format!("{file}: {} skipped.", plural(errors.len(), "game"));
    for err in errors.iter().take(ERRORS_SHOWN) {
        text.push_str(&format!("\nSkipped {err}."));
    }
    if errors.len() > ERRORS_SHOWN {
        text.push_str(&format!("\n…and {} more.", errors.len() - ERRORS_SHOWN));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> GameSummary {
        GameSummary {
            number: 1,
            white: "Rashed".into(),
            black: "Friend".into(),
            result: "1-0".into(),
            date: "2026.12.01".into(),
            event: "Casual game".into(),
            white_elo: Some(1650),
            ply_count: 7,
            ..GameSummary::default()
        }
    }

    #[test]
    fn formats_rows() {
        let row = game_row(&game());
        assert_eq!(
            (row.white.as_str(), row.white_elo.as_str()),
            ("Rashed", "1650")
        );
        assert_eq!((row.black.as_str(), row.black_elo.as_str()), ("Friend", ""));
        assert_eq!(row.result, "1-0");
        assert_eq!(
            (row.date.as_str(), row.event.as_str(), row.moves.as_str()),
            ("2026.12.01", "Casual game", "4")
        );
        assert_eq!(result_text("1/2-1/2"), "½-½");
    }

    #[test]
    fn leaves_out_unknown_values() {
        let game = GameSummary {
            date: "????.??.??".into(),
            event: "?".into(),
            white: "?".into(),
            result: "*".into(),
            ply_count: 1,
            ..GameSummary::default()
        };
        let row = game_row(&game);
        assert_eq!((row.date.as_str(), row.event.as_str()), ("", ""));
        assert_eq!((row.white.as_str(), row.black.as_str()), ("?", "?"));
        assert_eq!(row.result, "*");
    }

    #[test]
    fn lists_a_few_skipped_games() {
        let errors: Vec<GameError> = (1..=5)
            .map(|number| GameError {
                number,
                reason: "illegal move".into(),
            })
            .collect();
        assert_eq!(skipped_text("a.pgn", &[]), "");
        let text = skipped_text("a.pgn", &errors);
        assert!(text.starts_with("a.pgn: 5 games skipped.\nSkipped game 1: illegal move."));
        assert!(text.ends_with("…and 2 more."));
    }
}

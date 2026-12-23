// SPDX-License-Identifier: GPL-3.0-or-later
//! "Export…": writes the game on the board, or games from the list, to a
//! PGN file. Asks what to include, then where to save.

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use chal_analysis::{ExportError, ExportOptions, ReviewMark, export_game, export_games};
use chal_core::Game;
use chal_db::Database;
use slint::{ComponentHandle, Model};

use crate::game_list::known;
use crate::ui::MainWindow;
use crate::{databases, file_picker, remove_games, review, side_lines};

const ONE_GAME: &str = "Export this game";

/// What the open question is about, as it was when the user asked.
enum Export {
    Board {
        game: Box<Game>,
        plies: usize,
        marks: Vec<ReviewMark>,
    },
    Database {
        path: PathBuf,
        ids: Vec<i64>,
    },
}

thread_local! {
    /// What to write and the file name to suggest.
    static ASKED: RefCell<Option<(Export, String)>> = const { RefCell::new(None) };
}

/// Asks what to include from the game on the board.
pub fn ask_board(window: &MainWindow) {
    let (played, game, plies) = crate::games_on_board();
    let marks = review::marks(&played);
    let name = board_file_name(&game);
    ask(
        window,
        ONE_GAME,
        name,
        Export::Board {
            game: Box::new(game),
            plies,
            marks,
        },
    );
}

/// Asks what to include from the ticked games.
pub fn ask_ticked(window: &MainWindow) {
    let Some((name, ids)) = remove_games::ticked(window) else {
        return;
    };
    let title = format!("Export {}", games(ids.len()));
    ask_stored(window, &title, "Chal games.pgn".to_owned(), &name, ids);
}

/// Asks what to include from the database game highlighted in the list.
pub fn ask_selected(window: &MainWindow) {
    let selected = window.get_selected_game();
    let games = window.get_games();
    if let Some(row) = games.iter().find(|row| row.number == selected) {
        let file_name = game_file_name(&row.white, &row.black, &row.date);
        let database = window.get_list_source();
        let ids = vec![i64::from(selected)];
        ask_stored(window, ONE_GAME, file_name, &database, ids);
    }
}

fn ask_stored(window: &MainWindow, title: &str, file_name: String, database: &str, ids: Vec<i64>) {
    if ids
        .iter()
        .any(|&id| side_lines::waiting_for(database, id).is_some())
    {
        window.set_import_status(
            "Some side lines are not saved yet. Export once the import has finished.".into(),
        );
        return;
    }
    if let Some(path) = databases::path_of(database) {
        ask(window, title, file_name, Export::Database { path, ids });
    }
}

fn ask(window: &MainWindow, title: &str, file_name: String, export: Export) {
    ASKED.with(|asked| *asked.borrow_mut() = Some((export, file_name)));
    window.set_export_title(title.into());
}

/// The user chose what to include: asks where to save, then writes.
pub fn chosen(window: &MainWindow) {
    window.set_export_title("".into());
    let Some((export, file_name)) = ASKED.with(|asked| asked.borrow_mut().take()) else {
        return;
    };
    let options = ExportOptions {
        side_lines: window.get_export_side_lines(),
        comments: window.get_export_comments(),
        review: window.get_export_review(),
    };
    let dialog = file_picker::pgn_dialog().set_file_name(file_name);
    file_picker::pick_save(window, dialog, move |window, path| {
        write(window, export, options, with_extension(path));
    });
}

fn write(window: &MainWindow, export: Export, options: ExportOptions, path: PathBuf) {
    let from_board = matches!(export, Export::Board { .. });
    say(window, from_board, "Exporting…");
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let text = match write_file(&export, options, &path) {
            Ok(count) => format!("Exported {} to {}", games(count), file_name(&path)),
            Err(error) => format!("Could not export: {error}"),
        };
        let _ = weak.upgrade_in_event_loop(move |window| say(&window, from_board, &text));
    });
}

fn say(window: &MainWindow, from_board: bool, text: &str) {
    if from_board {
        side_lines::set_note(text);
        crate::refresh_side_lines(window);
    } else {
        window.set_import_status(text.into());
    }
}

/// Writes beside `path` first and then moves the file into place, so a
/// failed export never leaves half a file or loses the one being replaced.
fn write_file(export: &Export, options: ExportOptions, path: &Path) -> Result<usize, ExportError> {
    let part = part_path(path);
    let written = write_games(export, options, &part).and_then(|count| {
        std::fs::rename(&part, path)
            .map(|()| count)
            .map_err(Into::into)
    });
    if written.is_err() {
        // Nothing to clean up if the file could not even be created.
        let _ = std::fs::remove_file(&part);
    }
    written
}

fn write_games(export: &Export, options: ExportOptions, part: &Path) -> Result<usize, ExportError> {
    let mut out = BufWriter::new(File::create(part)?);
    let count = match export {
        Export::Board { game, plies, marks } => {
            out.write_all(export_game(game, *plies, marks, options).as_bytes())?;
            1
        }
        Export::Database { path, ids } => {
            export_games(&Database::open_another(path)?, ids, options, &mut out)?
        }
    };
    let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
    file.sync_all()?;
    Ok(count)
}

/// "games.pgn" is written as "games.pgn.1234.part".
fn part_path(path: &Path) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(format!(".{}.part", std::process::id()));
    name.into()
}

/// Adds ".pgn" to a name typed without an extension, which Linux's picker
/// leaves as it is. Not when that would replace a file nobody asked about.
fn with_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_some() {
        return path;
    }
    let named = path.with_extension("pgn");
    if named.exists() { path } else { named }
}

fn board_file_name(game: &Game) -> String {
    let tag = |name: &str| game.tag(name).unwrap_or_default();
    game_file_name(tag("White"), tag("Black"), tag("Date"))
}

/// "Rashed - Friend 2026.12.01.pgn", without what the game doesn't say.
fn game_file_name(white: &str, black: &str, date: &str) -> String {
    let players: Vec<&str> = [white, black].into_iter().filter(|p| known(p)).collect();
    let mut name = players.join(" - ");
    if name.is_empty() {
        name.push_str("Chal game");
    }
    if known(date) {
        name.push(' ');
        name.push_str(date);
    }
    // Characters that Windows does not allow in file names.
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .take(100)
        .collect();
    format!("{name}.pgn")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

fn games(count: usize) -> String {
    format!("{count} game{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: ExportOptions = ExportOptions {
        side_lines: true,
        comments: true,
        review: true,
    };

    fn board() -> Export {
        let mut game = Game::default();
        game.add_san(Game::ROOT, "e4").unwrap();
        Export::Board {
            game: Box::new(game),
            plies: 1,
            marks: Vec::new(),
        }
    }

    #[test]
    fn an_export_replaces_the_file_and_leaves_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pgn");
        std::fs::write(&path, "old").unwrap();
        assert_eq!(write_file(&board(), ALL, &path).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "1. e4 *\n");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_failed_export_keeps_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pgn");
        std::fs::write(&path, "old").unwrap();
        // A database that cannot be opened: its folder is a file.
        let export = Export::Database {
            path: path.join("x.sqlite"),
            ids: vec![1],
        };
        assert!(write_file(&export, ALL, &path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn names_get_an_extension_without_replacing_another_file() {
        let dir = tempfile::tempdir().unwrap();
        let bare = dir.path().join("games");
        let named = dir.path().join("games.pgn");
        assert_eq!(with_extension(bare.clone()), named);
        std::fs::write(&named, "").unwrap();
        assert_eq!(with_extension(bare.clone()), bare);
        assert_eq!(with_extension(named.clone()), named);
    }

    #[test]
    fn files_are_named_after_the_game() {
        let mut game = Game::default();
        assert_eq!(board_file_name(&game), "Chal game.pgn");
        let tags = [("White", "A/B"), ("Black", "C"), ("Date", "2026.12.01")];
        game.tags = tags.map(|(n, v)| (n.into(), v.into())).to_vec();
        assert_eq!(board_file_name(&game), "A-B - C 2026.12.01.pgn");
        game.tags[2].1 = "????.??.??".into();
        assert_eq!(board_file_name(&game), "A-B - C.pgn");
    }
}

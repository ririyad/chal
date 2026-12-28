// SPDX-License-Identifier: GPL-3.0-or-later
//! Removing games from a database: ticking rows in the game list, the
//! native confirmation, and the removal on a worker thread.

use std::cell::{Cell, RefCell};

use chal_db::{Database, Removed};
use rfd::{AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};
use slint::{ComponentHandle, Model};

use crate::databases::{self, plural};
use crate::ui::{GameRow, MainWindow};

const REMOVE: &str = "Remove";

thread_local! {
    /// The database the rows on screen came from. A search for another one
    /// may still be running, and ids mean nothing outside their database.
    static LISTED: RefCell<String> = const { RefCell::new(String::new()) };
    /// The row ticked last, where a Shift-click's range starts.
    static ANCHOR: Cell<Option<usize>> = const { Cell::new(None) };
    /// Set from the question until the games are gone, so a second press
    /// cannot ask again.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// Notes that the list now shows database `name`'s rows, none ticked.
pub fn listed(window: &MainWindow, name: &str) {
    LISTED.with(|listed| name.clone_into(&mut listed.borrow_mut()));
    ANCHOR.with(|anchor| anchor.set(None));
    window.set_ticked_games(0);
    crate::review_many::ticks_changed(window);
}

/// Whether the rows on screen are database `name`'s.
pub fn shows(window: &MainWindow, name: &str) -> bool {
    window.get_list_source() == name && LISTED.with(|listed| *listed.borrow() == name)
}

pub fn untick(window: &MainWindow) {
    tick_rows(window, |_, _| false);
    ANCHOR.with(|anchor| anchor.set(None));
}

/// Ticks or unticks row `index`; with `range`, every row from the last one
/// clicked to it takes that row's state.
pub fn row_clicked(window: &MainWindow, index: i32, range: bool) {
    let Ok(index) = usize::try_from(index) else {
        return;
    };
    let games = window.get_games();
    let ticked = |i| games.row_data(i).is_some_and(|row| row.ticked);
    let anchor = ANCHOR.with(Cell::get).filter(|_| range);
    let state = anchor.map_or(!ticked(index), ticked);
    let (first, last) = span(anchor.unwrap_or(index), index);
    tick_rows(window, |i, row| {
        if (first..=last).contains(&i) {
            state
        } else {
            row.ticked
        }
    });
    ANCHOR.with(|anchor| anchor.set(Some(index)));
}

/// Ticks every listed game, or none if all are ticked already.
pub fn toggle_all(window: &MainWindow) {
    let count = window.get_games().row_count();
    let all = usize::try_from(window.get_ticked_games()) == Ok(count);
    tick_rows(window, |_, _| !all);
}

/// The database on screen and the ids of its ticked games, if there are any.
pub fn ticked(window: &MainWindow) -> Option<(String, Vec<i64>)> {
    let name = window.get_list_source().to_string();
    if LISTED.with(|listed| *listed.borrow() != name) {
        return None;
    }
    let games = window.get_games();
    let ids: Vec<i64> = games
        .iter()
        .filter(|row| row.ticked)
        .map(|row| i64::from(row.number))
        .collect();
    (!ids.is_empty()).then_some((name, ids))
}

fn tick_rows(window: &MainWindow, state: impl Fn(usize, &GameRow) -> bool) {
    let games = window.get_games();
    let mut count = 0;
    for i in 0..games.row_count() {
        let Some(mut row) = games.row_data(i) else {
            continue;
        };
        let ticked = state(i, &row);
        count += i32::from(ticked);
        if row.ticked != ticked {
            row.ticked = ticked;
            games.set_row_data(i, row);
        }
    }
    window.set_ticked_games(count);
    crate::review_many::ticks_changed(window);
}

fn span(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// Asks, then removes the ticked games or, with none ticked, the
/// highlighted one.
pub fn ask(window: &MainWindow) {
    let name = window.get_list_source().to_string();
    if BUSY.with(Cell::get) || LISTED.with(|listed| *listed.borrow() != name) {
        return;
    }
    if window.get_importing() {
        window.set_import_status("Games can be removed once the import has finished.".into());
        return;
    }
    if window.get_syncing() {
        window.set_sync_status("Games can be removed once the sync has finished.".into());
        return;
    }
    let ticked = window.get_ticked_games() > 0;
    let highlighted = window.get_selected_game();
    let rows: Vec<GameRow> = window
        .get_games()
        .iter()
        .filter(|row| {
            if ticked {
                row.ticked
            } else {
                row.number == highlighted
            }
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    let (question, detail) = question(&name, &rows);
    let ids: Vec<i64> = rows.iter().map(|row| i64::from(row.number)).collect();
    let dialog = dialog(&question, &detail).set_parent(&window.window().window_handle());
    let weak = window.as_weak();
    BUSY.with(|busy| busy.set(true));
    // Fails only when no event loop runs; this is called from a callback.
    let spawned = slint::spawn_local(async move {
        let answer = dialog.show().await;
        match weak.upgrade() {
            Some(window) if confirmed(&answer) => remove(&window, name, ids),
            _ => BUSY.with(|busy| busy.set(false)),
        }
    });
    if spawned.is_err() {
        BUSY.with(|busy| busy.set(false));
    }
}

/// The question and what else goes, naming the game when there is one.
fn question(name: &str, rows: &[GameRow]) -> (String, String) {
    const GONE: &str = "This can't be undone.";
    match rows {
        [game] => {
            let review = if game.reviewed {
                " Its saved review goes too."
            } else {
                ""
            };
            let moves = match game.moves.as_str() {
                "1" => "1 move".to_owned(),
                moves => format!("{moves} moves"),
            };
            let details: Vec<&str> = [game.date.as_str(), game.event.as_str(), &moves]
                .into_iter()
                .filter(|detail| !detail.is_empty())
                .collect();
            (
                format!("Remove this game from {name}?"),
                format!(
                    "{} – {}\n{}\n\n{GONE}{review}",
                    game.white,
                    game.black,
                    details.join(" · ")
                ),
            )
        }
        _ => {
            let review = match rows.iter().filter(|row| row.reviewed).count() {
                0 => String::new(),
                1 => " One of them has a saved review, which goes too.".to_owned(),
                n => format!(" {n} of them have saved reviews, which go too."),
            };
            (
                format!("Remove {} games from {name}?", rows.len()),
                format!("{GONE}{review}"),
            )
        }
    }
}

/// The system's own warning box, a sheet on Chal's window on macOS.
fn dialog(question: &str, detail: &str) -> AsyncMessageDialog {
    let dialog = AsyncMessageDialog::new()
        .set_level(MessageLevel::Warning)
        // Windows' plain message box keeps its own OK and Cancel.
        .set_buttons(MessageButtons::OkCancelCustom(
            REMOVE.to_owned(),
            "Cancel".to_owned(),
        ));
    if cfg!(target_os = "macos") {
        dialog.set_title(question).set_description(detail)
    } else {
        // Elsewhere the title is only the window's caption.
        let text = format!("{question}\n\n{detail}");
        let text = if cfg!(target_os = "linux") {
            escape_markup(&text)
        } else {
            text
        };
        dialog.set_title("Remove games").set_description(text)
    }
}

/// Zenity, which draws the box on Linux, reads its text as markup.
fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn confirmed(answer: &MessageDialogResult) -> bool {
    match answer {
        MessageDialogResult::Ok => true,
        MessageDialogResult::Custom(button) => button == REMOVE,
        _ => false,
    }
}

fn remove(window: &MainWindow, name: String, ids: Vec<i64>) {
    let Some(path) = databases::path_of(&name) else {
        BUSY.with(|busy| busy.set(false));
        return;
    };
    window.set_import_status(format!("Removing from {name}…").into());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let removed = Database::open_another(&path).and_then(|mut db| db.remove_games(&ids));
        let _ = weak.upgrade_in_event_loop(move |window| {
            BUSY.with(|busy| busy.set(false));
            match removed {
                Ok(removed) => {
                    let syncs = window.get_has_accounts();
                    window.set_import_status(removed_text(&name, removed, syncs).into());
                    finish(&window, &name, &ids);
                }
                Err(error) => window.set_import_status(
                    format!("Could not remove from {name}: {error}. Nothing was removed.").into(),
                ),
            }
        });
    });
}

/// Brings everything that showed the removed games up to date. A game on
/// the board stays there, no longer tied to the database.
fn finish(window: &MainWindow, name: &str, ids: &[i64]) {
    crate::review::forget_removed(name, ids);
    crate::side_lines::forget_removed(name, ids);
    crate::sync::forget_removed(name, ids);
    if !window.get_syncing() {
        // "60 new games from Lichess." may no longer be true.
        window.set_sync_status("".into());
    }
    crate::refresh_side_lines(window);
    if window.get_list_source() == name {
        let rows: Vec<i64> = window
            .get_games()
            .iter()
            .map(|row| i64::from(row.number))
            .collect();
        let next = left_over(&rows, ids, i64::from(window.get_selected_game()));
        window.set_selected_game(i32::try_from(next).unwrap_or(0));
    }
    databases::refresh_status(window);
    crate::db_list::refresh_if_showing(window, name);
    crate::reports::games_removed(window);
    crate::review_many::show_state(window);
}

/// The game to highlight once `removed` are gone: `selected` if it stays,
/// else the next one that does, else the last; 0 when none is left.
fn left_over(rows: &[i64], removed: &[i64], selected: i64) -> i64 {
    let stays = |id: &&i64| !removed.contains(*id);
    let at = rows.iter().position(|&id| id == selected).unwrap_or(0);
    let (before, after) = rows.split_at(at);
    let next = after.iter().find(stays);
    next.or_else(|| before.iter().rev().find(stays))
        .copied()
        .unwrap_or(0)
}

/// What was removed and, for someone who syncs, what that means for synced
/// games.
fn removed_text(name: &str, removed: Removed, syncs: bool) -> String {
    let games = plural(removed.games, "game");
    let sync = match removed.synced {
        0 => "",
        _ if !syncs => "",
        1 if removed.games == 1 => " Syncing leaves it out; Settings can bring it back.",
        _ => " Syncing leaves synced games out; Settings can bring them back.",
    };
    format!("Removed {games} from {name}.{sync}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(white: &str, reviewed: bool) -> GameRow {
        GameRow {
            white: white.into(),
            black: "Friend".into(),
            date: "2026.12.01".into(),
            moves: "4".into(),
            reviewed,
            ..GameRow::default()
        }
    }

    #[test]
    fn one_game_is_named() {
        let (ask, detail) = question("My games", &[row("Rashed", true)]);
        assert_eq!(ask, "Remove this game from My games?");
        assert_eq!(
            detail,
            "Rashed – Friend\n2026.12.01 · 4 moves\n\n\
             This can't be undone. Its saved review goes too."
        );
    }

    #[test]
    fn several_games_are_counted_with_their_reviews() {
        let (ask, detail) = question("Reference games", &[row("A", false), row("B", false)]);
        assert_eq!(ask, "Remove 2 games from Reference games?");
        assert_eq!(detail, "This can't be undone.");
        let (_, detail) = question("Reference games", &[row("A", true), row("B", true)]);
        assert_eq!(
            detail,
            "This can't be undone. 2 of them have saved reviews, which go too."
        );
    }

    #[test]
    fn the_highlight_moves_to_a_game_that_is_left() {
        let rows = [4, 7, 9, 2];
        assert_eq!(left_over(&rows, &[4], 7), 7);
        assert_eq!(left_over(&rows, &[7, 9], 7), 2);
        assert_eq!(left_over(&rows, &[2, 9], 2), 7);
        assert_eq!(left_over(&rows, &rows, 7), 0);
        assert_eq!(left_over(&[], &[7], 7), 0);
    }

    #[test]
    fn says_how_to_get_synced_games_back() {
        let text =
            |games, synced, syncs| removed_text("My games", Removed { games, synced }, syncs);
        assert_eq!(text(2, 0, true), "Removed 2 games from My games.");
        assert_eq!(text(1, 1, false), "Removed 1 game from My games.");
        assert_eq!(
            text(1, 1, true),
            "Removed 1 game from My games. Syncing leaves it out; Settings can bring it back."
        );
        assert_eq!(
            text(60, 58, true),
            "Removed 60 games from My games. \
             Syncing leaves synced games out; Settings can bring them back."
        );
    }

    #[test]
    fn only_the_remove_button_confirms() {
        assert!(confirmed(&MessageDialogResult::Ok));
        assert!(confirmed(&MessageDialogResult::Custom("Remove".into())));
        assert!(!confirmed(&MessageDialogResult::Custom("Cancel".into())));
        assert!(!confirmed(&MessageDialogResult::Cancel));
    }

    #[test]
    fn names_are_safe_in_markup() {
        assert_eq!(escape_markup("A & <B>"), "A &amp; &lt;B&gt;");
    }
}

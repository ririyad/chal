// SPDX-License-Identifier: GPL-3.0-or-later
//! Keeping the moves the user adds on the board. In a database game they
//! save by themselves; another game can be saved to My games first. The game
//! as it was played never changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chal_core::Game;
use chal_db::Database;
use chal_pgn::write_game;
use slint::ComponentHandle;

use crate::board_state::BoardState;
use crate::ui::MainWindow;
use crate::{databases, db_list, players, review};

const MY_GAMES: &str = "My games";
/// How long a save may hold up the window while an import writes.
const SHORT_WAIT: Duration = Duration::from_millis(100);
const TRY_AGAIN: Duration = Duration::from_secs(2);
/// How long the last try, when Chal closes, waits.
const LAST_WAIT: Duration = Duration::from_secs(10);

/// A database's name and a game's id in it.
type Key = (String, i64);

thread_local! {
    /// Edits not in the database yet because an import had it locked.
    static WAITING: RefCell<HashMap<Key, String>> = RefCell::new(HashMap::new());
    static TIMER: slint::Timer = slint::Timer::default();
    /// What the last save had to say, until the board changes.
    static NOTE: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Saves the board's game after the user changed its moves.
pub fn save(window: &MainWindow, game: &Game) {
    let Some(key) = review::source() else {
        return;
    };
    WAITING.with(|waiting| waiting.borrow_mut().insert(key, write_game(game)));
    save_waiting(SHORT_WAIT);
    try_again_later(window);
}

/// Writes what is waiting and keeps what could not be written.
fn save_waiting(wait: Duration) {
    WAITING.with(|waiting| {
        waiting.borrow_mut().retain(|(name, id), pgn| {
            let saved = databases::with_database(name, |db| db.save_edits(*id, pgn, wait));
            !matches!(saved, Some(Ok(())))
        });
    });
}

fn any_waiting() -> bool {
    WAITING.with(|waiting| !waiting.borrow().is_empty())
}

fn try_again_later(window: &MainWindow) {
    if !any_waiting() {
        TIMER.with(slint::Timer::stop);
        return;
    }
    let weak = window.as_weak();
    TIMER.with(|timer| {
        timer.start(slint::TimerMode::Repeated, TRY_AGAIN, move || {
            save_waiting(SHORT_WAIT);
            if !any_waiting() {
                TIMER.with(slint::Timer::stop);
                if let Some(window) = weak.upgrade() {
                    crate::update_board(&window, |_| {});
                }
            }
        });
    });
}

/// Writes what is still waiting as Chal closes.
pub fn save_before_closing() {
    save_waiting(LAST_WAIT);
}

/// The unsaved edits of a game about to be opened, newer than the
/// database's.
pub fn waiting_for(name: &str, id: i64) -> Option<String> {
    WAITING.with(|waiting| waiting.borrow().get(&(name.to_owned(), id)).cloned())
}

/// Drops unsaved edits of games just removed: their ids can be reused.
pub fn forget_removed(name: &str, ids: &[i64]) {
    WAITING.with(|waiting| {
        waiting
            .borrow_mut()
            .retain(|(from, id), _| from != name || !ids.contains(id));
    });
}

/// Forgets the last save's message: another game or move is on the board.
pub fn clear_note() {
    NOTE.with(|note| note.borrow_mut().clear());
}

/// Shows `text` in the bar until the board changes.
pub fn set_note(text: impl Into<String>) {
    let text = text.into();
    NOTE.with(|note| *note.borrow_mut() = text);
}

/// Points the bar under the move list at the current move.
pub fn show(window: &MainWindow, state: &BoardState) {
    let source = review::source();
    let has_moves = state.game().next(Game::ROOT).is_some();
    window.set_line_can_delete(state.is_added(state.current()));
    window.set_line_can_undo(state.can_undo());
    window.set_line_can_save(source.is_none() && has_moves);
    window.set_line_can_export(has_moves);
    let note = NOTE.with(|note| note.borrow().clone());
    let text = if note.is_empty() {
        status(state, source.as_ref().map(|(name, _)| name.as_str())).to_owned()
    } else {
        note
    };
    window.set_line_status(text.into());
}

fn status(state: &BoardState, source: Option<&str>) -> &'static str {
    if any_waiting() {
        "Saves when the import has finished"
    } else if state.can_undo() {
        "Moves deleted"
    } else if state.in_finish(state.current()) {
        "Stockfish's finish is not saved"
    } else if source.is_none() {
        if state.game().next(Game::ROOT).is_none() {
            "Play a move to start"
        } else {
            "Not saved in My games"
        }
    } else if state.is_added(state.current()) {
        "Your side line, saved"
    } else {
        "Moves you add are saved"
    }
}

/// Saves a game that is in no database to My games, where its later side
/// lines save by themselves.
pub fn save_to_my_games(window: &MainWindow) {
    if review::source().is_some() {
        return;
    }
    let (mut played, mut whole, _) = crate::games_on_board();
    if played.next(Game::ROOT).is_none() {
        return;
    }
    if played.tags.is_empty() {
        let tags = own_analysis_tags(SystemTime::now());
        played.tags.clone_from(&tags);
        whole.tags = tags;
    }
    match add(&played, &whole) {
        Ok(Some((id, message))) => {
            // The board keeps its review, which can now be saved too.
            review::set_source(MY_GAMES, id);
            review::save_shown(&played);
            players::show(window, &played);
            databases::refresh_status(window);
            db_list::refresh_if_showing(window, MY_GAMES);
            crate::update_board(window, |state| state.now_stored(whole.tags));
            set_note(message);
        }
        Ok(None) => set_note("Already in My games, with other side lines"),
        Err(error) => set_note(format!("Could not save: {error}")),
    }
    crate::refresh_side_lines(window);
}

/// Adds the game to My games and returns its id and what to say. `None` if
/// it is there already with side lines that this would replace.
fn add(played: &Game, whole: &Game) -> Result<Option<(i64, &'static str)>, String> {
    let path = databases::path_of(MY_GAMES).ok_or("My games is not open")?;
    let result = Database::open_another(&path).and_then(|mut db| {
        let (id, added) = db.add_game(played)?;
        if !added && db.has_edits(id)? {
            return Ok(None);
        }
        db.save_edits(id, &write_game(whole), SHORT_WAIT)?;
        let message = if added {
            "Saved in My games"
        } else {
            "Saved with the copy in My games"
        };
        Ok(Some((id, message)))
    });
    result.map_err(|error| error.to_string())
}

/// Tags for moves played on an empty board, so they can be found again.
fn own_analysis_tags(now: SystemTime) -> Vec<(String, String)> {
    let days = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400);
    [
        ("Event", "My analysis".to_owned()),
        ("Date", pgn_date(days)),
        ("White", "?".to_owned()),
        ("Black", "?".to_owned()),
        ("Result", "*".to_owned()),
    ]
    .map(|(name, value)| (name.to_owned(), value))
    .to_vec()
}

/// The date `days` after 1 January 1970, as PGN writes it.
fn pgn_date(mut days: u64) -> String {
    let leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!("{year}.{month:02}.{:02}", days + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_as_pgn_writes_them() {
        assert_eq!(pgn_date(0), "1970.01.01");
        assert_eq!(pgn_date(59), "1970.03.01");
        assert_eq!(pgn_date(11_016), "2000.02.29");
        assert_eq!(pgn_date(20_453), "2025.12.31");
        assert_eq!(pgn_date(20_454), "2026.01.01");
    }

    #[test]
    fn the_bar_says_whether_moves_are_kept() {
        let mut game = Game::default();
        game.add_san(Game::ROOT, "e4").unwrap();
        let mut state = BoardState::with_game(game);
        assert_eq!(status(&state, None), "Not saved in My games");
        assert_eq!(status(&state, Some("Masters")), "Moves you add are saved");
        state.play_san("d4");
        assert_eq!(status(&state, Some("Masters")), "Your side line, saved");
        state.delete_line();
        assert_eq!(status(&state, Some("Masters")), "Moves deleted");
        assert_eq!(status(&BoardState::default(), None), "Play a move to start");
    }
}

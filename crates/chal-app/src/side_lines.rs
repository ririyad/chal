// SPDX-License-Identifier: GPL-3.0-or-later
//! Keeping the moves the user adds on the board. In a database game they
//! save by themselves; an unsaved game needs a destination first. The game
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
    let pending = source
        .as_ref()
        .is_some_and(|key| WAITING.with(|waiting| waiting.borrow().contains_key(key)));
    let text = if pending {
        "Saves when the import has finished".to_owned()
    } else if note.is_empty() {
        status(state, source.as_ref().map(|(name, _)| name.as_str()))
    } else {
        note
    };
    window.set_line_status(text.into());
}

fn status(state: &BoardState, source: Option<&str>) -> String {
    if state.can_undo() {
        "Moves deleted".into()
    } else if state.in_finish(state.current()) {
        "Stockfish's finish is not saved".into()
    } else if let Some(name) = source {
        if state.is_added(state.current()) {
            format!("Side line saved in {name}")
        } else {
            format!("Saved in {name}")
        }
    } else if state.game().next(Game::ROOT).is_none() {
        "Play a move to start".into()
    } else {
        "Unsaved game".into()
    }
}

/// Save once to the chosen database. Later edits and reviews use the
/// stored game's source, regardless of which database is being browsed.
pub fn save_game(window: &MainWindow) {
    if review::source().is_some() {
        return;
    }
    let Some(name) = databases::save_target(&window.get_save_destination()) else {
        return;
    };
    let (mut played, mut whole, _) = crate::games_on_board();
    if played.next(Game::ROOT).is_none() {
        return;
    }
    if played.tags.is_empty() {
        let tags = analysis_tags(name, SystemTime::now());
        played.tags.clone_from(&tags);
        whole.tags = tags;
    }
    match add(name, &played, &whole) {
        Ok(Some((id, added))) => {
            // The board keeps its review, which can now be saved too.
            review::set_source(name, id);
            review::save_shown(&played);
            players::show(window, &played);
            databases::refresh_status(window);
            db_list::refresh_if_showing(window, name);
            crate::update_board(window, |state| state.now_stored(whole.tags));
            if !added {
                set_note(format!("Saved with the copy in {name}"));
            }
        }
        Ok(None) => set_note(format!("Already in {name}. Save skipped.")),
        Err(error) => set_note(format!("Could not save: {error}")),
    }
    crate::refresh_side_lines(window);
}

/// Check duplicates only in the selected database. Never replace a
/// previously edited copy with the current board's variations.
fn add(name: &str, played: &Game, whole: &Game) -> Result<Option<(i64, bool)>, String> {
    let path = databases::path_of(name).ok_or_else(|| format!("{name} is not open"))?;
    Database::open_another(&path)
        .and_then(|mut db| {
            let (id, added) = db.add_game(played)?;
            if !added && db.has_edits(id)? {
                return Ok(None);
            }
            db.save_edits(id, &write_game(whole), SHORT_WAIT)?;
            Ok(Some((id, added)))
        })
        .map_err(|error| error.to_string())
}

/// Tags for moves played on an empty board, so they can be found again.
fn analysis_tags(destination: &str, now: SystemTime) -> Vec<(String, String)> {
    let event = if destination == databases::REFERENCE {
        "Reference game"
    } else {
        "My analysis"
    };
    let days = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400);
    [
        ("Event", event.to_owned()),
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
    use crate::databases::{MY_GAMES, REFERENCE};

    #[test]
    fn reference_saves_reuse_the_existing_file_and_keep_duplicates_separate() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("masters.chal.sqlite");
        let played = crate::game_list::pasted_game("1. e4 e5 *").unwrap();
        let whole = crate::game_list::pasted_game("1. e4 e5 (1... c5) *").unwrap();
        let (id, _) = Database::open(&legacy).unwrap().add_game(&played).unwrap();

        assert!(databases::open_in(dir.path()).is_empty());
        assert_eq!(add(REFERENCE, &played, &whole).unwrap(), Some((id, false)));
        assert_eq!(
            databases::with_database(MY_GAMES, |db| db.game_count().unwrap()),
            Some(0)
        );
        assert!(add(REFERENCE, &played, &played).unwrap().is_none());
        assert!(add(MY_GAMES, &played, &played).unwrap().unwrap().1);

        let stored = Database::open_another(&legacy)
            .unwrap()
            .board_game(id)
            .unwrap()
            .unwrap();
        assert!(stored.pgn.contains("c5"));
        assert_eq!(
            databases::with_database(REFERENCE, |db| db.game_count().unwrap()),
            Some(1)
        );
    }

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
        assert_eq!(status(&state, None), "Unsaved game");
        assert_eq!(
            status(&state, Some(databases::REFERENCE)),
            "Saved in Reference games"
        );
        state.play_san("d4");
        assert_eq!(
            status(&state, Some(databases::REFERENCE)),
            "Side line saved in Reference games"
        );
        state.delete_line();
        assert_eq!(status(&state, Some(databases::REFERENCE)), "Moves deleted");
        assert_eq!(status(&BoardState::default(), None), "Play a move to start");
    }
}

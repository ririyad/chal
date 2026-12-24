// SPDX-License-Identifier: GPL-3.0-or-later
//! "Play it out": Stockfish plays both sides on from the end of a game that
//! had a winner but no checkmate. Its moves show under their own heading
//! and are never saved.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chal_analysis::{PLAYOUT_MOVES, PlayoutEnd, PlayoutError, PlayoutMove, play_out};
use chal_core::{Color, Game, NodeId};
use chal_engine::{Engine, Limit};
use slint::{ComponentHandle, Weak};

use crate::board_state::BoardState;
use crate::players;
use crate::settings::Settings;
use crate::ui::{MainWindow, PlayOutInfo};

/// Enough to win a won game without a long wait; mates near the end are
/// found at once.
const LIMIT: Limit = Limit {
    depth: Some(30),
    movetime: Some(Duration::from_millis(500)),
};

struct Run {
    /// Tells this run's late moves from a newer one's.
    id: u64,
    cancel: Arc<AtomicBool>,
}

/// How the last playout on this board ended.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Over(PlayoutEnd),
    Stopped,
    Failed(String),
}

thread_local! {
    static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
    static OUTCOME: RefCell<Option<Outcome>> = const { RefCell::new(None) };
}

pub fn is_running() -> bool {
    RUN.with(|run| run.borrow().is_some())
}

fn is_current(id: u64) -> bool {
    RUN.with(|run| run.borrow().as_ref().is_some_and(|run| run.id == id))
}

fn set_outcome(outcome: Option<Outcome>) {
    OUTCOME.with(|current| *current.borrow_mut() = outcome);
}

/// The bar's button: starts a playout, stops the one running, or takes a
/// finished one off the board.
pub fn clicked(window: &MainWindow) {
    if is_running() {
        stop();
        // Stopped before the first move, it can simply be started again.
        set_outcome(crate::has_finish().then_some(Outcome::Stopped));
        crate::update_board(window, |_| {});
        return;
    }
    set_outcome(None);
    if crate::has_finish() {
        crate::update_board(window, BoardState::remove_finish);
        return;
    }
    if let Some(path) = crate::engine_setup::engine_path() {
        start(window, path);
    }
}

/// Stops and forgets the playout: another game is about to be shown.
pub fn leave() {
    stop();
    set_outcome(None);
}

fn stop() {
    if let Some(run) = RUN.with(|run| run.borrow_mut().take()) {
        run.cancel.store(true, Ordering::Relaxed);
    }
}

fn start(window: &MainWindow, path: PathBuf) {
    let game = crate::played_game();
    let from = game.line_end(Game::ROOT);
    if loser(&game, from).is_none() {
        return;
    }
    let id = NEXT_ID.with(|next| next.replace(next.get() + 1));
    let cancel = Arc::new(AtomicBool::new(false));
    RUN.with(|run| {
        *run.borrow_mut() = Some(Run {
            id,
            cancel: Arc::clone(&cancel),
        });
    });
    crate::update_board(window, |state| state.go_to(from));

    let weak = window.as_weak();
    let settings = Settings::load();
    std::thread::spawn(move || {
        let result = Engine::start(&path)
            .and_then(|mut engine| {
                crate::analysis::apply_options(&mut engine, &settings)?;
                engine.new_game()?;
                Ok(engine)
            })
            .map_err(PlayoutError::from)
            .and_then(|mut engine| {
                play_out(&mut engine, &game, from, LIMIT, |step| {
                    show_move(&weak, id, step);
                    !cancel.load(Ordering::Relaxed)
                })
            });
        finish(&weak, id, result);
    });
}

fn show_move(weak: &Weak<MainWindow>, id: u64, step: PlayoutMove) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        if is_current(id) {
            crate::update_board(&window, |state| {
                state.add_finish_move(&step.san, step.eval_before);
            });
        }
    });
}

fn finish(weak: &Weak<MainWindow>, id: u64, result: Result<PlayoutEnd, PlayoutError>) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        if !is_current(id) {
            return;
        }
        stop();
        set_outcome(Some(match result {
            Ok(end) => Outcome::Over(end),
            Err(error) => Outcome::Failed(error.to_string()),
        }));
        crate::update_board(&window, |_| {});
    });
}

/// Brings the bar, the list's scrolling and the "Stockfish's move" badge
/// up to date with the board.
pub fn show(window: &MainWindow, state: &BoardState) {
    // Every start and end of a playout comes by here.
    crate::review_many::game_page_changed(window);
    let running = is_running();
    let outcome = OUTCOME.with(|outcome| outcome.borrow().clone());
    window.set_play_out_info(info(state, running, outcome.as_ref()));
    window.set_explanation_engine_move(state.finish().contains(&state.current()));
    // Follow the new moves, unless the user is looking at another one.
    let watching = running && !state.finish().is_empty() && state.end() == Some(state.current());
    let last_row = slint::Model::row_count(&window.get_move_lines()).checked_sub(1);
    window.set_growing_line(
        last_row
            .filter(|_| watching)
            .and_then(|row| i32::try_from(row).ok())
            .unwrap_or(-1),
    );
}

fn info(state: &BoardState, running: bool, outcome: Option<&Outcome>) -> PlayOutInfo {
    let game = state.game();
    let Some((end, loser)) = state.end().and_then(|end| Some((end, loser(game, end)?))) else {
        return PlayOutInfo::default();
    };
    let added = state.finish().len();
    let (title, detail, button) = if running {
        let detail = if added == 0 {
            "Starting Stockfish".to_owned()
        } else {
            format!("{} so far", moves(added))
        };
        ("Playing it out…".to_owned(), detail, "Stop")
    } else if let Some(outcome) = outcome {
        let (title, detail) = result_text(state, end, outcome);
        let button = if added == 0 { "Try again" } else { "Remove" };
        (title, detail, button)
    } else {
        // At another move it is not "here" that the game ended.
        let here = if state.current() == end { " here" } else { "" };
        (
            format!("{}{here}", how_it_ended(game, loser)),
            "See how it would have finished".to_owned(),
            "Play it out",
        )
    };
    PlayOutInfo {
        title: title.into(),
        detail: detail.into(),
        button: button.into(),
        main: !running && outcome.is_none(),
    }
}

/// Who lost a game that ended at `end` without checkmate or stalemate.
fn loser(game: &Game, end: NodeId) -> Option<Color> {
    let position = &game.node(end).position;
    if end == Game::ROOT || position.is_checkmate() || position.is_stalemate() {
        return None;
    }
    match game.tag("Result")? {
        "1-0" => Some(Color::Black),
        "0-1" => Some(Color::White),
        _ => None,
    }
}

/// "Spassky resigned". PGN seldom says how a game ended; without a
/// word on it, it was almost certainly a resignation.
fn how_it_ended(game: &Game, loser: Color) -> String {
    let name = surname(game, loser);
    let termination = game.tag("Termination").unwrap_or_default().to_lowercase();
    if termination.contains("time") {
        format!("{name} lost on time")
    } else if ["abandon", "forfeit", "infraction", "adjudication"]
        .iter()
        .any(|word| termination.contains(word))
    {
        format!("{name} lost")
    } else {
        format!("{name} resigned")
    }
}

/// "Fischer" from "Fischer, Robert James"; other names whole.
fn surname(game: &Game, colour: Color) -> String {
    let name = players::player(game, colour).name;
    name.split(',').next().unwrap_or_default().trim().to_owned()
}

/// The bar's title and detail after a playout.
fn result_text(state: &BoardState, end: NodeId, outcome: &Outcome) -> (String, String) {
    let game = state.game();
    let last = state.finish().last().copied().unwrap_or(end);
    let number = game.move_number(last);
    let added = moves(state.finish().len());
    let draw = |how: &str| (format!("Drawn on move {number}"), how.to_owned());
    match outcome {
        Outcome::Over(PlayoutEnd::Checkmate) => {
            let winner = surname(game, !game.node(last).position.side_to_move());
            (
                format!("{winner} mates on move {number}"),
                format!("{added} after the game ended"),
            )
        }
        Outcome::Over(PlayoutEnd::Stalemate) => draw("Stalemate"),
        Outcome::Over(PlayoutEnd::Repetition) => draw("The same position came up three times"),
        Outcome::Over(PlayoutEnd::FiftyMoves) => draw("50 moves without a capture or a pawn move"),
        Outcome::Over(PlayoutEnd::InsufficientMaterial) => draw("Too few pieces left to mate"),
        Outcome::Over(PlayoutEnd::MoveLimit) => (
            format!("No mate after {PLAYOUT_MOVES} moves"),
            "Stockfish stopped there".to_owned(),
        ),
        Outcome::Stopped => ("Stopped".to_owned(), format!("{added} added")),
        Outcome::Failed(error) => ("Stockfish stopped".to_owned(), error.clone()),
    }
}

/// "7 moves" for 13 or 14 plies.
fn moves(plies: usize) -> String {
    match plies.div_ceil(2) {
        1 => "1 move".to_owned(),
        count => format!("{count} moves"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1. f3 e5 2. g4, and White resigns.
    fn state(result: &str, termination: &str) -> BoardState {
        let mut game = Game::default();
        game.tags = [
            ("White", "Spassky, Boris"),
            ("Black", "Fischer, Robert James"),
            ("Result", result),
            ("Termination", termination),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .to_vec();
        let mut node = Game::ROOT;
        for san in ["f3", "e5", "g4"] {
            node = game.add_san(node, san).unwrap();
        }
        BoardState::with_game(game)
    }

    fn texts(info: &PlayOutInfo) -> [&str; 3] {
        [&info.title, &info.detail, &info.button]
    }

    #[test]
    fn offers_a_playout_only_for_a_loss_without_mate() {
        let mut resigned = state("0-1", "Normal");
        let offered = info(&resigned, false, None);
        assert_eq!(offered.title, "Spassky resigned");
        resigned.go_to_end();
        let offered = info(&resigned, false, None);
        assert_eq!(
            texts(&offered),
            [
                "Spassky resigned here",
                "See how it would have finished",
                "Play it out"
            ]
        );
        assert!(offered.main);
        for result in ["1/2-1/2", "*"] {
            assert_eq!(info(&state(result, ""), false, None).title, "");
        }
        assert_eq!(info(&BoardState::default(), false, None).title, "");

        let mut mated = state("0-1", "").game().clone();
        let end = mated.line_end(Game::ROOT);
        mated.add_san(end, "Qh4#").unwrap();
        assert_eq!(info(&BoardState::with_game(mated), false, None).title, "");
    }

    #[test]
    fn says_how_the_game_was_lost() {
        let title = |termination| how_it_ended(state("1-0", termination).game(), Color::Black);
        assert_eq!(title("Time forfeit"), "Fischer lost on time");
        assert_eq!(title("Abandoned"), "Fischer lost");
        assert_eq!(title("X won by resignation"), "Fischer resigned");
    }

    #[test]
    fn follows_the_playout() {
        let mut state = state("0-1", "");
        assert_eq!(texts(&info(&state, true, None))[1], "Starting Stockfish");
        state.add_finish_move("Qh4#", None);
        assert_eq!(
            texts(&info(&state, true, None)),
            ["Playing it out…", "1 move so far", "Stop"]
        );
        let mated = Outcome::Over(PlayoutEnd::Checkmate);
        assert_eq!(
            texts(&info(&state, false, Some(&mated))),
            [
                "Fischer mates on move 2",
                "1 move after the game ended",
                "Remove"
            ]
        );
        let failed = Outcome::Failed("the engine stopped running".into());
        let nothing_added = self::state("0-1", "");
        assert_eq!(
            texts(&info(&nothing_added, false, Some(&failed)))[2],
            "Try again"
        );
        let drawn = Outcome::Over(PlayoutEnd::Repetition);
        assert_eq!(info(&state, false, Some(&drawn)).title, "Drawn on move 2");
    }
}

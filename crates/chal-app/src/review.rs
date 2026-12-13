// SPDX-License-Identifier: GPL-3.0-or-later
//! "Review game": analyses the main line of the game on the board in the
//! background and writes each evaluation into the move list.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chal_analysis::{
    Classification, GameReview, MoveJudgement, ReviewError, Summary, explain_judgement,
    judge_moves, review_game, summarize,
};
use chal_core::{Color, NodeId};
use chal_engine::{Engine, Limit};
use slint::{ComponentHandle, Weak};

use crate::ui::MainWindow;

/// CLAUDE.md's default: depth 18 or one second per move, whichever is first.
const LIMIT: Limit = Limit {
    depth: Some(18),
    movetime: Some(Duration::from_secs(1)),
};

struct Running {
    cancel: Arc<AtomicBool>,
    /// Which run this is, so a cancelled run's late result is ignored.
    id: u64,
}

thread_local! {
    static RUNNING: Cell<Option<u64>> = const { Cell::new(None) };
    static CANCEL: std::cell::RefCell<Option<Arc<AtomicBool>>> = const { std::cell::RefCell::new(None) };
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
    /// How each reviewed move was judged, for the move list.
    static JUDGED: RefCell<HashMap<NodeId, Classification>> = RefCell::new(HashMap::new());
    /// The review's explanation of each move, refutations included.
    static EXPLAINED: RefCell<HashMap<NodeId, String>> = RefCell::new(HashMap::new());
}

/// The reviewed explanation of a move, if the game on the board has one.
pub fn explanation(node: NodeId) -> Option<String> {
    EXPLAINED.with(|explained| explained.borrow().get(&node).cloned())
}

/// The judgement of a reviewed move, if the game on the board has one.
pub fn classification(node: NodeId) -> Option<Classification> {
    JUDGED.with(|judged| judged.borrow().get(&node).copied())
}

/// Starts a review, or cancels the one running.
pub fn toggle(window: &MainWindow) {
    if RUNNING.with(Cell::get).is_some() {
        cancel(window);
        return;
    }
    let Some(path) = crate::engine_setup::engine_path() else {
        window.set_review_status("Choose an engine first.".into());
        return;
    };
    let game = crate::current_game();
    if game.next(chal_core::Game::ROOT).is_none() {
        window.set_review_status("There are no moves to review.".into());
        return;
    }
    let run = Running {
        cancel: Arc::new(AtomicBool::new(false)),
        id: NEXT_ID.with(|next| {
            next.set(next.get() + 1);
            next.get()
        }),
    };
    RUNNING.with(|running| running.set(Some(run.id)));
    CANCEL.with(|cancel| *cancel.borrow_mut() = Some(Arc::clone(&run.cancel)));
    window.set_reviewing(true);
    window.set_review_status("Starting the engine…".into());

    let weak = window.as_weak();
    std::thread::spawn(move || {
        let result = Engine::start(&path)
            .map_err(ReviewError::from)
            .and_then(|mut engine| {
                engine.new_game()?;
                review_game(&mut engine, &game, LIMIT, |done, total| {
                    show_progress(&weak, run.id, done, total);
                    !run.cancel.load(Ordering::Relaxed)
                })
            });
        finish(&weak, run.id, result);
    });
}

/// Stops a running review and forgets the last one's judgements, because
/// the board is about to show a different game.
pub fn cancel(window: &MainWindow) {
    JUDGED.with(|judged| judged.borrow_mut().clear());
    EXPLAINED.with(|explained| explained.borrow_mut().clear());
    window.set_review_status("".into());
    if let Some(flag) = CANCEL.with(|cancel| cancel.borrow_mut().take()) {
        flag.store(true, Ordering::Relaxed);
    }
    if RUNNING.with(|running| running.take()).is_some() {
        window.set_review_status("Review cancelled.".into());
    }
    window.set_reviewing(false);
}

fn is_current(id: u64) -> bool {
    RUNNING.with(Cell::get) == Some(id)
}

fn show_progress(weak: &Weak<MainWindow>, id: u64, done: usize, total: usize) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        if is_current(id) {
            window.set_review_status(format!("Reviewing… {done} of {total} positions").into());
        }
    });
}

fn finish(weak: &Weak<MainWindow>, id: u64, result: Result<GameReview, ReviewError>) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        if !is_current(id) {
            return;
        }
        RUNNING.with(|running| running.set(None));
        window.set_review_status("".into());
        CANCEL.with(|cancel| cancel.borrow_mut().take());
        window.set_reviewing(false);
        match result {
            Ok(review) => {
                // The game on the board is the one reviewed: loading another
                // game or resetting cancels the review first.
                let game = crate::current_game();
                let judgements = judge_moves(&game, &review);
                EXPLAINED.with(|explained| {
                    *explained.borrow_mut() = judgements
                        .iter()
                        .map(|j| (j.node, explain_judgement(&game, &review, j)))
                        .collect();
                });
                JUDGED.with(|judged| {
                    *judged.borrow_mut() = judgements
                        .iter()
                        .map(|j| (j.node, j.classification))
                        .collect();
                });
                crate::update_game(&window, |game| review.apply_evals(game));
                window.set_review_status(summary_text(&judgements).into());
            }
            Err(ReviewError::Cancelled) => {}
            Err(err) => window.set_review_status(format!("Review stopped: {err}").into()),
        }
    });
}

/// "Accuracy: White 84.2, Black 61.0", then one line of mistakes per side.
fn summary_text(judgements: &[MoveJudgement]) -> String {
    let white = summarize(judgements, Color::White);
    let black = summarize(judgements, Color::Black);
    let accuracy = |summary: &Summary| {
        summary
            .accuracy
            .map_or_else(|| "–".to_owned(), |a| format!("{a:.1}"))
    };
    format!(
        "Accuracy: White {}, Black {}\nWhite: {}\nBlack: {}",
        accuracy(&white),
        accuracy(&black),
        error_counts(&white),
        error_counts(&black)
    )
}

fn error_counts(summary: &Summary) -> String {
    let count = |n: usize, word: &str| {
        let plural = if n == 1 { "" } else { "s" };
        format!("{n} {word}{plural}")
    };
    format!(
        "{}, {}, {}",
        count(summary.inaccuracies, "inaccuracy").replace("inaccuracys", "inaccuracies"),
        count(summary.mistakes, "mistake"),
        count(summary.blunders, "blunder")
    )
}

/// The name the move list uses to colour a judged move.
pub fn class_name(classification: Classification) -> &'static str {
    match classification {
        Classification::Best => "best",
        Classification::Good => "good",
        Classification::Inaccuracy => "inaccuracy",
        Classification::Mistake => "mistake",
        Classification::Blunder => "blunder",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judgement(mover: Color, classification: Classification, accuracy: f64) -> MoveJudgement {
        MoveJudgement {
            node: NodeId(1),
            mover,
            classification,
            win_drop: 0.0,
            accuracy,
            best_move: None,
        }
    }

    #[test]
    fn summary_text_reads_naturally() {
        let judgements = [
            judgement(Color::White, Classification::Best, 100.0),
            judgement(Color::White, Classification::Inaccuracy, 70.0),
            judgement(Color::Black, Classification::Blunder, 10.0),
        ];
        assert_eq!(
            summary_text(&judgements),
            "Accuracy: White 85.0, Black 10.0\n\
             White: 1 inaccuracy, 0 mistakes, 0 blunders\n\
             Black: 0 inaccuracies, 0 mistakes, 1 blunder"
        );
    }
}

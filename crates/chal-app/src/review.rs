// SPDX-License-Identifier: GPL-3.0-or-later
//! "Review game": analyses the main line of the game on the board in the
//! background and writes each evaluation into the move list.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chal_analysis::{GameReview, ReviewError, review_game};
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

/// Stops a running review; its partial result is dropped.
pub fn cancel(window: &MainWindow) {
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
        CANCEL.with(|cancel| cancel.borrow_mut().take());
        window.set_reviewing(false);
        match result {
            Ok(review) => {
                let positions = review.positions.len();
                // The game on the board is the one reviewed: loading another
                // game or resetting cancels the review first.
                crate::update_game(&window, |game| review.apply_evals(game));
                window.set_review_status(
                    format!("Reviewed {positions} positions. Evaluations are in the move list.")
                        .into(),
                );
            }
            Err(ReviewError::Cancelled) => {}
            Err(err) => window.set_review_status(format!("Review stopped: {err}").into()),
        }
    });
}

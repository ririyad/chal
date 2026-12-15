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
    judge_moves, review_from_stored, review_game, stored_review, summarize,
};
use chal_core::{Color, Game, NodeId};
use chal_engine::{Engine, Limit};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use crate::settings::Settings;
use crate::ui::{GraphMark, MainWindow};

/// The review's search per position from Settings: a depth or a time,
/// whichever comes first (by default depth 18 or one second).
fn limit(settings: &Settings) -> Limit {
    Limit {
        depth: Some(settings.review_depth),
        movetime: Some(Duration::from_millis(u64::from(settings.review_ms))),
    }
}

/// What the eval graph and explanation panel need from a finished review.
struct Reviewed {
    /// The start position's node, then each main-line move's.
    nodes: Vec<NodeId>,
    /// The engine's best line from each of those positions, in SAN.
    lines: Vec<Vec<String>>,
}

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
    /// The reviewed line, for the eval graph and the engine line.
    static REVIEWED: RefCell<Option<Reviewed>> = const { RefCell::new(None) };
    /// The review's explanation of each move, refutations included.
    static EXPLAINED: RefCell<HashMap<NodeId, String>> = RefCell::new(HashMap::new());
    /// The database and game id the board's game was opened from, so a
    /// finished review can be saved with it.
    static SOURCE: RefCell<Option<(String, i64)>> = const { RefCell::new(None) };
}

/// Notes that the game on the board came from database `name` and shows its
/// saved review, if it has one. Call after the game is on the board.
pub fn open_stored(window: &MainWindow, name: &str, id: i64) {
    SOURCE.with(|source| *source.borrow_mut() = Some((name.to_owned(), id)));
    let rows = crate::databases::with_database(name, |db| db.load_analyses(id));
    let rows = match rows {
        Some(Ok(rows)) => rows,
        Some(Err(error)) => {
            window.set_review_status(format!("Could not read the saved review: {error}").into());
            return;
        }
        None => return,
    };
    let game = crate::current_game();
    if let Some(review) = review_from_stored(&game, &rows) {
        show_review(window, &game, &review);
    }
}

/// Forgets where the board's game came from: it is about to be replaced.
pub fn forget_source() {
    SOURCE.with(|source| source.borrow_mut().take());
}

/// Saves a finished review with the database game it belongs to, if the
/// reviewed main line is still that game's main line.
fn save(game: &Game, review: &GameReview, engine_id: &str) -> Option<String> {
    let (name, id) = SOURCE.with(|source| source.borrow().clone())?;
    let result = crate::databases::with_database(&name, |db| {
        let Some(stored) = db.game(id)? else {
            return Ok(false);
        };
        if main_line(&stored) != main_line(game) {
            return Ok(false);
        }
        db.save_analyses(id, &stored_review(game, review, engine_id))?;
        Ok::<_, chal_db::DbError>(true)
    })?;
    match result {
        Ok(true) => Some(format!("Saved in {name}.")),
        Ok(false) => None,
        Err(error) => Some(format!("Could not save the review: {error}")),
    }
}

/// The main line's moves in SAN.
fn main_line(game: &Game) -> Vec<String> {
    std::iter::successors(game.next(Game::ROOT), |&id| game.next(id))
        .filter_map(|id| game.node(id).played.as_ref().map(|p| p.san.clone()))
        .collect()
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
    let settings = Settings::load();
    std::thread::spawn(move || {
        let result = Engine::start(&path)
            .map_err(ReviewError::from)
            .and_then(|mut engine| {
                crate::analysis::apply_options(&mut engine, &settings)?;
                // The second line tells when the move played was the only
                // good one ("Great").
                engine.set_option("MultiPV", "2")?;
                engine.new_game()?;
                let review = review_game(&mut engine, &game, limit(&settings), |done, total| {
                    show_progress(&weak, run.id, done, total);
                    !run.cancel.load(Ordering::Relaxed)
                })?;
                Ok((review, engine.name().to_owned()))
            });
        finish(&weak, run.id, game, result);
    });
}

/// Stops a running review and forgets the last one's judgements, because
/// the board is about to show a different game.
pub fn cancel(window: &MainWindow) {
    JUDGED.with(|judged| judged.borrow_mut().clear());
    EXPLAINED.with(|explained| explained.borrow_mut().clear());
    REVIEWED.with(|reviewed| reviewed.borrow_mut().take());
    window.set_graph_wins(ModelRc::default());
    window.set_graph_marks(ModelRc::default());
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

fn finish(
    weak: &Weak<MainWindow>,
    id: u64,
    game: Game,
    result: Result<(GameReview, String), ReviewError>,
) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        if !is_current(id) {
            return;
        }
        RUNNING.with(|running| running.set(None));
        window.set_review_status("".into());
        CANCEL.with(|cancel| cancel.borrow_mut().take());
        window.set_reviewing(false);
        match result {
            Ok((review, engine_id)) => {
                // The game on the board is the one reviewed (loading another
                // game or resetting cancels the review first), though moves
                // may have been added since; node ids stay valid.
                show_review(&window, &game, &review);
                if let Some(saved) = save(&game, &review, &engine_id) {
                    let status = window.get_review_status();
                    window.set_review_status(format!("{status}\n{saved}").into());
                }
            }
            Err(ReviewError::Cancelled) => {}
            Err(err) => window.set_review_status(format!("Review stopped: {err}").into()),
        }
    });
}

/// Shows a review's judgements, explanations, graph, evals and summary.
fn show_review(window: &MainWindow, game: &Game, review: &GameReview) {
    let judgements = judge_moves(game, review);
    EXPLAINED.with(|explained| {
        *explained.borrow_mut() = judgements
            .iter()
            .map(|j| (j.node, explain_judgement(game, review, j)))
            .collect();
    });
    JUDGED.with(|judged| {
        *judged.borrow_mut() = judgements
            .iter()
            .map(|j| (j.node, j.classification))
            .collect();
    });
    show_graph(window, review, &judgements);
    crate::update_game(window, |game| review.apply_evals(game));
    window.set_review_status(summary_text(&judgements).into());
}

fn show_graph(window: &MainWindow, review: &GameReview, judgements: &[MoveJudgement]) {
    let nodes: Vec<NodeId> = review.positions.iter().map(|p| p.node).collect();
    let wins: Vec<f64> = review.positions.iter().map(|p| p.white_win).collect();
    let marks: Vec<GraphMark> = judgements
        .iter()
        .filter(|j| {
            matches!(
                j.classification,
                Classification::Brilliant
                    | Classification::Great
                    | Classification::Inaccuracy
                    | Classification::Mistake
                    | Classification::Blunder
            )
        })
        .filter_map(|j| {
            let index = nodes.iter().position(|&n| n == j.node)?;
            Some(GraphMark {
                index: i32::try_from(index).ok()?,
                class: class_name(j.classification).into(),
            })
        })
        .collect();
    let wins: Vec<f32> = wins.iter().map(|&w| w as f32).collect();
    window.set_graph_wins(ModelRc::from(Rc::new(VecModel::from(wins))));
    window.set_graph_marks(ModelRc::from(Rc::new(VecModel::from(marks))));
    REVIEWED.with(|reviewed| {
        *reviewed.borrow_mut() = Some(Reviewed {
            nodes,
            lines: review
                .positions
                .iter()
                .map(|p| p.best_line.clone())
                .collect(),
        });
    });
}

/// Points the graph, the judgement label and the engine line at `node`.
pub fn show(window: &MainWindow, node: NodeId) {
    let (index, line) = REVIEWED.with(|reviewed| {
        let reviewed = reviewed.borrow();
        let Some(reviewed) = reviewed.as_ref() else {
            return (None, Vec::new());
        };
        let index = reviewed.nodes.iter().position(|&n| n == node);
        let line = index
            .and_then(|i| reviewed.lines.get(i))
            .cloned()
            .unwrap_or_default();
        (index, line)
    });
    window.set_graph_current(index.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1));
    window.set_explanation_class(classification(node).map_or("", class_name).into());
    let line: Vec<&str> = line.iter().take(6).map(String::as_str).collect();
    window.set_engine_line(if line.is_empty() {
        SharedString::new()
    } else {
        format!("Engine line: {}", line.join(" ")).into()
    });
}

/// The reviewed position at `index` on the graph.
pub fn node_at(index: usize) -> Option<NodeId> {
    REVIEWED.with(|reviewed| reviewed.borrow().as_ref()?.nodes.get(index).copied())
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
    let mut found = Vec::new();
    if summary.brilliant > 0 {
        found.push(format!("{} brilliant", summary.brilliant));
    }
    if summary.great > 0 {
        found.push(format!("{} great", summary.great));
    }
    found.push(count(summary.inaccuracies, "inaccuracy").replace("inaccuracys", "inaccuracies"));
    found.push(count(summary.mistakes, "mistake"));
    found.push(count(summary.blunders, "blunder"));
    found.join(", ")
}

/// The name the move list uses to colour a judged move.
pub fn class_name(classification: Classification) -> &'static str {
    classification.name()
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
            judgement(Color::White, Classification::Brilliant, 100.0),
            judgement(Color::White, Classification::Inaccuracy, 70.0),
            judgement(Color::Black, Classification::Blunder, 10.0),
        ];
        assert_eq!(
            summary_text(&judgements),
            "Accuracy: White 85.0, Black 10.0\n\
             White: 1 brilliant, 1 inaccuracy, 0 mistakes, 0 blunders\n\
             Black: 0 inaccuracies, 0 mistakes, 1 blunder"
        );
    }
}

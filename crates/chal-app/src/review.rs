// SPDX-License-Identifier: GPL-3.0-or-later
//! "Review game": analyses the main line of the game on the board in the
//! background and writes each evaluation into the move list.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chal_analysis::{
    Classification, GameReview, MoveJudgement, ReviewError, ReviewMark, Summary, explain_judgement,
    judge_moves, review_from_stored, review_game, stored_review, summarize,
};
use chal_core::{Color, Game, NodeId};
use chal_engine::{Engine, Limit};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use crate::board_state::BoardState;
use crate::settings::Settings;
use crate::ui::{GraphMark, MainWindow, ReviewRow};

/// The review's search per position from Settings: a depth or a time,
/// whichever comes first (by default depth 18 or one second).
pub fn limit(settings: &Settings) -> Limit {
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
    /// How each reviewed move was judged, and its accuracy, for the move
    /// list and the explanation card.
    static JUDGED: RefCell<HashMap<NodeId, (Classification, f64)>> = RefCell::new(HashMap::new());
    /// The reviewed line, for the eval graph and the engine line.
    static REVIEWED: RefCell<Option<Reviewed>> = const { RefCell::new(None) };
    /// The review's explanation of each move, refutations included.
    static EXPLAINED: RefCell<HashMap<NodeId, String>> = RefCell::new(HashMap::new());
    /// A finished review of a game that is in no database, and the engine's
    /// name, in case the user saves the game.
    static FINISHED: RefCell<Option<(GameReview, String)>> = const { RefCell::new(None) };
    /// The database and game id the board's game was opened from, so a
    /// finished review can be saved with it.
    static SOURCE: RefCell<Option<(String, i64)>> = const { RefCell::new(None) };
}

/// Notes that the game on the board came from database `name` and shows its
/// saved review, if it has one. Call after the game is on the board.
pub fn open_stored(window: &MainWindow, name: &str, id: i64) {
    set_source(name, id);
    let rows = crate::databases::with_database(name, |db| db.load_analyses(id));
    let rows = match rows {
        Some(Ok(rows)) => rows,
        Some(Err(error)) => {
            window.set_review_status(format!("Could not read the saved review: {error}").into());
            return;
        }
        None => return,
    };
    let game = crate::played_game();
    if let Some(review) = review_from_stored(&game, &rows) {
        show_review(window, &game, &review);
    }
}

/// Notes that the game on the board is game `id` of database `name`.
pub fn set_source(name: &str, id: i64) {
    SOURCE.with(|source| *source.borrow_mut() = Some((name.to_owned(), id)));
}

/// The database and id of the game on the board, if it is in one.
pub fn source() -> Option<(String, i64)> {
    SOURCE.with(|source| source.borrow().clone())
}

/// Saves the review on screen with `game`, which was just put in a
/// database. Does nothing if the game has not been reviewed.
pub fn save_shown(game: &Game) {
    let finished = FINISHED.with(|finished| finished.borrow_mut().take());
    if let Some((review, engine_id)) = finished {
        // The board shows the review either way; it can be run again.
        let _ = save(game, &review, &engine_id);
    }
}

/// What the review of the board's `game` says about each move, for export:
/// the one saved in the database, or the one just run.
pub fn marks(game: &Game) -> Vec<ReviewMark> {
    let rows = match source() {
        Some((name, id)) => {
            crate::databases::with_database(&name, |db| db.load_analyses(id).ok()).flatten()
        }
        None => FINISHED.with(|finished| {
            let finished = finished.borrow();
            let (review, engine_id) = finished.as_ref()?;
            Some(stored_review(game, review, engine_id))
        }),
    };
    rows.unwrap_or_default()
        .into_iter()
        .map(Into::into)
        .collect()
}

/// Forgets where the board's game came from: it is about to be replaced.
pub fn forget_source() {
    SOURCE.with(|source| source.borrow_mut().take());
}

/// Forgets where the board's game came from if it was just removed from
/// database `name`, so a review is not saved under a freed id.
pub fn forget_removed(name: &str, ids: &[i64]) {
    SOURCE.with(|source| {
        source
            .borrow_mut()
            .take_if(|(from, id)| from == name && ids.contains(id));
    });
}

/// Saves a finished review with the database game it belongs to, if the
/// reviewed main line is still that game's main line.
fn save(game: &Game, review: &GameReview, engine_id: &str) -> Option<String> {
    let (name, id) = source()?;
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
    JUDGED.with(|judged| judged.borrow().get(&node).map(|&(class, _)| class))
}

/// The accuracy of a reviewed move, 0 to 100.
fn move_accuracy(node: NodeId) -> Option<f64> {
    JUDGED.with(|judged| judged.borrow().get(&node).map(|&(_, accuracy)| accuracy))
}

/// Whether the game on the board is being reviewed.
pub fn is_running() -> bool {
    RUNNING.with(Cell::get).is_some()
}

/// Starts a review, or stops the one running.
pub fn toggle(window: &MainWindow) {
    if is_running() {
        clear(window);
        // An earlier review of this game is still there.
        if let Some((name, id)) = source() {
            open_stored(window, &name, id);
        }
        window.set_review_status("Review stopped.".into());
        return;
    }
    let Some(path) = crate::engine_setup::engine_path() else {
        window.set_review_status("Choose an engine first.".into());
        return;
    };
    let game = crate::played_game();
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
    crate::review_many::game_page_changed(window);
    window.set_reviewing(true);
    window.set_review_progress(0.0);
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

/// Forgets the review, because the board is about to show another game.
/// One that is still running stops.
pub fn leave(window: &MainWindow) {
    if clear(window) {
        window.set_review_status("The other game's review was stopped.".into());
    }
}

/// Stops a running review and forgets the last one's judgements. True if
/// one was running.
fn clear(window: &MainWindow) -> bool {
    JUDGED.with(|judged| judged.borrow_mut().clear());
    EXPLAINED.with(|explained| explained.borrow_mut().clear());
    REVIEWED.with(|reviewed| reviewed.borrow_mut().take());
    FINISHED.with(|finished| finished.borrow_mut().take());
    window.set_graph_wins(ModelRc::default());
    window.set_graph_marks(ModelRc::default());
    window.set_review_rows(ModelRc::default());
    window.set_white_accuracy("".into());
    window.set_black_accuracy("".into());
    window.set_review_status("".into());
    if let Some(flag) = CANCEL.with(|cancel| cancel.borrow_mut().take()) {
        flag.store(true, Ordering::Relaxed);
    }
    window.set_reviewing(false);
    let was_running = RUNNING.with(|running| running.take()).is_some();
    crate::review_many::game_page_changed(window);
    was_running
}

fn is_current(id: u64) -> bool {
    RUNNING.with(Cell::get) == Some(id)
}

fn show_progress(weak: &Weak<MainWindow>, id: u64, done: usize, total: usize) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        if is_current(id) {
            window.set_review_status(format!("{done} of {total} positions").into());
            window.set_review_progress(done as f32 / total.max(1) as f32);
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
        crate::review_many::game_page_changed(&window);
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
                    window.set_review_status(saved.into());
                    // The list marks the game as reviewed.
                    if let Some((name, _)) = source() {
                        crate::db_list::refresh_if_showing(&window, &name);
                    }
                } else {
                    FINISHED.with(|f| *f.borrow_mut() = Some((review, engine_id)));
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
            .map(|j| (j.node, (j.classification, j.accuracy)))
            .collect();
    });
    show_graph(window, review, &judgements);
    crate::update_game(window, |game| review.apply_evals(game));
    let (white, black) = (
        summarize(&judgements, Color::White),
        summarize(&judgements, Color::Black),
    );
    window.set_white_accuracy(accuracy_text(&white).into());
    window.set_black_accuracy(accuracy_text(&black).into());
    window.set_review_rows(ModelRc::from(Rc::new(VecModel::from(review_rows(
        &white, &black,
    )))));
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

/// Says how long a review of the board's game can take.
pub fn show_offer(window: &MainWindow, state: &BoardState) {
    let ms = crate::settings_page::review_ms(window);
    window.set_review_offer(offer_text(state.played_plies(), ms).into());
}

/// "Takes up to 2 minutes." The engine often reaches its depth sooner.
fn offer_text(plies: usize, ms: u32) -> String {
    let positions = u64::try_from(plies).unwrap_or(u64::MAX).saturating_add(1);
    let seconds = positions.saturating_mul(u64::from(ms)).div_ceil(1000);
    if seconds <= 60 {
        return "Takes up to a minute.".to_owned();
    }
    match seconds.div_ceil(60) {
        minutes @ ..=99 => format!("Takes up to {minutes} minutes."),
        minutes => format!("Takes up to {} hours.", minutes.div_ceil(60)),
    }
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
    window.set_explanation_accuracy(
        move_accuracy(node)
            .map(|a| format!("{a:.0}%"))
            .unwrap_or_default()
            .into(),
    );
    let line: Vec<&str> = line.iter().take(6).map(String::as_str).collect();
    window.set_engine_line(SharedString::from(line.join(" ")));
}

/// The reviewed position at `index` on the graph.
pub fn node_at(index: usize) -> Option<NodeId> {
    REVIEWED.with(|reviewed| reviewed.borrow().as_ref()?.nodes.get(index).copied())
}

/// "84.2", or "–" for a side that made no moves.
pub fn accuracy_text(summary: &Summary) -> String {
    summary
        .accuracy
        .map_or_else(|| "–".to_owned(), |a| format!("{a:.1}"))
}

/// The review table: how many moves of each kind each side made.
fn review_rows(white: &Summary, black: &Summary) -> Vec<ReviewRow> {
    let counts = |summary: &Summary| {
        [
            summary.brilliant,
            summary.great,
            summary.best,
            summary.inaccuracies,
            summary.mistakes,
            summary.blunders,
        ]
    };
    let kinds = [
        ("brilliant", "Brilliant"),
        ("great", "Great"),
        ("best", "Best"),
        ("inaccuracy", "Inaccuracies"),
        ("mistake", "Mistakes"),
        ("blunder", "Blunders"),
    ];
    kinds
        .into_iter()
        .zip(counts(white).into_iter().zip(counts(black)))
        .map(|((class, label), (w, b))| ReviewRow {
            class: class.into(),
            label: label.into(),
            white: i32::try_from(w).unwrap_or(i32::MAX),
            black: i32::try_from(b).unwrap_or(i32::MAX),
        })
        .collect()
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
    fn a_review_run_before_saving_follows_the_chosen_database() {
        use crate::databases::{self, MY_GAMES, REFERENCE};
        use chal_analysis::PositionReview;

        let dir = tempfile::tempdir().unwrap();
        assert!(databases::open_in(dir.path()).is_empty());
        let game = crate::game_list::pasted_game("1. e4 *").unwrap();
        // Both databases can have an identical game with the same id.
        let add = |name| {
            let mut db =
                chal_db::Database::open_another(&databases::path_of(name).unwrap()).unwrap();
            db.add_game(&game).unwrap().0
        };
        let id = add(REFERENCE);
        assert_eq!(add(MY_GAMES), id);
        let review = GameReview {
            positions: [Game::ROOT, game.next(Game::ROOT).unwrap()]
                .map(|node| PositionReview {
                    node,
                    white_win: 50.0,
                    eval: Some(chal_core::Eval::Centipawns(0)),
                    best_line: vec![],
                    depth: Some(18),
                    second_eval: None,
                })
                .to_vec(),
        };
        FINISHED.with(|finished| finished.replace(Some((review, "test".into()))));
        set_source(REFERENCE, id);
        save_shown(&game);
        let rows = |name| {
            databases::with_database(name, |db| db.load_analyses(id).unwrap().len()).unwrap()
        };
        assert_eq!(rows(REFERENCE), 2);
        assert_eq!(rows(MY_GAMES), 0);
    }

    #[test]
    fn the_offer_says_how_long_it_can_take() {
        assert_eq!(offer_text(40, 1000), "Takes up to a minute.");
        assert_eq!(offer_text(80, 1000), "Takes up to 2 minutes.");
        assert_eq!(offer_text(300, 10_000), "Takes up to 51 minutes.");
    }

    #[test]
    fn review_rows_count_each_kind() {
        let judgements = [
            judgement(Color::White, Classification::Brilliant, 100.0),
            judgement(Color::White, Classification::Inaccuracy, 70.0),
            judgement(Color::Black, Classification::Blunder, 10.0),
        ];
        let white = summarize(&judgements, Color::White);
        let black = summarize(&judgements, Color::Black);
        assert_eq!(accuracy_text(&white), "85.0");
        let rows = review_rows(&white, &black);
        let row = |class: &str| {
            let row = rows.iter().find(|r| r.class == class).unwrap();
            (row.white, row.black)
        };
        assert_eq!(row("brilliant"), (1, 0));
        assert_eq!(row("inaccuracy"), (1, 0));
        assert_eq!(row("blunder"), (0, 1));
        assert_eq!(accuracy_text(&Summary::default()), "–");
    }
}

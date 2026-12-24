// SPDX-License-Identifier: GPL-3.0-or-later
//! Live analysis: a worker thread keeps Stockfish searching whatever
//! position the board shows and sends the top lines to the window a few
//! times a second.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use chal_core::{Color, Eval, Position};
use chal_engine::{Engine, EngineError, EngineLine, Info, Limit};
use slint::{ComponentHandle, ModelRc, VecModel, Weak};

use crate::settings::Settings;
use crate::ui::{AnalysisLine, MainWindow};

/// How often new engine output reaches the window.
const UPDATE_EVERY: Duration = Duration::from_millis(150);
/// Moves of each engine line to show.
const LINE_MOVES: usize = 10;

enum Command {
    Analyse(String),
    Stop,
}

struct Worker {
    commands: Sender<Command>,
    last_fen: Option<String>,
    /// Lines the panel always shows, so its height stays the same while
    /// the engine fills them in.
    rows: usize,
}

thread_local! {
    static WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) };
}

pub fn is_running() -> bool {
    WORKER.with(|worker| worker.borrow().is_some())
}

/// Starts analysing `fen` with the engine at `path`.
pub fn start(window: &MainWindow, path: PathBuf, fen: String) {
    stop(window);
    let (commands, receiver) = mpsc::channel();
    let weak = window.as_weak();
    let settings = Settings::load();
    let rows = settings.lines as usize;
    std::thread::spawn(move || {
        if let Err(err) = run(&path, &settings, &receiver, &weak) {
            let _ = weak.upgrade_in_event_loop(move |window| {
                WORKER.with(|worker| worker.borrow_mut().take());
                crate::review_many::game_page_changed(&window);
                window.set_analysing(false);
                window.set_analysis_lines(ModelRc::default());
                window.set_engine_arrows(ModelRc::default());
                window.set_analysis_depth(format!("Analysis stopped: {err}").into());
            });
        }
    });
    WORKER.with(|worker| {
        *worker.borrow_mut() = Some(Worker {
            commands,
            last_fen: None,
            rows,
        });
    });
    crate::review_many::game_page_changed(window);
    window.set_analysing(true);
    position_changed(window, &fen);
}

pub fn stop(window: &MainWindow) {
    if let Some(worker) = WORKER.with(|worker| worker.borrow_mut().take()) {
        let _ = worker.commands.send(Command::Stop);
    }
    crate::review_many::game_page_changed(window);
    window.set_analysing(false);
    window.set_analysis_lines(ModelRc::default());
    window.set_engine_arrows(ModelRc::default());
    window.set_analysis_depth("".into());
}

/// Tells a running analysis that the board now shows `fen`.
pub fn position_changed(window: &MainWindow, fen: &str) {
    WORKER.with(|worker| {
        let mut worker = worker.borrow_mut();
        let Some(worker) = worker.as_mut() else {
            return;
        };
        if worker.last_fen.as_deref() == Some(fen) {
            return;
        }
        worker.last_fen = Some(fen.to_owned());
        let _ = worker.commands.send(Command::Analyse(fen.to_owned()));
        show_lines(window, Vec::new(), worker.rows);
        window.set_engine_arrows(ModelRc::default());
        window.set_analysis_depth("Thinking…".into());
    });
}

/// The search of one position.
struct Search {
    position: Position,
    lines: BTreeMap<u32, Info>,
    changed: bool,
    /// The engine has sent its `bestmove`, so nothing more will come.
    finished: bool,
}

fn run(
    path: &std::path::Path,
    settings: &Settings,
    commands: &Receiver<Command>,
    weak: &Weak<MainWindow>,
) -> Result<(), EngineError> {
    let mut engine = Engine::start(path)?;
    apply_options(&mut engine, settings)?;
    engine.set_option("MultiPV", &settings.lines.to_string())?;
    engine.is_ready()?;
    let mut search: Option<Search> = None;
    loop {
        let searching = search.as_ref().is_some_and(|search| !search.finished);
        let command = if searching {
            commands.try_recv()
        } else {
            commands.recv().map_err(|_| TryRecvError::Disconnected)
        };
        match command {
            Ok(Command::Analyse(fen)) => {
                search = None;
                if searching {
                    finish_search(&mut engine)?;
                }
                // Positions come from the board, so they are legal; skip
                // anything else rather than confuse the engine.
                let Ok(position) = Position::from_fen(&fen) else {
                    continue;
                };
                // With no legal move there is nothing to search.
                if let Some(over) = game_over(&position) {
                    show_snapshot(weak, over);
                    continue;
                }
                engine.go(&fen, Limit::default())?;
                search = Some(Search {
                    position,
                    lines: BTreeMap::new(),
                    changed: false,
                    finished: false,
                });
            }
            Ok(Command::Stop) | Err(TryRecvError::Disconnected) => {
                if searching {
                    finish_search(&mut engine)?;
                }
                return Ok(());
            }
            Err(TryRecvError::Empty) => {}
        }
        if let Some(search) = search.as_mut().filter(|search| !search.finished) {
            read_for(&engine, search, UPDATE_EVERY)?;
            if std::mem::take(&mut search.changed)
                && let Some(snapshot) = snapshot(search)
            {
                show_snapshot(weak, snapshot);
            }
        }
    }
}

/// Sets the engine's threads and hash from Settings; reviews use it too.
pub fn apply_options(engine: &mut Engine, settings: &Settings) -> Result<(), EngineError> {
    engine.set_option("Threads", &settings.threads.to_string())?;
    engine.set_option("Hash", &settings.hash_mb.to_string())
}

/// Restarts a running analysis so new Settings take effect.
pub fn restart(window: &MainWindow, path: PathBuf) {
    let fen = WORKER.with(|worker| worker.borrow().as_ref().and_then(|w| w.last_fen.clone()));
    if let Some(fen) = fen {
        start(window, path, fen);
    }
}

fn read_for(engine: &Engine, search: &mut Search, time: Duration) -> Result<(), EngineError> {
    let deadline = Instant::now() + time;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match engine.next_line(left)? {
            Some(EngineLine::Info(info)) if info.score.is_some() && !info.pv.is_empty() => {
                search.lines.insert(info.multipv.unwrap_or(1), info);
                search.changed = true;
            }
            Some(EngineLine::BestMove(_)) => {
                search.finished = true;
                return Ok(());
            }
            Some(_) => {}
            None => return Ok(()),
        }
    }
}

/// Stops the search and waits for its `bestmove`, so the next search's
/// output is not mixed up with this one's.
fn finish_search(engine: &mut Engine) -> Result<(), EngineError> {
    engine.stop()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Some(line) = engine.next_line(deadline.saturating_duration_since(Instant::now()))? {
        if matches!(line, EngineLine::BestMove(_)) {
            return Ok(());
        }
    }
    Err(EngineError::Timeout("stop"))
}

/// What the window shows for one moment of a search.
#[derive(Debug, PartialEq)]
struct Snapshot {
    eval_text: String,
    white_percent: f32,
    depth: String,
    lines: Vec<(String, String)>,
    /// Each line's first move in UCI, best first.
    first_moves: Vec<String>,
}

fn snapshot(search: &Search) -> Option<Snapshot> {
    let side = search.position.side_to_move();
    let best = search.lines.values().next()?;
    let eval = best.score?.to_white_eval(side);
    let lines = search
        .lines
        .values()
        .filter_map(|info| {
            let eval = info.score?.to_white_eval(side);
            Some((eval_text(eval), line_text(&search.position, &info.pv)))
        })
        .collect();
    let first_moves = search
        .lines
        .values()
        .filter_map(|info| info.pv.first().cloned())
        .collect();
    let depth = best.depth.map(|d| format!("Depth {d}")).unwrap_or_default();
    // A percentage fits an f32 without meaningful loss.
    #[allow(clippy::cast_possible_truncation)]
    let white_percent = eval.white_win_percent() as f32;
    Some(Snapshot {
        eval_text: eval_text(eval),
        white_percent,
        depth,
        lines,
        first_moves,
    })
}

/// What to show when the side to move has been mated or stalemated; `None`
/// while it still has a move.
fn game_over(position: &Position) -> Option<Snapshot> {
    let (result, white_percent, reason) = if position.is_checkmate() {
        match position.side_to_move() {
            Color::White => ("0-1", 0.0, "Checkmate"),
            Color::Black => ("1-0", 100.0, "Checkmate"),
        }
    } else if position.is_stalemate() {
        ("½-½", 50.0, "Stalemate")
    } else {
        return None;
    };
    Some(Snapshot {
        eval_text: result.to_owned(),
        white_percent,
        depth: reason.to_owned(),
        lines: Vec::new(),
        first_moves: Vec::new(),
    })
}

fn show_snapshot(weak: &Weak<MainWindow>, snapshot: Snapshot) {
    let _ = weak.upgrade_in_event_loop(move |window| {
        // Output from a search the user has already stopped is dropped.
        if !is_running() {
            return;
        }
        let lines: Vec<AnalysisLine> = snapshot
            .lines
            .into_iter()
            .map(|(score, moves)| AnalysisLine {
                black_ahead: score.starts_with('-') || score.starts_with("#-"),
                score: score.into(),
                moves: moves.into(),
            })
            .collect();
        let rows = WORKER.with(|worker| worker.borrow().as_ref().map_or(0, |w| w.rows));
        show_lines(&window, lines, rows);
        let first: Vec<&str> = snapshot.first_moves.iter().map(String::as_str).collect();
        let arrows = crate::arrows::arrows(&first);
        window.set_engine_arrows(ModelRc::from(Rc::new(VecModel::from(arrows))));
        window.set_eval_text(snapshot.eval_text.into());
        window.set_eval_percent(snapshot.white_percent);
        window.set_analysis_depth(snapshot.depth.into());
    });
}

/// Shows `lines`, padded with blank rows to at least `rows`, so the move
/// list below keeps its place while a new search starts and fills in.
fn show_lines(window: &MainWindow, mut lines: Vec<AnalysisLine>, rows: usize) {
    if lines.len() < rows {
        lines.resize(rows, AnalysisLine::default());
    }
    window.set_analysis_lines(ModelRc::from(Rc::new(VecModel::from(lines))));
}

/// "+0.35", "-1.20", "#3" or "#-2", from White's side.
pub fn eval_text(eval: Eval) -> String {
    match eval {
        Eval::Mate(moves) => format!("#{moves}"),
        Eval::Centipawns(cp) => {
            let sign = if cp < 0 { '-' } else { '+' };
            let cp = cp.unsigned_abs();
            format!("{sign}{}.{:02}", cp / 100, cp % 100)
        }
    }
}

/// "12. Nf3 Nc6 13. Bb5" for an engine line from `position`.
fn line_text(position: &Position, pv: &[String]) -> String {
    let take = pv.len().min(LINE_MOVES);
    let sans = position.uci_line_to_san(&pv[..take]);
    let mut number = position.fullmove_number();
    let mut white = position.side_to_move() == Color::White;
    let mut words = Vec::with_capacity(sans.len() * 2);
    for (i, san) in sans.into_iter().enumerate() {
        if white {
            words.push(format!("{number}."));
        } else if i == 0 {
            words.push(format!("{number}..."));
        }
        words.push(san);
        if !white {
            number += 1;
        }
        white = !white;
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chal_engine::Score;

    fn info(multipv: u32, score: Score, pv: &[&str]) -> Info {
        Info {
            depth: Some(20),
            multipv: Some(multipv),
            score: Some(score),
            pv: pv.iter().map(|m| (*m).to_owned()).collect(),
            ..Info::default()
        }
    }

    #[test]
    fn formats_evals() {
        assert_eq!(eval_text(Eval::Centipawns(35)), "+0.35");
        assert_eq!(eval_text(Eval::Centipawns(-120)), "-1.20");
        assert_eq!(eval_text(Eval::Centipawns(0)), "+0.00");
        assert_eq!(eval_text(Eval::Mate(-2)), "#-2");
    }

    #[test]
    fn numbers_lines_from_either_side() {
        let start = Position::start();
        let pv = ["e2e4", "e7e5", "g1f3"].map(String::from);
        assert_eq!(line_text(&start, &pv), "1. e4 e5 2. Nf3");
        let black = Position::from_fen("4k3/8/8/8/8/8/4P3/4K3 b - - 0 12").unwrap();
        let pv = ["e8d7", "e2e4", "d7e6"].map(String::from);
        assert_eq!(line_text(&black, &pv), "12... Kd7 13. e4 Ke6");
    }

    #[test]
    fn a_finished_game_shows_its_result() {
        let over = |fen: &str| {
            let shot = game_over(&Position::from_fen(fen).unwrap())?;
            Some((shot.eval_text, shot.white_percent, shot.depth))
        };
        assert_eq!(
            over("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3"),
            Some(("0-1".to_owned(), 0.0, "Checkmate".to_owned()))
        );
        assert_eq!(
            over("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1"),
            Some(("½-½".to_owned(), 50.0, "Stalemate".to_owned()))
        );
        assert_eq!(over("4k3/8/8/8/8/8/4P3/4K3 b - - 0 1"), None);
    }

    #[test]
    fn snapshot_shows_lines_from_whites_side() {
        let position = Position::from_fen("4k3/8/8/8/8/8/4P3/4K3 b - - 0 1").unwrap();
        let mut lines = BTreeMap::new();
        lines.insert(2, info(2, Score::Centipawns(-300), &["e8e7"]));
        lines.insert(1, info(1, Score::Centipawns(-250), &["e8d7"]));
        let search = Search {
            position,
            lines,
            changed: true,
            finished: false,
        };
        let shot = snapshot(&search).unwrap();
        assert_eq!(shot.eval_text, "+2.50");
        assert_eq!(shot.depth, "Depth 20");
        assert_eq!(
            shot.lines,
            [
                ("+2.50".to_owned(), "1... Kd7".to_owned()),
                ("+3.00".to_owned(), "1... Ke7".to_owned())
            ]
        );
        assert!(shot.white_percent > 70.0);
    }
}

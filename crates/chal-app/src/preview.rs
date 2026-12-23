// SPDX-License-Identifier: GPL-3.0-or-later
//! A game on the small board beside a list: the highlighted game on the
//! Database page, or the error chosen in a report. Games load on a worker
//! thread, a moment after the user stops on one, so that holding an arrow
//! key down stays quick.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::Duration;

use chal_analysis::{explain_node, judge_moves, review_from_stored, summarize};
use chal_core::{Color, Game, NodeId};
use chal_db::{Database, StoredAnalysis};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use crate::board_state::BoardState;
use crate::board_view::{PieceLayer, squares};
use crate::move_list::clean_comment;
use crate::ui::{MainWindow, PreviewData};
use crate::{databases, game_list, players, review};

const PAUSE: Duration = Duration::from_millis(60);

/// A game with what its review says, read on a worker thread.
pub struct Loaded {
    game: Game,
    rows: Vec<StoredAnalysis>,
    white_accuracy: String,
    black_accuracy: String,
}

impl Loaded {
    /// Game `id` as it was played, with its saved review.
    pub fn from_database(path: &Path, id: i64) -> Option<Self> {
        let db = Database::open_another(path).ok()?;
        let game = db.game(id).ok()??;
        let rows = db.load_analyses(id).unwrap_or_default();
        Some(Self::new(game, rows))
    }

    fn new(game: Game, rows: Vec<StoredAnalysis>) -> Self {
        let review = review_from_stored(&game, &rows);
        let judgements = review.as_ref().map(|review| judge_moves(&game, review));
        let accuracy = |side| {
            judgements
                .as_ref()
                .map(|all| review::accuracy_text(&summarize(all, side)))
                .unwrap_or_default()
        };
        Self {
            white_accuracy: accuracy(Color::White),
            black_accuracy: accuracy(Color::Black),
            // A review that no longer fits the moves says nothing about them.
            rows: if review.is_some() { rows } else { Vec::new() },
            game,
        }
    }
}

/// A loaded game at one of its moves.
pub struct Preview {
    loaded: Loaded,
    board: BoardState,
    /// The start position's node, then each main-line move's.
    line: Vec<NodeId>,
    ply: usize,
    /// The user stepped to this move, rather than Chal showing the end.
    stepped: bool,
}

impl Preview {
    /// Shows `loaded` after `ply` moves, or at its end.
    pub fn new(loaded: Loaded, ply: Option<usize>) -> Self {
        let game = &loaded.game;
        let line: Vec<NodeId> =
            std::iter::successors(Some(Game::ROOT), |&id| game.next(id)).collect();
        let last = line.len() - 1;
        let mut preview = Self {
            board: BoardState::with_game(loaded.game.clone()),
            loaded,
            line,
            ply: 0,
            stepped: ply.is_some(),
        };
        preview.go_to(ply.unwrap_or(last));
        preview
    }

    fn go_to(&mut self, ply: usize) {
        self.ply = ply.min(self.line.len() - 1);
        self.board.go_to(self.line[self.ply]);
    }

    fn step(&mut self, kind: &str) {
        self.stepped = true;
        self.go_to(match kind {
            "start" => 0,
            "back" => self.ply.saturating_sub(1),
            "forward" => self.ply + 1,
            _ => usize::MAX,
        });
    }

    /// The ply to open the game at: where the user stepped to, otherwise
    /// the start.
    fn ply_to_open(&self) -> usize {
        if self.stepped { self.ply } else { 0 }
    }

    pub fn data(&self, pieces: &PieceLayer) -> PreviewData {
        let squares = squares(&self.board);
        pieces.show(&squares, true);
        let game = &self.loaded.game;
        PreviewData {
            shown: true,
            squares: ModelRc::new(VecModel::from(squares)),
            pieces: pieces.model(),
            class: self
                .row()
                .and_then(|row| row.classification.clone())
                .unwrap_or_default()
                .into(),
            white: players::player(game, Color::White),
            black: players::player(game, Color::Black),
            white_accuracy: self.loaded.white_accuracy.as_str().into(),
            black_accuracy: self.loaded.black_accuracy.as_str().into(),
            caption: self.caption().into(),
            text: self.text().into(),
        }
    }

    fn row(&self) -> Option<&StoredAnalysis> {
        self.loaded.rows.get(self.ply)
    }

    /// "After 23. Nf3 · Casual game, 2026.12.01".
    fn caption(&self) -> String {
        let game = &self.loaded.game;
        let place = match crate::move_text(game, self.line[self.ply]) {
            Some(text) => format!("After {text}"),
            None => "Start position".to_owned(),
        };
        let info = players::info(game);
        let about: Vec<&str> = [info.event.as_str(), info.date.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        if about.is_empty() {
            place
        } else {
            format!("{place} · {}", about.join(", "))
        }
    }

    /// What the game's author wrote about it until the user steps through
    /// it, then what each move does.
    fn text(&self) -> String {
        let intro = clean_comment(&self.loaded.game.node(Game::ROOT).comment);
        if self.ply == 0 || (!self.stepped && !intro.is_empty()) {
            return intro;
        }
        self.row()
            .and_then(|row| row.explanation.clone())
            .or_else(|| explain_node(&self.loaded.game, self.line[self.ply]))
            .unwrap_or_default()
    }
}

thread_local! {
    static SHOWN: RefCell<Option<Preview>> = const { RefCell::new(None) };
    static PIECES: PieceLayer = PieceLayer::default();
    static TIMER: Timer = Timer::default();
    /// Counts requests, so a slow one that finishes late is dropped.
    static REQUEST: Cell<u64> = const { Cell::new(0) };
}

/// Shows the list's highlighted game, or nothing when there is none.
pub fn show_selected(window: &MainWindow) {
    let request = REQUEST.with(|count| {
        count.set(count.get() + 1);
        count.get()
    });
    SHOWN.with(|shown| shown.borrow_mut().take());
    if window.get_selected_game() <= 0 {
        TIMER.with(Timer::stop);
        window.set_preview(PreviewData::default());
        return;
    }
    let weak = window.as_weak();
    TIMER.with(|timer| {
        timer.start(TimerMode::SingleShot, PAUSE, move || {
            if let Some(window) = weak.upgrade() {
                load_selected(&window, request);
            }
        });
    });
}

fn load_selected(window: &MainWindow, request: u64) {
    let source = window.get_list_source().to_string();
    let number = window.get_selected_game();
    let database = databases::path_of(&source);
    let file = game_list::open_file().filter(|_| source == "file");
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let loaded = match (database, file) {
            (Some(path), _) => Loaded::from_database(&path, i64::from(number)),
            (None, Some(path)) => usize::try_from(number)
                .ok()
                .and_then(|number| game_list::read(&path, number).ok())
                .map(|game| Loaded::new(game, Vec::new())),
            (None, None) => None,
        };
        let _ = weak.upgrade_in_event_loop(move |window| {
            if REQUEST.with(Cell::get) == request {
                let preview = loaded.map(|loaded| Preview::new(loaded, None));
                SHOWN.with(|shown| *shown.borrow_mut() = preview);
                redraw(&window);
            }
        });
    });
}

/// Steps the small board: "start", "back", "forward" or "end".
pub fn step(window: &MainWindow, kind: &str) {
    SHOWN.with(|shown| {
        if let Some(preview) = shown.borrow_mut().as_mut() {
            preview.step(kind);
        }
    });
    redraw(window);
}

/// The ply at which to open the highlighted game.
pub fn ply_to_open() -> usize {
    SHOWN.with(|shown| shown.borrow().as_ref().map_or(0, Preview::ply_to_open))
}

fn redraw(window: &MainWindow) {
    let data = SHOWN.with(|shown| {
        let shown = shown.borrow();
        shown
            .as_ref()
            .map(|preview| PIECES.with(|pieces| preview.data(pieces)))
    });
    window.set_preview(data.unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(intro: &str) -> Loaded {
        let mut game = Game::default();
        game.tags = vec![
            ("Event".into(), "Casual game".into()),
            ("Date".into(), "2026.12.01".into()),
        ];
        game.node_mut(Game::ROOT).comment = intro.to_owned();
        let e4 = game.add_san(Game::ROOT, "e4").unwrap();
        game.add_san(e4, "e5").unwrap();
        Loaded::new(game, Vec::new())
    }

    #[test]
    fn starts_at_the_end_with_the_introduction() {
        let mut preview = Preview::new(loaded("A short one."), None);
        assert_eq!(preview.caption(), "After 1... e5 · Casual game, 2026.12.01");
        assert_eq!(preview.text(), "A short one.");
        assert_eq!(preview.ply_to_open(), 0);
        preview.step("back");
        assert_eq!(preview.caption(), "After 1. e4 · Casual game, 2026.12.01");
        assert_ne!(preview.text(), "A short one.");
        assert_eq!(preview.ply_to_open(), 1);
        preview.step("back");
        preview.step("back");
        assert!(preview.caption().starts_with("Start position"));
        assert_eq!(preview.text(), "A short one.");
        preview.step("end");
        assert_eq!(preview.ply_to_open(), 2);
    }

    #[test]
    fn a_report_shows_the_move_it_is_about() {
        let preview = Preview::new(loaded("A short one."), Some(1));
        assert_ne!(preview.text(), "A short one.");
        assert_eq!(preview.ply_to_open(), 1);
        assert_eq!(Preview::new(loaded(""), Some(9)).ply_to_open(), 2);
    }
}

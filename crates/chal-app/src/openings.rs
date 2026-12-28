// SPDX-License-Identifier: GPL-3.0-or-later
//! The Openings page: the moves played from its board's position in My
//! games beside the same moves in Reference games, and the games that reach it. The
//! board is the page's own, so looking around leaves the Game page alone.

use std::cell::{Cell, RefCell};

use chal_core::{Color, Game, NodeId, Role};
use chal_db::{Database, GameFilter, GameListing, INDEXED_PLIES, MoveStats, SortBy};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::board_state::BoardState;
use crate::board_view::{PieceLayer, promotion_colour, squares};
use crate::databases::{MY_GAMES, REFERENCE};
use crate::people::{self, Person};
use crate::ui::{MainWindow, OpeningGame, OpeningRow, OpeningScore, Openings, PathMove};
use crate::{databases, db_list, sounds};

pub const PAGE: &str = "openings";

/// Most moves shown; rarer ones are left out.
const ROWS: usize = 40;
/// Most games listed under the moves; "Show in Database" lists the rest.
const GAMES: usize = 200;

thread_local! {
    static BOARD: RefCell<BoardState> = RefCell::new(BoardState::default());
    static PIECES: PieceLayer = PieceLayer::default();
    /// The line on the board, also past the current move after going back.
    static PATH: RefCell<Vec<NodeId>> = const { RefCell::new(Vec::new()) };
    /// Counts lookups, so a slow one that finishes late is dropped.
    static LOOKUP: Cell<u64> = const { Cell::new(0) };
    /// The moves listed, in row order, so a click can play the right one.
    static MOVES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Wires the page's callbacks.
pub fn connect(window: &MainWindow) {
    let page = window.global::<Openings>();
    let weak = window.as_weak();
    page.on_square_pressed(move |index| {
        if let (Some(window), Ok(index)) = (weak.upgrade(), usize::try_from(index)) {
            update(&window, true, |board| board.press(index));
        }
    });
    let weak = window.as_weak();
    page.on_square_released(move |index| {
        if let Some(window) = weak.upgrade() {
            // A dragged piece is where it was dropped; no need to slide it.
            update(&window, false, |board| {
                board.release(usize::try_from(index).ok());
            });
        }
    });
    let weak = window.as_weak();
    page.on_promotion_chosen(move |letter| {
        if let Some(window) = weak.upgrade() {
            let role: Option<Role> = crate::promotion_role(&letter);
            update(&window, true, |board| board.promote(role));
        }
    });
    let weak = window.as_weak();
    page.on_step(move |kind| {
        if let Some(window) = weak.upgrade() {
            step(&window, &kind);
        }
    });
    let weak = window.as_weak();
    page.on_go_to(move |index| {
        if let Some(window) = weak.upgrade() {
            let node = usize::try_from(index)
                .ok()
                .and_then(|index| PATH.with(|path| path.borrow().get(index).copied()))
                .unwrap_or(Game::ROOT);
            update(&window, true, |board| board.go_to(node));
        }
    });
    let weak = window.as_weak();
    page.on_play(move |index| {
        let san = usize::try_from(index)
            .ok()
            .and_then(|index| MOVES.with(|moves| moves.borrow().get(index).cloned()));
        if let (Some(window), Some(san)) = (weak.upgrade(), san) {
            update(&window, true, |board| board.play_san(&san));
        }
    });
    let weak = window.as_weak();
    page.on_open_game(move |id| {
        if let Some(window) = weak.upgrade() {
            open_game(&window, i64::from(id));
        }
    });
    let weak = window.as_weak();
    page.on_show_in_database(move || {
        if let Some(window) = weak.upgrade() {
            let zobrist = BOARD.with(|board| board.borrow().position().zobrist());
            let person = people::current();
            let colour = colour(&window, &person);
            db_list::show_position(&window, zobrist, person, colour);
        }
    });
    let weak = window.as_weak();
    page.on_follow_game(move || {
        if let Some(window) = weak.upgrade() {
            follow_game(&window);
        }
    });
    let weak = window.as_weak();
    page.on_changed(move || {
        if let Some(window) = weak.upgrade() {
            refresh(&window);
        }
    });
    page.set_pieces(PIECES.with(PieceLayer::model));
    redraw(window, false);
}

pub fn showing(window: &MainWindow) -> bool {
    window.get_page() == PAGE
}

/// The page was opened: looks everything up again.
pub fn opened(window: &MainWindow) {
    let game_shown = crate::line_on_board().1 > 0;
    window.global::<Openings>().set_can_follow_game(game_shown);
    people::refresh(window, refresh);
}

/// Changes the page's board, then looks the new position up if it moved.
fn update(window: &MainWindow, animate: bool, change: impl FnOnce(&mut BoardState)) {
    let moved = BOARD.with(|board| {
        let mut board = board.borrow_mut();
        let (before, fen) = (board.current(), board.fen());
        change(&mut board);
        if let Some(san) = board.moved_san(before, &fen) {
            sounds::play(sounds::Sound::for_san(san));
        }
        PATH.with(|path| extend(&mut path.borrow_mut(), board.game(), board.current()));
        board.current() != before
    });
    redraw(window, animate || !moved);
    if moved {
        refresh(window);
    }
}

/// Keeps `path` while `current` is on it, so that the user can go forward
/// again after going back; otherwise it becomes the line to `current`.
fn extend(path: &mut Vec<NodeId>, game: &Game, current: NodeId) {
    if current == Game::ROOT || path.contains(&current) {
        return;
    }
    *path = std::iter::successors(Some(current), |&id| game.previous(id))
        .take_while(|&id| id != Game::ROOT)
        .collect();
    path.reverse();
}

fn step(window: &MainWindow, kind: &str) {
    let node = BOARD.with(|board| {
        let current = board.borrow().current();
        PATH.with(|path| {
            let path = path.borrow();
            let at = path.iter().position(|&id| id == current);
            let index = match (kind, at) {
                ("start", _) => None,
                ("back", at) => at.and_then(|at| at.checked_sub(1)),
                ("forward", None) => Some(0),
                ("forward", Some(at)) => Some(at + 1),
                _ => path.len().checked_sub(1),
            };
            index.map_or(Some(Game::ROOT), |index| path.get(index).copied())
        })
    });
    if let Some(node) = node {
        update(window, true, |board| board.go_to(node));
    }
}

/// Puts the Game page's line, up to its current move, on this board.
fn follow_game(window: &MainWindow) {
    let (game, _) = crate::line_on_board();
    let end = game.line_end(Game::ROOT);
    let mut state = BoardState::with_game(game);
    state.go_to(end);
    BOARD.with(|board| {
        PATH.with(|path| {
            let mut path = path.borrow_mut();
            path.clear();
            extend(&mut path, state.game(), end);
        });
        *board.borrow_mut() = state;
    });
    redraw(window, true);
    refresh(window);
}

fn redraw(window: &MainWindow, animate: bool) {
    let page = window.global::<Openings>();
    BOARD.with(|board| {
        let board = board.borrow();
        let squares = squares(&board);
        PIECES.with(|pieces| pieces.show(&squares, animate));
        page.set_squares(ModelRc::new(VecModel::from(squares)));
        page.set_promotion_colour(promotion_colour(&board).into());
        let path = PATH.with(|path| path_moves(board.game(), &path.borrow(), board.current()));
        page.set_path(ModelRc::new(VecModel::from(path)));
    });
}

/// "1. e4", "c5", "2. Nf3", with Black's first move as "1... c5" when the
/// line starts there.
fn path_moves(game: &Game, path: &[NodeId], current: NodeId) -> Vec<PathMove> {
    let at = path.iter().position(|&id| id == current);
    path.iter()
        .enumerate()
        .filter_map(|(index, &id)| {
            let node = game.node(id);
            let san = &node.played.as_ref()?.san;
            let before = &game.node(node.parent?).position;
            let number = before.fullmove_number();
            let text = match before.side_to_move() {
                Color::White => format!("{number}. {san}"),
                Color::Black if index == 0 => format!("{number}... {san}"),
                Color::Black => san.clone(),
            };
            Some(PathMove {
                text: text.into(),
                current: at == Some(index),
                ahead: at.is_none_or(|at| index > at),
            })
        })
        .collect()
}

/// The colour box, which only means something for one player.
fn colour(window: &MainWindow, person: &Person) -> Option<Color> {
    if person.is_everyone() {
        return None;
    }
    match window.global::<Openings>().get_colour() {
        1 => Some(Color::White),
        2 => Some(Color::Black),
        _ => None,
    }
}

struct Found {
    mine: Vec<MoveStats>,
    reference: Vec<MoveStats>,
    games: Vec<GameListing>,
    total: u64,
}

/// Looks the board's position up in both databases on a worker thread.
pub fn refresh(window: &MainWindow) {
    if !showing(window) {
        return;
    }
    let (zobrist, side) = BOARD.with(|board| {
        let board = board.borrow();
        (board.position().zobrist(), board.position().side_to_move())
    });
    let person = people::current();
    let filter = GameFilter {
        names: person.names.clone(),
        colour: colour(window, &person),
        ..GameFilter::default()
    };
    let mine = databases::path_of(MY_GAMES);
    let reference = databases::path_of(REFERENCE);
    let lookup = LOOKUP.with(|count| {
        count.set(count.get() + 1);
        count.get()
    });
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let found = look_up(mine.as_deref(), reference.as_deref(), zobrist, &filter);
        let _ = weak.upgrade_in_event_loop(move |window| {
            if LOOKUP.with(Cell::get) != lookup {
                return;
            }
            match found {
                Ok(found) => show(&window, side, &found, &person, filter.colour),
                Err(error) => {
                    let page = window.global::<Openings>();
                    page.set_rows(ModelRc::default());
                    page.set_games(ModelRc::default());
                    page.set_games_text("".into());
                    page.set_status(format!("Could not read the moves: {error}").into());
                }
            }
        });
    });
}

fn look_up(
    mine: Option<&std::path::Path>,
    reference: Option<&std::path::Path>,
    zobrist: u64,
    filter: &GameFilter,
) -> Result<Found, chal_db::DbError> {
    let mut found = Found {
        mine: Vec::new(),
        reference: Vec::new(),
        games: Vec::new(),
        total: 0,
    };
    if let Some(path) = mine {
        let db = Database::open_another(path)?;
        found.mine = db.opening_moves(zobrist, filter)?;
        let reaching = GameFilter {
            position: Some(zobrist),
            ..filter.clone()
        };
        (found.games, found.total) = db.find_games(&reaching, SortBy::NEWEST, GAMES)?;
    }
    if let Some(path) = reference {
        let db = Database::open_another(path)?;
        found.reference = db.opening_moves(zobrist, &GameFilter::default())?;
    }
    Ok(found)
}

fn show(window: &MainWindow, side: Color, found: &Found, person: &Person, colour: Option<Color>) {
    let page = window.global::<Openings>();
    let rows = merge(&found.mine, &found.reference);
    MOVES.with(|moves| *moves.borrow_mut() = rows.iter().map(|(san, _, _)| san.clone()).collect());
    page.set_status(if rows.is_empty() {
        format!(
            "No games go on from here. The page covers the first {INDEXED_PLIES} plies of each game."
        )
        .into()
    } else {
        SharedString::default()
    });
    let rows: Vec<OpeningRow> = rows
        .iter()
        .map(|(san, mine, reference)| OpeningRow {
            san: san.into(),
            mine: score(*mine, side),
            reference: score(*reference, side),
        })
        .collect();
    page.set_rows(ModelRc::new(VecModel::from(rows)));
    let games: Vec<OpeningGame> = found.games.iter().map(game_line).collect();
    page.set_games(ModelRc::new(VecModel::from(games)));
    page.set_games_text(games_text(found.total, person, colour).into());
}

fn game_line(game: &GameListing) -> OpeningGame {
    let row = db_list::game_row(game, false);
    OpeningGame {
        number: row.number,
        white: row.white,
        black: row.black,
        result: row.result,
        date: row.date,
    }
}

/// "12 of Carlsen's games with White reach this position".
fn games_text(total: u64, person: &Person, colour: Option<Color>) -> String {
    let side = match colour {
        Some(Color::White) => " with White",
        Some(Color::Black) => " with Black",
        None => "",
    };
    let verb = if total == 1 { "reaches" } else { "reach" };
    let count = match total {
        0 => "None".to_owned(),
        _ => databases::count_text(Some(total)),
    };
    format!("{count} of {}{side} {verb} this position", person.games())
}

/// Opens a listed game on the Game page where it reaches this position.
fn open_game(window: &MainWindow, id: i64) {
    let zobrist = BOARD.with(|board| board.borrow().position().zobrist());
    crate::open_page(window, "game");
    db_list::load_game_from(window, MY_GAMES, id, 0);
    let game = crate::played_game();
    let node = std::iter::successors(Some(Game::ROOT), |&id| game.next(id))
        .find(|&id| game.node(id).position.zobrist() == zobrist);
    if let Some(node) = node {
        crate::update_board(window, |state| state.go_to(node));
    }
}

type Row<'a> = (String, Option<&'a MoveStats>, Option<&'a MoveStats>);

/// Every move from either database, the ones you play most first, then
/// the most popular reference moves.
fn merge<'a>(mine: &'a [MoveStats], reference: &'a [MoveStats]) -> Vec<Row<'a>> {
    let mut rows: Vec<Row<'a>> = mine
        .iter()
        .map(|m| {
            (
                m.san.clone(),
                Some(m),
                reference.iter().find(|x| x.san == m.san),
            )
        })
        .collect();
    rows.extend(
        reference
            .iter()
            .filter(|m| !mine.iter().any(|x| x.san == m.san))
            .map(|m| (m.san.clone(), None, Some(m))),
    );
    rows.truncate(ROWS);
    rows
}

/// A move's games, the score of the side that plays it, the rating of the
/// players it was played against, and the bar.
fn score(stats: Option<&MoveStats>, side: Color) -> OpeningScore {
    let Some(stats) = stats else {
        return OpeningScore::default();
    };
    let [white, draw, black] = shares(stats);
    let mut detail = Vec::new();
    if let Some(score) = stats.score(side) {
        let name = match side {
            Color::White => "White",
            Color::Black => "Black",
        };
        detail.push(format!("{name} scores {score:.0}%"));
    }
    if let Some(elo) = stats.elo(side.other()) {
        detail.push(format!("against {elo:.0}"));
    }
    let games = databases::count_text(Some(stats.games));
    OpeningScore {
        games: format!("{games} game{}", if stats.games == 1 { "" } else { "s" }).into(),
        detail: detail.join(" ").into(),
        white,
        draw,
        black,
    }
}

/// White wins, draws and Black wins as shares of the decided games; all
/// zero when there are none.
fn shares(stats: &MoveStats) -> [f32; 3] {
    let decided = stats.white_wins + stats.draws + stats.black_wins;
    if decided == 0 {
        return [0.0; 3];
    }
    let share = |n: u64| (n as f64 / decided as f64) as f32;
    [
        share(stats.white_wins),
        share(stats.draws),
        share(stats.black_wins),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(san: &str, games: u64, white_wins: u64, black_elo: Option<f64>) -> MoveStats {
        MoveStats {
            san: san.to_owned(),
            games,
            white_wins,
            draws: 0,
            black_wins: games - white_wins,
            white_elo: None,
            black_elo,
        }
    }

    #[test]
    fn your_moves_come_first_then_reference_moves() {
        let mine = [stats("d4", 3, 2, None)];
        let reference = [stats("e4", 100, 50, None), stats("d4", 80, 40, None)];
        let rows = merge(&mine, &reference);
        let sans: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(sans, ["d4", "e4"]);
        assert_eq!(rows[0].2.map(|m| m.games), Some(80));
        assert!(rows[1].1.is_none());
    }

    #[test]
    fn scores_read_plainly() {
        let e4 = stats("e4", 1204, 903, Some(1650.4));
        let white = score(Some(&e4), Color::White);
        assert_eq!(white.games, "1,204 games");
        assert_eq!(white.detail, "White scores 75% against 1650");
        assert_eq!((white.white, white.draw, white.black), (0.75, 0.0, 0.25));
        assert_eq!(score(Some(&e4), Color::Black).detail, "Black scores 25%");
        assert_eq!(score(None, Color::White), OpeningScore::default());
        assert_eq!(
            games_text(1, &Person::default(), None),
            "1 of My games reaches this position"
        );
    }

    #[test]
    fn going_back_keeps_the_line_until_another_move_is_played() {
        let mut board = BoardState::default();
        let mut path = Vec::new();
        for san in ["e4", "c5", "Nf3"] {
            board.play_san(san);
            extend(&mut path, board.game(), board.current());
        }
        board.step_back();
        extend(&mut path, board.game(), board.current());
        let moves = path_moves(board.game(), &path, board.current());
        let texts: Vec<&str> = moves.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["1. e4", "c5", "2. Nf3"]);
        assert!(moves[1].current && moves[2].ahead && !moves[0].ahead);
        board.play_san("d4");
        extend(&mut path, board.game(), board.current());
        let moves = path_moves(board.game(), &path, board.current());
        assert_eq!(moves[2].text, "2. d4");
        assert_eq!(moves.len(), 3);
    }
}

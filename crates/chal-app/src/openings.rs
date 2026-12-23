// SPDX-License-Identifier: GPL-3.0-or-later
//! The opening tree: the moves played from the board's position in My
//! games (with the list's filters) beside the same moves in Masters.
//! Clicking a move plays it, and the tree follows the board.

use std::cell::Cell;

use chal_core::Color;
use chal_db::{Database, GameFilter, INDEXED_PLIES, MoveStats};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::databases;
use crate::ui::{MainWindow, OpeningRow};

/// The game list's source name while it shows the tree.
pub const SOURCE: &str = "Openings";

/// Most moves shown; rarer ones are left out.
const ROWS: usize = 40;

thread_local! {
    /// Counts lookups, so a slow one that finishes late is dropped.
    static LOOKUP: Cell<u64> = const { Cell::new(0) };
    /// The tree's moves, in row order, so a click can play the right one.
    static MOVES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn showing(window: &MainWindow) -> bool {
    window.get_list_source() == SOURCE
}

/// Looks the board's position up again if the tree is showing.
pub fn position_changed(window: &MainWindow) {
    if showing(window) {
        refresh(window);
    }
}

/// Plays the move on row `index` of the tree.
pub fn row_clicked(window: &MainWindow, index: i32) {
    let san = MOVES.with(|moves| {
        usize::try_from(index)
            .ok()
            .and_then(|i| moves.borrow().get(i).cloned())
    });
    if let Some(san) = san {
        crate::update_board(window, |state| state.play_san(&san));
    }
}

/// Looks up the board's position in both databases on a worker thread.
pub fn refresh(window: &MainWindow) {
    let zobrist = crate::current_zobrist();
    let side = crate::current_side();
    let filter = GameFilter {
        position: None,
        ..crate::db_list::filter_from(window)
    };
    let filtered = filter != GameFilter::default();
    let mine = databases::path_of("My games");
    let masters = databases::path_of("Masters");
    let lookup = LOOKUP.with(|count| {
        count.set(count.get() + 1);
        count.get()
    });
    window.set_games_status("Looking up the position…".into());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let stats = |path: Option<std::path::PathBuf>, filter: &GameFilter| {
            path.map_or(Ok(Vec::new()), |path| {
                Database::open_another(&path).and_then(|db| db.opening_moves(zobrist, filter))
            })
        };
        let found = stats(mine, &filter)
            .and_then(|mine| Ok((mine, stats(masters, &GameFilter::default())?)));
        let _ = weak.upgrade_in_event_loop(move |window| {
            if LOOKUP.with(Cell::get) != lookup || !showing(&window) {
                return;
            }
            match found {
                Ok((mine, masters)) => show(&window, side, &mine, &masters, filtered),
                Err(error) => {
                    window.set_opening_rows(ModelRc::default());
                    window.set_games_status(format!("Could not read the tree: {error}").into());
                }
            }
        });
    });
}

fn show(
    window: &MainWindow,
    side: Color,
    mine: &[MoveStats],
    masters: &[MoveStats],
    filtered: bool,
) {
    let rows = merge(mine, masters);
    MOVES.with(|moves| *moves.borrow_mut() = rows.iter().map(|(san, _, _)| san.clone()).collect());
    let model: Vec<OpeningRow> = rows
        .iter()
        .map(|(san, mine, masters)| {
            let [mine_white, mine_draw, mine_black] = shares(*mine);
            let [masters_white, masters_draw, masters_black] = shares(*masters);
            OpeningRow {
                san: san.into(),
                mine: column("Mine", *mine, side).into(),
                mine_white,
                mine_draw,
                mine_black,
                masters: column("Masters", *masters, side).into(),
                masters_white,
                masters_draw,
                masters_black,
            }
        })
        .collect();
    window.set_games_status(status_text(side, rows.len(), filtered).into());
    window.set_opening_rows(ModelRc::new(VecModel::from(model)));
}

type Row<'a> = (String, Option<&'a MoveStats>, Option<&'a MoveStats>);

/// Every move from either database, the ones you play most first, then
/// the masters' favourites.
fn merge<'a>(mine: &'a [MoveStats], masters: &'a [MoveStats]) -> Vec<Row<'a>> {
    let mut rows: Vec<Row<'a>> = mine
        .iter()
        .map(|m| {
            (
                m.san.clone(),
                Some(m),
                masters.iter().find(|x| x.san == m.san),
            )
        })
        .collect();
    rows.extend(
        masters
            .iter()
            .filter(|m| !mine.iter().any(|x| x.san == m.san))
            .map(|m| (m.san.clone(), None, Some(m))),
    );
    rows.truncate(ROWS);
    rows
}

/// White wins, draws and Black wins as shares of the decided games, for
/// the score bar; all zero when there are none.
fn shares(stats: Option<&MoveStats>) -> [f32; 3] {
    let Some(stats) = stats else {
        return [0.0; 3];
    };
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

/// "Mine 12 · 58% · opp 1650": games, the score for the side to move, and
/// the rating of the players they faced.
fn column(name: &str, stats: Option<&MoveStats>, side: Color) -> String {
    let Some(stats) = stats else {
        return format!("{name} –");
    };
    let mut text = format!("{name} {}", stats.games);
    if let Some(score) = stats.score(side) {
        text.push_str(&format!(" · {score:.0}%"));
    }
    if let Some(elo) = stats.elo(side.other()) {
        text.push_str(&format!(" · opp {elo:.0}"));
    }
    text
}

fn status_text(side: Color, rows: usize, filtered: bool) -> String {
    let side = match side {
        Color::White => "White",
        Color::Black => "Black",
    };
    if rows == 0 {
        return format!(
            "No games reach this position. The tree covers the first {INDEXED_PLIES} plies \
             of each game."
        );
    }
    let mine = if filtered {
        "My games (filtered)"
    } else {
        "My games"
    };
    format!(
        "Moves from this position in {mine} and Masters. Scores are {side}'s. Click a move to play it."
    )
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
    fn your_moves_come_first_then_the_masters() {
        let mine = [stats("d4", 3, 2, None)];
        let masters = [stats("e4", 100, 50, None), stats("d4", 80, 40, None)];
        let rows = merge(&mine, &masters);
        let sans: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(sans, ["d4", "e4"]);
        assert_eq!(rows[0].2.map(|m| m.games), Some(80));
        assert!(rows[1].1.is_none());
    }

    #[test]
    fn columns_read_plainly() {
        let mine = stats("e4", 4, 3, Some(1650.4));
        assert_eq!(
            column("Mine", Some(&mine), Color::White),
            "Mine 4 · 75% · opp 1650"
        );
        assert_eq!(column("Mine", Some(&mine), Color::Black), "Mine 4 · 25%");
        assert_eq!(column("Masters", None, Color::White), "Masters –");
        assert_eq!(shares(Some(&mine)), [0.75, 0.0, 0.25]);
        assert_eq!(shares(None), [0.0; 3]);
    }
}

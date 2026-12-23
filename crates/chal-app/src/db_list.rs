// SPDX-License-Identifier: GPL-3.0-or-later
//! Lists a database's games in the game list, with the filters and sort
//! order chosen above it. Searches run on a worker thread.

use std::cell::Cell;

use chal_core::Color;
use chal_db::{Database, GameFilter, GameListing, GameResult, INDEXED_PLIES, SortBy, Speed};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::databases;
use crate::game_list::known;
use crate::ui::{GameRow, MainWindow};

/// Rows shown at once; the status line says how many match in all.
const LIMIT: usize = 1000;

thread_local! {
    /// Counts searches, so a slow one that finishes late is dropped.
    static SEARCH: Cell<u64> = const { Cell::new(0) };
    /// The position chosen with "Find the board position", kept while the
    /// board moves on so the list stays put.
    static POSITION: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Starts or stops listing only games that reach the board's position.
pub fn position_toggled(window: &MainWindow) {
    let chosen = window.get_filter_position_on().then(crate::current_zobrist);
    POSITION.with(|position| position.set(chosen));
    refresh(window);
}

/// Empties every filter box and lists again.
pub fn clear_filters(window: &MainWindow) {
    window.set_filter_player("".into());
    window.set_filter_eco("".into());
    window.set_filter_date_from("".into());
    window.set_filter_date_to("".into());
    window.set_filter_colour(0);
    window.set_filter_result(0);
    window.set_filter_speed(0);
    refresh(window);
}

/// Moves the list's selection `delta` rows and returns the new row, or -1
/// when the list is empty. With nothing selected it starts at the top.
pub fn list_step(window: &MainWindow, delta: i32) -> i32 {
    let games = window.get_games();
    let count = games.row_count();
    if count == 0 {
        return -1;
    }
    let selected = window.get_selected_game();
    let current = (0..count).find(|&i| games.row_data(i).is_some_and(|row| row.number == selected));
    let last = i32::try_from(count - 1).unwrap_or(i32::MAX);
    let next = current.map_or(0, |i| {
        i32::try_from(i)
            .unwrap_or(0)
            .saturating_add(delta)
            .clamp(0, last)
    });
    if let Some(row) = usize::try_from(next).ok().and_then(|i| games.row_data(i)) {
        window.set_selected_game(row.number);
    }
    next
}

/// Opens the selected game on the Game page.
pub fn list_open(window: &MainWindow) {
    let selected = window.get_selected_game();
    if selected > 0 {
        window.set_panel("game".into());
        window.invoke_game_chosen(selected);
    }
}

/// Switches the game list to `source`: "file" or a database name.
pub fn choose(window: &MainWindow, source: &str) {
    if source == "file" {
        crate::game_list::reopen(window);
        return;
    }
    crate::remove_games::set_selecting(window, false);
    window.set_list_source(source.into());
    window.set_selected_game(0);
    refresh(window);
}

/// Lists the current database's games again, for example after an import.
pub fn refresh_if_showing(window: &MainWindow, name: &str) {
    if window.get_list_source() == name || crate::openings::showing(window) {
        refresh(window);
    }
}

/// Runs the search for the chosen database and filters.
pub fn refresh(window: &MainWindow) {
    if crate::openings::showing(window) {
        crate::openings::refresh(window);
        return;
    }
    let name = window.get_list_source().to_string();
    let Some(path) = databases::path_of(&name) else {
        window.set_games(ModelRc::default());
        crate::remove_games::listed(window, &name);
        window.set_games_status(format!("{name} is not open.").into());
        return;
    };
    let filter = filter_from(window);
    let filtered = filter != GameFilter::default();
    let position = filter.position.is_some();
    let sort = sort_from(window.get_filter_sort());
    let search = SEARCH.with(|count| {
        count.set(count.get() + 1);
        count.get()
    });
    window.set_games_status(format!("Searching {name}…").into());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let found =
            Database::open_another(&path).and_then(|db| db.find_games(&filter, sort, LIMIT));
        let _ = weak.upgrade_in_event_loop(move |window| {
            if SEARCH.with(Cell::get) != search || window.get_list_source() != name.as_str() {
                return;
            }
            match found {
                Ok((games, total)) => {
                    let mut status = status_text(&name, games.len(), total, filtered);
                    if position {
                        status.push_str(&format!(
                            " Position search covers the first {INDEXED_PLIES} plies of each game."
                        ));
                    }
                    window.set_games_status(status.into());
                    let rows: Vec<GameRow> = games
                        .iter()
                        .map(|game| {
                            let is_new = name == "My games" && crate::sync::is_new(game.id);
                            game_row(game, is_new)
                        })
                        .collect();
                    window.set_games(ModelRc::new(VecModel::from(rows)));
                    crate::remove_games::listed(&window, &name);
                }
                Err(error) => {
                    window.set_games(ModelRc::default());
                    crate::remove_games::listed(&window, &name);
                    window.set_games_status(format!("Could not search {name}: {error}").into());
                }
            }
        });
    });
}

/// Loads database game `id` onto the board.
pub fn load_game(window: &MainWindow, id: i64) {
    let name = window.get_list_source().to_string();
    load_game_from(window, &name, id);
}

/// Loads game `id` of database `name` onto the board, with its saved review.
pub fn load_game_from(window: &MainWindow, name: &str, id: i64) {
    let name = name.to_owned();
    let mut plies = 0;
    let game = match databases::with_database(&name, |db| db.board_game(id)) {
        Some(Ok(Some(stored))) => {
            plies = stored.plies;
            let pgn = crate::side_lines::waiting_for(&name, id).unwrap_or(stored.pgn);
            chal_pgn::read_games(pgn.as_bytes()).next()
        }
        Some(Err(error)) => {
            window.set_game_title(format!("Could not load the game: {error}").into());
            return;
        }
        _ => None,
    };
    match game {
        Some(Ok(Ok(game))) => {
            crate::show_game(window, game, plies);
            crate::review::open_stored(window, &name, id);
            crate::refresh_side_lines(window);
        }
        Some(Ok(Err(error))) => window.set_game_title(format!("Could not load {error}.").into()),
        _ => window.set_game_title("That game is no longer in the database.".into()),
    }
}

pub(crate) fn filter_from(window: &MainWindow) -> GameFilter {
    GameFilter {
        player: window.get_filter_player().to_string(),
        names: Vec::new(),
        colour: match window.get_filter_colour() {
            1 => Some(Color::White),
            2 => Some(Color::Black),
            _ => None,
        },
        result: match window.get_filter_result() {
            1 => Some(GameResult::WhiteWins),
            2 => Some(GameResult::BlackWins),
            3 => Some(GameResult::Draw),
            _ => None,
        },
        date_from: window.get_filter_date_from().to_string(),
        date_to: window.get_filter_date_to().to_string(),
        eco: window.get_filter_eco().to_string(),
        speed: usize::try_from(window.get_filter_speed())
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| Speed::ALL.get(index).copied()),
        position: POSITION.with(Cell::get),
        reviewed: false,
    }
}

/// The order of the sort box in `database.slint`.
fn sort_from(index: i32) -> SortBy {
    match index {
        1 => SortBy::Oldest,
        2 => SortBy::White,
        3 => SortBy::Black,
        4 => SortBy::Rating,
        5 => SortBy::Eco,
        6 => SortBy::Imported,
        _ => SortBy::Newest,
    }
}

fn status_text(name: &str, shown: usize, total: u64, filtered: bool) -> String {
    let games = if total == 1 { "game" } else { "games" };
    if (shown as u64) < total {
        format!("{name}: showing the first {shown} of {total} {games}.")
    } else if total == 0 && filtered {
        format!("{name}: no games match.")
    } else if total == 0 && name == "My games" {
        "My games has no games yet. Import a PGN file to add some. If you play on Lichess \
         or Chess.com, you can also sync your games from there; see Settings."
            .to_owned()
    } else if total == 0 {
        format!("{name} has no games yet. Import a PGN file to add some.")
    } else {
        format!("{name}: {total} {games}.")
    }
}

fn game_row(game: &GameListing, is_new: bool) -> GameRow {
    crate::game_list::RowParts {
        number: game.id,
        white: &game.white,
        white_elo: game.white_elo,
        black: &game.black,
        black_elo: game.black_elo,
        result: &game.result,
        details: details_text(game),
        reviewed: game.reviewed,
        is_new,
    }
    .row()
}

fn details_text(game: &GameListing) -> String {
    let moves = game.ply_count.div_ceil(2);
    let moves = format!("{moves} move{}", if moves == 1 { "" } else { "s" });
    let speed = Speed::from_time_control(&game.time_control).map_or("", Speed::name);
    [game.date.as_str(), &game.event, &game.eco, speed, &moves]
        .into_iter()
        .filter(|part| known(part))
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_says_when_rows_are_cut() {
        assert_eq!(
            status_text("Masters", 1000, 25_000, false),
            "Masters: showing the first 1000 of 25000 games."
        );
        assert_eq!(status_text("My games", 3, 3, true), "My games: 3 games.");
        assert_eq!(
            status_text("My games", 0, 0, true),
            "My games: no games match."
        );
        assert_eq!(
            status_text("Masters", 0, 0, false),
            "Masters has no games yet. Import a PGN file to add some."
        );
    }

    #[test]
    fn rows_read_like_the_file_list() {
        let game = GameListing {
            id: 7,
            white: "Rashed".into(),
            black: "?".into(),
            white_elo: Some(1650),
            result: "1-0".into(),
            date: "2026.12.01".into(),
            eco: "C20".into(),
            time_control: "300+3".into(),
            ply_count: 7,
            ..GameListing::default()
        };
        let row = game_row(&game, false);
        assert_eq!(row.number, 7);
        assert_eq!(
            (row.white.as_str(), row.white_elo.as_str()),
            ("Rashed", "1650")
        );
        assert_eq!(row.black, "?");
        assert_eq!(row.details, "2026.12.01 · C20 · blitz · 4 moves");
    }

    #[test]
    fn sort_box_order_matches() {
        assert_eq!(sort_from(0), SortBy::Newest);
        assert_eq!(sort_from(4), SortBy::Rating);
        assert_eq!(sort_from(6), SortBy::Imported);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Lists a database's games in the game list, with the filters and sort
//! order chosen above it. Searches run on a worker thread.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use chal_core::Color;
use chal_db::{Database, GameFilter, GameListing, GameResult, SortBy, SortColumn, Speed};
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::databases;
use crate::people::Person;
use crate::ui::{GameRow, MainWindow};

/// Rows shown at once; the status line says how many match in all.
const LIMIT: usize = 1000;
/// How long the user must stop typing before the list searches.
const TYPING: Duration = Duration::from_millis(150);

/// A position from the Openings page, and whose games to look for it in.
#[derive(Clone, Debug, PartialEq)]
struct Narrowed {
    zobrist: u64,
    person: Person,
    colour: Option<Color>,
}

thread_local! {
    /// Counts searches, so a slow one that finishes late is dropped.
    static SEARCH: Cell<u64> = const { Cell::new(0) };
    static TIMER: Timer = Timer::default();
    static NARROWED: RefCell<Option<Narrowed>> = const { RefCell::new(None) };
}

/// Lists the games of My games that reach a position, on the Database page.
pub fn show_position(window: &MainWindow, zobrist: u64, person: Person, colour: Option<Color>) {
    window.set_position_label(position_label(&person, colour).into());
    NARROWED.with(|narrowed| {
        *narrowed.borrow_mut() = Some(Narrowed {
            zobrist,
            person,
            colour,
        });
    });
    empty_filters(window);
    crate::open_page(window, "database");
    choose(window, "My games");
}

/// "Position from Openings, in Carlsen's games with White".
fn position_label(person: &Person, colour: Option<Color>) -> String {
    let side = match colour {
        Some(Color::White) => " with White",
        Some(Color::Black) => " with Black",
        None => "",
    };
    if person.is_everyone() {
        "Position from Openings".to_owned()
    } else {
        format!("Position from Openings, in {}{side}", person.games())
    }
}

/// Lists games again whatever their positions.
pub fn clear_position(window: &MainWindow) {
    NARROWED.with(|narrowed| narrowed.borrow_mut().take());
    window.set_position_label("".into());
    refresh(window);
}

/// Empties every filter box and lists again.
pub fn clear_filters(window: &MainWindow) {
    empty_filters(window);
    refresh(window);
}

fn empty_filters(window: &MainWindow) {
    window.set_filter_text("".into());
    window.set_filter_player("".into());
    window.set_filter_eco("".into());
    window.set_filter_date_from("".into());
    window.set_filter_date_to("".into());
    window.set_filter_colour(0);
    window.set_filter_result(0);
    window.set_filter_speed(0);
    window.set_filter_show(0);
}

/// A filter changed: lists again once the user stops typing.
pub fn filter_changed(window: &MainWindow) {
    let weak = window.as_weak();
    TIMER.with(|timer| {
        timer.start(TimerMode::SingleShot, TYPING, move || {
            if let Some(window) = weak.upgrade() {
                refresh(&window);
            }
        });
    });
}

/// Sorts by `column`, or the other way round if it already does.
pub fn sort_by(window: &MainWindow, column: &str) {
    let again = window.get_sort_column() == column;
    window.set_sort_descending(if again {
        !window.get_sort_descending()
    } else {
        // The newest and the strongest are what people look for first.
        matches!(column, "date" | "rating")
    });
    window.set_sort_column(column.into());
    refresh(window);
}

/// Highlights game `number` and shows it on the small board.
pub fn select(window: &MainWindow, number: i32) {
    if window.get_selected_game() != number {
        window.set_selected_game(number);
        crate::preview::show_selected(window);
    }
}

/// Keeps the highlighted game if it is still listed, or takes the first.
/// The small board is drawn again either way: the game may have a new
/// review.
pub fn keep_selection(window: &MainWindow) {
    let games = window.get_games();
    let selected = window.get_selected_game();
    if !games.iter().any(|row| row.number == selected) {
        window.set_selected_game(games.row_data(0).map_or(0, |row| row.number));
    }
    crate::preview::show_selected(window);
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
        select(window, row.number);
    }
    next
}

/// Opens the highlighted game on the Game page, at the move the small
/// board was stepped to.
pub fn list_open(window: &MainWindow) {
    let selected = window.get_selected_game();
    if selected <= 0 {
        return;
    }
    let ply = crate::preview::ply_to_open();
    crate::open_page(window, "game");
    if window.get_list_source() == "file" {
        if let Ok(number) = usize::try_from(selected) {
            crate::game_list::load_game(window, number, ply);
        }
        return;
    }
    let name = window.get_list_source().to_string();
    load_game_from(window, &name, i64::from(selected), ply);
}

/// Switches the game list to `source`: "file" or a database name.
pub fn choose(window: &MainWindow, source: &str) {
    if source == "file" {
        crate::game_list::reopen(window);
        return;
    }
    window.set_list_source(source.into());
    window.set_selected_game(0);
    refresh(window);
}

/// Lists the current database's games again, for example after an import.
pub fn refresh_if_showing(window: &MainWindow, name: &str) {
    if window.get_list_source() == name {
        refresh(window);
    }
    crate::openings::refresh(window);
}

/// Runs the search for the chosen database and filters.
pub fn refresh(window: &MainWindow) {
    TIMER.with(Timer::stop);
    let name = window.get_list_source().to_string();
    if name == "file" {
        return;
    }
    let Some(path) = databases::path_of(&name) else {
        window.set_games(ModelRc::default());
        crate::remove_games::listed(window, &name);
        window.set_games_status(format!("{name} is not open.").into());
        return;
    };
    let filter = filter_from(window);
    let filtered = filter != GameFilter::default();
    let sort = SortBy {
        column: sort_column(&window.get_sort_column()),
        descending: window.get_sort_descending(),
    };
    let search = SEARCH.with(|count| {
        count.set(count.get() + 1);
        count.get()
    });
    window.set_games_status("Searching…".into());
    crate::review_many::listing(window);
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let is_current = move |window: &MainWindow, name: &str| {
            SEARCH.with(Cell::get) == search && window.get_list_source() == name
        };
        let db = Database::open_another(&path);
        let found = db.as_ref().map_err(ToString::to_string).and_then(|db| {
            db.find_games(&filter, sort, LIMIT)
                .map_err(|error| error.to_string())
        });
        let listed = name.clone();
        let _ = weak.upgrade_in_event_loop(move |window| {
            if !is_current(&window, &name) {
                return;
            }
            match found {
                Ok((games, total)) => {
                    let status = status_text(&name, games.len(), total, filtered);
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
                    keep_selection(&window);
                }
                Err(error) => {
                    window.set_games(ModelRc::default());
                    crate::remove_games::listed(&window, &name);
                    window.set_games_status(format!("Could not search {name}: {error}").into());
                }
            }
        });
        // Counted after the list is up, because it takes a while in a
        // large database.
        let to_review = db.and_then(|db| db.count_matching_reviews(&filter));
        let _ = weak.upgrade_in_event_loop(move |window| {
            if let Ok(to_review) = to_review
                && is_current(&window, &listed)
            {
                crate::review_many::listed(&window, &listed, filter, sort, to_review);
            }
        });
    });
}

/// Loads game `id` of database `name` onto the board, with its saved
/// review, and shows the position after `ply` moves.
pub fn load_game_from(window: &MainWindow, name: &str, id: i64, ply: usize) {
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
            let node = crate::reports::main_line_node(&game, ply);
            crate::show_game(window, game, plies);
            crate::review::open_stored(window, &name, id);
            crate::update_board(window, |state| state.go_to(node));
            crate::refresh_side_lines(window);
        }
        Some(Ok(Err(error))) => window.set_game_title(format!("Could not load {error}.").into()),
        _ => window.set_game_title("That game is no longer in the database.".into()),
    }
}

fn filter_from(window: &MainWindow) -> GameFilter {
    let narrowed = NARROWED.with(|narrowed| narrowed.borrow().clone());
    let colour = match window.get_filter_colour() {
        1 => Some(Color::White),
        2 => Some(Color::Black),
        _ => None,
    };
    GameFilter {
        text: window.get_filter_text().to_string(),
        player: window.get_filter_player().to_string(),
        // The Player box wins over whose games Openings was counting.
        colour: colour.or(narrowed.as_ref().and_then(|narrowed| narrowed.colour)),
        position: narrowed.as_ref().map(|narrowed| narrowed.zobrist),
        names: narrowed.map_or_else(Vec::new, |narrowed| narrowed.person.names),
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
        reviewed: match window.get_filter_show() {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        },
    }
}

/// The column a heading of `database.slint` sorts by.
fn sort_column(name: &str) -> SortColumn {
    match name {
        "white" => SortColumn::White,
        "black" => SortColumn::Black,
        "rating" => SortColumn::Rating,
        "result" => SortColumn::Result,
        "event" => SortColumn::Event,
        "eco" => SortColumn::Eco,
        "moves" => SortColumn::Moves,
        _ => SortColumn::Date,
    }
}

fn status_text(name: &str, shown: usize, total: u64, filtered: bool) -> String {
    let games = if total == 1 { "game" } else { "games" };
    let all = databases::count_text(Some(total));
    if (shown as u64) < total {
        let shown = databases::count_text(u64::try_from(shown).ok());
        format!("The first {shown} of {all} {games}")
    } else if total == 0 && filtered {
        "No games match".to_owned()
    } else if total == 0 {
        format!("No games yet in {name}. Import a PGN file to add some.")
    } else {
        format!("{all} {games}")
    }
}

pub fn game_row(game: &GameListing, is_new: bool) -> GameRow {
    crate::game_list::RowParts {
        number: game.id,
        white: &game.white,
        white_elo: game.white_elo,
        black: &game.black,
        black_elo: game.black_elo,
        result: &game.result,
        date: &game.date,
        event: &game.event,
        eco: &game.eco,
        ply_count: usize::try_from(game.ply_count).unwrap_or(0),
        reviewed: game.reviewed,
        is_new,
        queue: crate::review_many::queue_name(game.queued),
    }
    .row()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_says_when_rows_are_cut() {
        assert_eq!(
            status_text("Reference games", 1000, 25_000, false),
            "The first 1,000 of 25,000 games"
        );
        assert_eq!(status_text("My games", 3, 3, true), "3 games");
        assert_eq!(status_text("My games", 0, 0, true), "No games match");
        assert_eq!(
            status_text("Reference games", 0, 0, false),
            "No games yet in Reference games. Import a PGN file to add some."
        );
    }

    #[test]
    fn rows_leave_out_what_is_unknown() {
        let game = GameListing {
            id: 7,
            white: "Rashed".into(),
            black: "?".into(),
            white_elo: Some(1650),
            result: "1-0".into(),
            date: "2026.??.??".into(),
            event: "?".into(),
            eco: "C20".into(),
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
        assert_eq!((row.date.as_str(), row.event.as_str()), ("2026", ""));
        assert_eq!((row.eco.as_str(), row.moves.as_str()), ("C20", "4"));
    }

    /// Every heading of the table sorts by a column of its own.
    #[test]
    fn every_heading_sorts() {
        let table = include_str!("../ui/database.slint");
        for (name, column) in [
            ("white", SortColumn::White),
            ("black", SortColumn::Black),
            ("rating", SortColumn::Rating),
            ("result", SortColumn::Result),
            ("date", SortColumn::Date),
            ("event", SortColumn::Event),
            ("eco", SortColumn::Eco),
            ("moves", SortColumn::Moves),
        ] {
            assert_eq!(sort_column(name), column);
            assert!(table.contains(&format!("column: \"{name}\"")), "{name}");
        }
    }

    #[test]
    fn a_position_says_whose_games_it_is_in() {
        assert_eq!(
            position_label(&Person::default(), Some(Color::White)),
            "Position from Openings"
        );
    }
}

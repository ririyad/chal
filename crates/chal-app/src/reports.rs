// SPDX-License-Identifier: GPL-3.0-or-later
//! The reports window. The error report counts the errors in your last
//! reviewed games in My games and lists each one (clicking an entry opens
//! it on the board); the style profile describes how a player plays.

use std::cell::RefCell;

use chal_analysis::{
    Counts, DEFAULT_GAMES, ErrorEntry, ErrorReport, StyleStats, error_report, style_profile,
};
use chal_core::{Color, Game, NodeId};
use chal_db::{Database, GameFilter};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use crate::ui::{MainWindow, ReportCount, ReportEntry, ReportWindow, StyleRow};

/// The database the report reads: the user's own games.
const DATABASE: &str = "My games";

/// At most this many "what went wrong" rows, so the column fits.
const TAG_ROWS: usize = 8;

thread_local! {
    static WINDOW: RefCell<Option<ReportWindow>> = const { RefCell::new(None) };
    /// The listed entries' games and plies, in row order.
    static ENTRIES: RefCell<Vec<(i64, u32)>> = const { RefCell::new(Vec::new()) };
}

/// Opens the report window (or brings it back) and counts again.
pub fn open(main: &MainWindow) {
    let report = WINDOW.with(|window| {
        let mut window = window.borrow_mut();
        if window.is_none() {
            *window = create(main.as_weak());
        }
        window.as_ref().map(ComponentHandle::clone_strong)
    });
    if let Some(report) = report {
        let _ = report.show();
        refresh(main, &report);
    }
}

/// Counts again after games were removed, if the window is showing. Until
/// then its entries open nothing, because their games may be gone.
pub fn refresh_if_open(main: &MainWindow) {
    ENTRIES.with(|list| list.borrow_mut().clear());
    let report = WINDOW.with(|window| window.borrow().as_ref().map(ComponentHandle::clone_strong));
    if let Some(report) = report.filter(|report| report.window().is_visible()) {
        refresh(main, &report);
    }
}

fn create(main: Weak<MainWindow>) -> Option<ReportWindow> {
    let report = ReportWindow::new().ok()?;
    let weak = main.clone();
    report.on_entry_clicked(move |index| {
        if let Some(main) = weak.upgrade() {
            entry_clicked(&main, index);
        }
    });
    let weak_report = report.as_weak();
    report.on_refresh(move || {
        if let (Some(main), Some(report)) = (main.upgrade(), weak_report.upgrade()) {
            refresh(&main, &report);
        }
    });
    Some(report)
}

/// Counts on a worker thread, using the main window's filter boxes.
fn refresh(main: &MainWindow, report: &ReportWindow) {
    let filter = GameFilter {
        position: None,
        names: crate::sync::own_names(),
        ..crate::db_list::filter_from(main)
    };
    let Some(path) = crate::databases::path_of(DATABASE) else {
        report.set_heading(format!("{DATABASE} is not open.").into());
        return;
    };
    report.set_heading("Counting…".into());
    report.set_style_heading("Counting…".into());
    let weak = report.as_weak();
    std::thread::spawn(move || {
        let found = Database::open_another(&path).and_then(|db| {
            let errors = error_report(&db, &filter, DEFAULT_GAMES)?;
            let style = style_profile(&db, &filter, DEFAULT_GAMES)?;
            Ok((errors, style))
        });
        let _ = weak.upgrade_in_event_loop(move |report| match found {
            Ok((errors, style)) => {
                show(&report, &errors, &filter);
                show_style(&report, style.as_ref(), &filter);
            }
            Err(error) => {
                report.set_heading(format!("Could not count: {error}").into());
                report.set_style_heading(format!("Could not count: {error}").into());
            }
        });
    });
}

fn show_style(window: &ReportWindow, stats: Option<&StyleStats>, filter: &GameFilter) {
    let Some(stats) = stats.filter(|s| s.games > 0) else {
        window.set_style_heading("Style profile".into());
        window.set_style_summary(
            if !filter.has_player() {
                "Type your name in the Player box of the game list, then press Count again."
                    .to_owned()
            } else if filter.player.trim().is_empty() {
                format!(
                    "No games in {DATABASE} played as {} match the filters. To see another \
                     player, type a name in the Player box, then press Count again.",
                    filter.names.join(" or ")
                )
            } else {
                format!("None of the games in {DATABASE} match that player and the filters.")
            }
            .into(),
        );
        window.set_style_rows(ModelRc::default());
        return;
    };
    window.set_style_heading(match filter.player.trim() {
        "" => "Your style".into(),
        player => format!("{player}'s style").into(),
    });
    let reviewed = if stats.reviewed == 0 {
        " Review some of these games to add sacrifices and accuracy by phase.".to_owned()
    } else {
        let verb = if stats.reviewed == 1 { "is" } else { "are" };
        format!(" {} of them {verb} reviewed.", stats.reviewed)
    };
    window.set_style_summary(
        format!(
            "From the newest {} games in {DATABASE} matching the filters.{reviewed}",
            stats.games
        )
        .into(),
    );
    let rows: Vec<StyleRow> = stats
        .measures()
        .into_iter()
        .map(|m| StyleRow {
            name: m.name.into(),
            value: m.value.into(),
            reading: m.reading.into(),
        })
        .collect();
    window.set_style_rows(model(rows));
}

fn show(window: &ReportWindow, report: &ErrorReport, filter: &GameFilter) {
    window.set_heading(heading(filter).into());
    window.set_summary(summary(report, filter).into());
    let phases: Vec<ReportCount> = report
        .by_phase()
        .iter()
        .map(|(phase, counts)| count_row(phase.name(), counts))
        .collect();
    let colours: Vec<ReportCount> = report
        .by_colour()
        .iter()
        .map(|(colour, counts)| count_row(colour_name(*colour), counts))
        .collect();
    let clocks: Vec<ReportCount> = report
        .by_clock()
        .iter()
        .map(|(band, counts)| count_row(band.name(), counts))
        .collect();
    let tags: Vec<ReportCount> = report
        .by_tag()
        .iter()
        .take(TAG_ROWS)
        .map(|(tag, counts)| count_row(&capitalised(tag), counts))
        .collect();
    let entries: Vec<ReportEntry> = report.entries.iter().map(entry_row).collect();
    ENTRIES.with(|list| {
        *list.borrow_mut() = report.entries.iter().map(|e| (e.game_id, e.ply)).collect();
    });
    window.set_phases(model(phases));
    window.set_colours(model(colours));
    window.set_clocks(model(clocks));
    window.set_tags(model(tags));
    window.set_entries(model(entries));
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn heading(filter: &GameFilter) -> String {
    let player = filter.player.trim();
    if player.is_empty() && filter.has_player() {
        format!("Your errors in the last {DEFAULT_GAMES} reviewed games")
    } else if player.is_empty() {
        format!("Errors in your last {DEFAULT_GAMES} reviewed games")
    } else {
        format!("{player}'s errors in the last {DEFAULT_GAMES} reviewed games")
    }
}

fn summary(report: &ErrorReport, filter: &GameFilter) -> String {
    let own = filter.player.trim().is_empty() && filter.has_player();
    if report.games == 0 && own {
        return format!(
            "No reviewed games in {DATABASE} played as {} match. Open one and press \
             Review game, or type another name in the Player box.",
            filter.names.join(" or ")
        );
    }
    if report.games == 0 {
        return format!(
            "No reviewed games in {DATABASE} match. Open games from {DATABASE} and \
             press Review game; each review is saved and counted here."
        );
    }
    let totals = report.totals();
    let whose = if own {
        format!(" Only moves played as {} count.", filter.names.join(" or "))
    } else if filter.has_player() {
        String::new()
    } else {
        " Both sides' moves count; type your name in the Player box to count only yours.".to_owned()
    };
    let filtered = GameFilter {
        player: String::new(),
        names: Vec::new(),
        colour: None,
        ..filter.clone()
    } != GameFilter::default();
    let games = if report.games == 1 { "game" } else { "games" };
    format!(
        "{} {games}, {} moves: {}, {}, {}.{}{}",
        report.games,
        report.moves,
        plural(totals.inaccuracies, "inaccuracy", "inaccuracies"),
        plural(totals.mistakes, "mistake", "mistakes"),
        plural(totals.blunders, "blunder", "blunders"),
        whose,
        if filtered {
            " The game list's filters apply."
        } else {
            ""
        }
    )
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn count_row(label: &str, counts: &Counts) -> ReportCount {
    let int = |n: usize| i32::try_from(n).unwrap_or(i32::MAX);
    ReportCount {
        label: label.into(),
        inaccuracies: int(counts.inaccuracies),
        mistakes: int(counts.mistakes),
        blunders: int(counts.blunders),
    }
}

fn entry_row(entry: &ErrorEntry) -> ReportEntry {
    let mut detail = vec![
        entry.players.clone(),
        entry.date.clone(),
        entry.phase.name().to_lowercase(),
        entry.tags.join(", "),
    ];
    if let Some(clock) = entry.clock {
        let secs = clock.as_secs();
        detail.push(format!("{}:{:02} left", secs / 60, secs % 60));
    }
    detail.retain(|part| crate::game_list::known(part));
    ReportEntry {
        title: entry.move_text.clone().into(),
        detail: SharedString::from(detail.join(" · ")),
        class: entry.classification.name().into(),
    }
}

fn colour_name(colour: Color) -> &'static str {
    match colour {
        Color::White => "With White",
        Color::Black => "With Black",
    }
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Opens the entry's game on the board at the position after the error.
fn entry_clicked(main: &MainWindow, index: i32) {
    let entry = ENTRIES.with(|list| {
        usize::try_from(index)
            .ok()
            .and_then(|i| list.borrow().get(i).copied())
    });
    let Some((game_id, ply)) = entry else {
        return;
    };
    main.set_panel("game".into());
    crate::db_list::load_game_from(main, DATABASE, game_id);
    let node = main_line_node(&crate::played_game(), ply);
    crate::update_board(main, |state| state.go_to(node));
}

/// The main-line node `ply` moves from the start (or the last one).
fn main_line_node(game: &Game, ply: u32) -> NodeId {
    let mut node = Game::ROOT;
    for _ in 0..ply {
        match game.next(node) {
            Some(next) => node = next,
            None => break,
        }
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_the_main_line() {
        let mut game = Game::default();
        let e4 = game.add_san(Game::ROOT, "e4").unwrap();
        let e5 = game.add_san(e4, "e5").unwrap();
        assert_eq!(main_line_node(&game, 0), Game::ROOT);
        assert_eq!(main_line_node(&game, 2), e5);
        assert_eq!(main_line_node(&game, 9), e5);
    }

    #[test]
    fn capitalises_tags() {
        assert_eq!(capitalised("allowed a fork"), "Allowed a fork");
        assert_eq!(capitalised(""), "");
    }
}

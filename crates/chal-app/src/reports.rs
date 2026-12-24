// SPDX-License-Identifier: GPL-3.0-or-later
//! The Reports page. The error report counts the errors in a player's last
//! reviewed games in My games and lists each one, with the chosen one on a
//! small board; the style profile describes how they play. Progress is in
//! `progress.rs`.

use std::cell::{Cell, RefCell};

use chal_analysis::{
    Classification, Counts, ErrorEntry, ErrorReport, StyleStats, error_report, style_profile,
};
use chal_core::{Color, Game, NodeId};
use chal_db::{Database, GameFilter};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::board_view::PieceLayer;
use crate::databases::{count_text, plural};
use crate::people::{self, Person};
use crate::preview::{Loaded, Preview};
use crate::ui::{
    MainWindow, PreviewData, ReportCount, ReportEntry, ReportTable, Reports, StyleRow,
};

/// The index of Progress among the page's reports.
const PROGRESS: i32 = 2;

pub const PAGE: &str = "reports";
/// The database the reports read: the user's own games.
const DATABASE: &str = "My games";
/// The choices of the Games box, in its order.
const AMOUNTS: [usize; 3] = [50, 200, usize::MAX];
/// At most this many "what went wrong" rows, so the column fits.
const TAG_ROWS: usize = 8;

/// What was counted last, so that switching between the reports is instant.
struct Counted {
    person: Person,
    errors: ErrorReport,
    style: Option<StyleStats>,
}

thread_local! {
    static COUNTED: RefCell<Option<Counted>> = const { RefCell::new(None) };
    static PIECES: PieceLayer = PieceLayer::default();
    /// Counts requests, so a slow one that finishes late is dropped.
    static COUNT: Cell<u64> = const { Cell::new(0) };
    static PREVIEW: Cell<u64> = const { Cell::new(0) };
}

/// Wires the page's callbacks.
pub fn connect(window: &MainWindow) {
    let page = window.global::<Reports>();
    let weak = window.as_weak();
    page.on_changed(move || {
        if let Some(window) = weak.upgrade() {
            refresh(&window);
        }
    });
    let weak = window.as_weak();
    page.on_mode_changed(move || {
        if let Some(window) = weak.upgrade() {
            if is_counted(&window) {
                show(&window);
            } else {
                refresh(&window);
            }
        }
    });
    let weak = window.as_weak();
    page.on_entry_selected(move |index| {
        if let Some(window) = weak.upgrade() {
            select(&window, index);
        }
    });
    let weak = window.as_weak();
    page.on_entry_opened(move |index| {
        if let Some(window) = weak.upgrade() {
            open_entry(&window, index);
        }
    });
}

/// The page was opened: counts again, because games may have been reviewed.
pub fn opened(window: &MainWindow) {
    people::refresh(window, refresh);
}

/// Counts again after games were removed. Until then the page's entries
/// open nothing, because their games may be gone.
pub fn games_removed(window: &MainWindow) {
    forget();
    if window.get_page() == PAGE {
        refresh(window);
    }
}

/// Counts again after games were reviewed, if the page is open.
pub fn games_reviewed(window: &MainWindow) {
    if window.get_page() == PAGE {
        refresh(window);
    }
}

fn is_counted(window: &MainWindow) -> bool {
    if window.global::<Reports>().get_mode() == PROGRESS {
        crate::progress::is_read()
    } else {
        COUNTED.with(|counted| counted.borrow().is_some())
    }
}

fn forget() {
    next(&COUNT);
    COUNTED.with(|counted| counted.borrow_mut().take());
    crate::progress::forget();
}

/// Counts on a worker thread what the page shows; the other reports are
/// counted again when they are chosen.
pub fn refresh(window: &MainWindow) {
    let page = window.global::<Reports>();
    let Some(path) = crate::databases::path_of(DATABASE) else {
        page.set_nothing_title(format!("{DATABASE} is not open").into());
        return;
    };
    forget();
    if page.get_mode() == PROGRESS {
        crate::progress::refresh(window, DATABASE);
        return;
    }
    let person = people::current();
    let filter = GameFilter {
        names: person.names.clone(),
        ..GameFilter::default()
    };
    let limit = usize::try_from(page.get_amount())
        .ok()
        .and_then(|index| AMOUNTS.get(index).copied())
        .unwrap_or(AMOUNTS[0]);
    let count = next(&COUNT);
    page.set_summary("Counting…".into());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let found = Database::open_another(&path).and_then(|db| {
            let mut errors = error_report(&db, &filter, limit)?;
            worst_first(&mut errors.entries);
            let style = style_profile(&db, &filter, limit)?;
            Ok((errors, style))
        });
        let _ = weak.upgrade_in_event_loop(move |window| {
            if COUNT.with(Cell::get) != count {
                return;
            }
            match found {
                Ok((errors, style)) => {
                    COUNTED.with(|counted| {
                        *counted.borrow_mut() = Some(Counted {
                            person,
                            errors,
                            style,
                        });
                    });
                    show(&window);
                }
                Err(error) => window
                    .global::<Reports>()
                    .set_summary(format!("Could not count: {error}").into()),
            }
        });
    });
}

fn next(counter: &'static std::thread::LocalKey<Cell<u64>>) -> u64 {
    counter.with(|count| {
        count.set(count.get() + 1);
        count.get()
    })
}

/// Blunders, then mistakes, then inaccuracies; newest game first in each.
fn worst_first(entries: &mut [ErrorEntry]) {
    entries.sort_by_key(|entry| match entry.classification {
        Classification::Blunder => 0,
        Classification::Mistake => 1,
        _ => 2,
    });
}

/// Shows the chosen report from what was counted.
pub fn show(window: &MainWindow) {
    let page = window.global::<Reports>();
    if page.get_mode() == PROGRESS {
        if crate::progress::is_read() {
            page.set_summary("".into());
            show_nothing(&page, crate::progress::show(window));
        }
        return;
    }
    COUNTED.with(|counted| {
        let counted = counted.borrow();
        let Some(counted) = counted.as_ref() else {
            return;
        };
        let nothing = if page.get_mode() == 0 {
            show_errors(&page, &counted.errors);
            page.set_summary(errors_summary(&counted.errors).into());
            no_errors(&counted.errors, &counted.person)
        } else {
            let style = counted.style.as_ref().filter(|style| style.games > 0);
            page.set_summary(style.map(style_summary).unwrap_or_default().into());
            page.set_style_rows(style.map(style_rows).unwrap_or_default());
            no_style(style, &counted.person)
        };
        if nothing.is_some() {
            page.set_summary("".into());
        }
        show_nothing(&page, nothing);
    });
    if page.get_mode() == 0 {
        select(window, 0);
    }
}

fn show_nothing(page: &Reports<'_>, nothing: Option<Nothing>) {
    let nothing = nothing.unwrap_or_default();
    page.set_nothing_title(nothing.title.into());
    page.set_nothing_text(nothing.text.into());
    page.set_nothing_action(nothing.action.into());
}

/// What the page says when it has nothing to show, and what its button does.
#[derive(Debug, Default, PartialEq)]
pub struct Nothing {
    pub title: String,
    pub text: String,
    pub action: &'static str,
}

pub const OPEN_DATABASE: &str = "Open the Database";

fn no_errors(report: &ErrorReport, person: &Person) -> Option<Nothing> {
    if report.games > 0 && !report.entries.is_empty() {
        return None;
    }
    if report.games > 0 {
        return Some(Nothing {
            title: "No errors".into(),
            text: format!(
                "Stockfish found no inaccuracies, mistakes or blunders in {} reviewed {}.",
                report.games,
                if report.games == 1 { "game" } else { "games" }
            ),
            action: "",
        });
    }
    Some(if person.is_everyone() {
        Nothing {
            title: "Reports count your reviewed games".into(),
            text: "Open a game from the Database and press Review game. Each review is saved,                    and this page then shows where the mistakes happen."
                .into(),
            action: OPEN_DATABASE,
        }
    } else {
        Nothing {
            title: format!("None of {} are reviewed yet", person.games()),
            text: "Open one from the Database and press Review game, or choose another player                    above."
                .into(),
            action: OPEN_DATABASE,
        }
    })
}

fn no_style(style: Option<&StyleStats>, person: &Person) -> Option<Nothing> {
    if style.is_some() {
        return None;
    }
    Some(if person.is_everyone() {
        Nothing {
            title: "Whose style?".into(),
            text: "The style profile describes one player. Choose one in the Player box above."
                .into(),
            action: "",
        }
    } else {
        Nothing {
            title: format!("{DATABASE} has none of {}", person.games()),
            text: "Import some, or choose another player above.".into(),
            action: OPEN_DATABASE,
        }
    })
}

/// "12 reviewed games, 480 moves".
fn errors_summary(report: &ErrorReport) -> String {
    let count = |n: usize| count_text(u64::try_from(n).ok());
    format!(
        "{} reviewed {}, {} moves",
        count(report.games),
        if report.games == 1 { "game" } else { "games" },
        count(report.moves)
    )
}

fn style_summary(stats: &StyleStats) -> String {
    let games = plural(stats.games, "game");
    match stats.reviewed {
        0 => format!("{games}. Review some to add sacrifices and accuracy by phase."),
        reviewed => format!("{games}, {reviewed} of them reviewed"),
    }
}

fn style_rows(stats: &StyleStats) -> ModelRc<StyleRow> {
    let rows = stats.measures().into_iter().map(|m| StyleRow {
        name: m.name.into(),
        value: m.value.into(),
        reading: m.reading.into(),
    });
    model(rows.collect())
}

fn show_errors(page: &Reports<'_>, report: &ErrorReport) {
    page.set_totals(count_row("", &report.totals()));
    let phases = report.by_phase();
    let colours = report.by_colour();
    let clocks = report.by_clock();
    let tags = report.by_tag();
    let tables = [
        table(
            "By phase",
            phases.iter().map(|(p, c)| count_row(p.name(), c)),
        ),
        table(
            "By colour",
            colours
                .iter()
                .map(|(side, c)| count_row(colour_name(*side), c)),
        ),
        table(
            "By time left",
            clocks.iter().map(|(band, c)| count_row(band.name(), c)),
        ),
        table(
            "What went wrong",
            tags.iter()
                .take(TAG_ROWS)
                .map(|(tag, c)| count_row(&capitalised(tag), c)),
        ),
    ];
    // Without clock times in the games there is no table for them.
    let tables = tables.into_iter().filter(|t| t.rows.row_count() > 0);
    page.set_tables(model(tables.collect()));
    page.set_entries(model(report.entries.iter().map(entry_row).collect()));
}

fn table(title: &str, rows: impl Iterator<Item = ReportCount>) -> ReportTable {
    let rows: Vec<ReportCount> = rows.collect();
    let total = |row: &ReportCount| row.inaccuracies + row.mistakes + row.blunders;
    ReportTable {
        title: title.into(),
        most: rows.iter().map(total).max().unwrap_or(0),
        rows: model(rows),
    }
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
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
    let mut wrong = entry.tags.join(", ");
    if let Some(clock) = entry.clock {
        let secs = clock.as_secs();
        wrong.push_str(&format!(" · {}:{:02} left", secs / 60, secs % 60));
    }
    ReportEntry {
        r#move: entry.move_text.as_str().into(),
        class: entry.classification.name().into(),
        players: surnames(&entry.players).into(),
        phase: entry.phase.name().into(),
        wrong: capitalised(&wrong).into(),
    }
}

/// "Carlsen – Karjakin" from "Carlsen, Magnus – Karjakin, Sergey", so that
/// both names fit on the row.
fn surnames(players: &str) -> String {
    let surname = |name: &str| name.split(',').next().unwrap_or(name).trim().to_owned();
    players
        .split(" – ")
        .map(surname)
        .collect::<Vec<_>>()
        .join(" – ")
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

/// The game and ply of the error on row `index`.
fn entry_at(index: i32) -> Option<(i64, u32)> {
    let index = usize::try_from(index).ok()?;
    COUNTED.with(|counted| {
        let counted = counted.borrow();
        let entry = counted.as_ref()?.errors.entries.get(index)?;
        Some((entry.game_id, entry.ply))
    })
}

/// Shows the error on row `index` on the small board; a row past either
/// end changes nothing.
fn select(window: &MainWindow, index: i32) {
    let page = window.global::<Reports>();
    let entry = entry_at(index);
    if entry.is_none() && index != 0 {
        return;
    }
    let request = next(&PREVIEW);
    let path = crate::databases::path_of(DATABASE);
    let (Some((id, ply)), Some(path)) = (entry, path) else {
        page.set_selected(-1);
        page.set_preview(PreviewData::default());
        return;
    };
    page.set_selected(index);
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let loaded = Loaded::from_database(&path, id);
        let _ = weak.upgrade_in_event_loop(move |window| {
            if PREVIEW.with(Cell::get) != request {
                return;
            }
            let data = loaded.map(|loaded| {
                let preview = Preview::new(loaded, usize::try_from(ply).ok());
                PIECES.with(|pieces| preview.data(pieces))
            });
            window
                .global::<Reports>()
                .set_preview(data.unwrap_or_default());
        });
    });
}

/// Opens the entry's game on the board at the position after the error.
fn open_entry(window: &MainWindow, index: i32) {
    let Some((game_id, ply)) = entry_at(index) else {
        return;
    };
    crate::open_page(window, "game");
    let ply = usize::try_from(ply).unwrap_or(0);
    crate::db_list::load_game_from(window, DATABASE, game_id, ply);
}

/// The main-line node `ply` moves from the start (or the last one).
pub fn main_line_node(game: &Game, ply: usize) -> NodeId {
    std::iter::successors(Some(Game::ROOT), |&id| game.next(id))
        .take(ply.saturating_add(1))
        .last()
        .unwrap_or(Game::ROOT)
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
    fn shortens_names_to_fit_the_row() {
        assert_eq!(
            surnames("Carlsen, Magnus – Karjakin, Sergey"),
            "Carlsen – Karjakin"
        );
        assert_eq!(surnames("player_1 – some_player"), "player_1 – some_player");
    }

    #[test]
    fn says_why_there_is_nothing_to_show() {
        let everyone = Person::default();
        let none = no_errors(&ErrorReport::default(), &everyone).unwrap();
        assert_eq!(none.title, "Reports count your reviewed games");
        let clean = ErrorReport {
            games: 1,
            moves: 30,
            entries: Vec::new(),
        };
        assert_eq!(errors_summary(&clean), "1 reviewed game, 30 moves");
        let clean = no_errors(&clean, &everyone).unwrap();
        assert_eq!((clean.title.as_str(), clean.action), ("No errors", ""));
        let style = no_style(None, &everyone).unwrap();
        assert_eq!(style.title, "Whose style?");
        assert_eq!(no_style(Some(&StyleStats::default()), &everyone), None);
    }

    #[test]
    fn capitalises_tags() {
        assert_eq!(capitalised("allowed a fork"), "Allowed a fork");
        assert_eq!(capitalised(""), "");
    }
}

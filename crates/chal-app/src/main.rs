// SPDX-License-Identifier: GPL-3.0-or-later
// Chal: an open-source chess database and analysis app. See LICENSE.

// Release builds are GUI apps on Windows, so no console window opens beside
// Chal. Debug builds keep the console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod analysis;
mod arrows;
mod board_colours;
mod board_state;
mod board_view;
mod databases;
mod db_list;
mod engine_setup;
mod export_games;
mod file_picker;
mod game_list;
mod move_list;
#[cfg(target_os = "macos")]
mod open_files;
mod openings;
mod people;
mod pieces;
mod play_out;
mod players;
mod preview;
mod progress;
mod remove_games;
mod reports;
mod review;
mod review_many;
mod settings;
mod settings_page;
mod side_lines;
mod sounds;
mod sync;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use chal_core::{Color, Game, NodeId, Role};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use board_state::BoardState;
use board_view::PieceLayer;

// Code generated from ui/*.slint. Lints are relaxed for generated code only.
mod ui {
    #![allow(clippy::unwrap_used)]
    slint::include_modules!();
}

use ui::{MainWindow, MoveLine, MoveToken, People, SquareData};

/// The page Chal starts on.
const DATABASE: &str = "database";

thread_local! {
    // The board lives on the UI thread. Worker threads reach it through
    // `slint::invoke_from_event_loop`, which runs their closures here.
    static STATE: RefCell<BoardState> = RefCell::new(BoardState::default());
    static PIECES: PieceLayer = PieceLayer::default();
    // False for the next redraw after a drag: the piece is already there.
    static ANIMATE: Cell<bool> = const { Cell::new(true) };
    static PAGE: RefCell<String> = RefCell::new(DATABASE.to_owned());
    // Live analysis goes on when the user comes back to the Game page.
    static PAUSED: Cell<bool> = const { Cell::new(false) };
}

/// Runs `update` on the board state, then redraws the board and move list.
pub fn update_board(window: &MainWindow, update: impl FnOnce(&mut BoardState)) {
    side_lines::clear_note();
    let fen = STATE.with(|state| {
        let before = state.borrow().current();
        let edits = state.borrow().edits();
        let before_fen = state.borrow().fen();
        update(&mut state.borrow_mut());
        let state = state.borrow();
        if let Some(san) = state.moved_san(before, &before_fen) {
            sounds::play(sounds::Sound::for_san(san));
        }
        // Another game starts again from no edits, so it is not saved here.
        if state.edits() > edits {
            side_lines::save(window, &state.kept_game());
        }
        refresh(window, &state);
        state.fen()
    });
    analysis::position_changed(window, &fen);
}

fn main() -> Result<(), slint::PlatformError> {
    let window = MainWindow::new()?;
    window.set_pieces(PIECES.with(PieceLayer::model));
    update_board(&window, |_| {});

    on(
        &window,
        MainWindow::on_square_pressed,
        |state, index: i32| {
            if let Ok(index) = usize::try_from(index) {
                state.press(index);
            }
        },
    );
    on(
        &window,
        MainWindow::on_square_released,
        |state, index: i32| {
            let before = state.current();
            state.release(usize::try_from(index).ok());
            if state.current() != before {
                ANIMATE.with(|animate| animate.set(false));
            }
        },
    );
    on(
        &window,
        MainWindow::on_promotion_chosen,
        |state, letter: SharedString| {
            state.promote(promotion_role(&letter));
        },
    );
    on(&window, MainWindow::on_move_clicked, |state, node: i32| {
        if let Ok(node) = usize::try_from(node) {
            state.go_to(NodeId(node));
        }
    });
    on(
        &window,
        MainWindow::on_navigate,
        |state, step: SharedString| match step.as_str() {
            "back" => state.step_back(),
            "forward" => state.step_forward(),
            "start" => state.go_to_start(),
            "end" => state.go_to_end(),
            _ => {}
        },
    );
    let weak = window.as_weak();
    window.on_reset(move || {
        if let Some(window) = weak.upgrade() {
            review::leave(&window);
            play_out::leave();
            review::forget_source();
            window.set_save_destination(SharedString::default());
            update_board(&window, BoardState::reset);
            players::show(&window, &Game::default());
        }
    });

    let weak = window.as_weak();
    window.on_delete_line(move || {
        if let Some(window) = weak.upgrade() {
            update_board(&window, BoardState::delete_line);
        }
    });
    let weak = window.as_weak();
    window.on_undo_delete(move || {
        if let Some(window) = weak.upgrade() {
            update_board(&window, BoardState::undo_delete);
        }
    });
    let weak = window.as_weak();
    window.on_save_game(move || {
        if let Some(window) = weak.upgrade() {
            side_lines::save_game(&window);
        }
    });
    let weak = window.as_weak();
    window.on_export_board(move || {
        if let Some(window) = weak.upgrade() {
            export_games::ask_board(&window);
        }
    });
    let weak = window.as_weak();
    window.on_export_previewed(move || {
        if let Some(window) = weak.upgrade() {
            export_games::ask_selected(&window);
        }
    });
    let weak = window.as_weak();
    window.on_export_ticked(move || {
        if let Some(window) = weak.upgrade() {
            export_games::ask_ticked(&window);
        }
    });
    let weak = window.as_weak();
    window.on_export_chosen(move || {
        if let Some(window) = weak.upgrade() {
            export_games::chosen(&window);
        }
    });

    let weak = window.as_weak();
    window.on_graph_clicked(move |index| {
        let node = usize::try_from(index).ok().and_then(review::node_at);
        if let (Some(window), Some(node)) = (weak.upgrade(), node) {
            update_board(&window, |state| state.go_to(node));
        }
    });

    let weak = window.as_weak();
    window.on_import_pgn(move || {
        if let Some(window) = weak.upgrade() {
            databases::import_clicked(&window);
        }
    });

    let weak = window.as_weak();
    window.on_open_pgn(move || {
        if let Some(window) = weak.upgrade() {
            game_list::choose_and_open(&window);
        }
    });
    let weak = window.as_weak();
    window.on_open_pasted_pgn(move |text, source| {
        let game = match game_list::pasted_game(&text) {
            Ok(game) => game,
            Err(problem) => return problem.into(),
        };
        if let Some(window) = weak.upgrade() {
            show_game(&window, game, usize::MAX);
            if let Some(name) = databases::save_target(&source) {
                window.set_save_destination(name.into());
            }
            open_page(&window, "game");
        }
        SharedString::default()
    });
    let weak = window.as_weak();
    window.on_page_opened(move |page| {
        if let Some(window) = weak.upgrade() {
            page_opened(&window, &page);
        }
    });
    openings::connect(&window);
    reports::connect(&window);
    progress::connect(&window);
    review_many::connect(&window);
    let weak = window.as_weak();
    window.global::<People>().on_chosen(move || {
        if let Some(window) = weak.upgrade() {
            people::chosen(&window);
            openings::refresh(&window);
            reports::refresh(&window);
        }
    });
    let weak = window.as_weak();
    window.on_game_selected(move |number| {
        if let Some(window) = weak.upgrade() {
            db_list::select(&window, number);
        }
    });
    let weak = window.as_weak();
    window.on_preview_step(move |kind| {
        if let Some(window) = weak.upgrade() {
            preview::step(&window, &kind);
        }
    });
    let weak = window.as_weak();
    window.on_preview_open(move || {
        if let Some(window) = weak.upgrade() {
            db_list::list_open(&window);
        }
    });
    let weak = window.as_weak();
    window.on_sort_by(move |column| {
        if let Some(window) = weak.upgrade() {
            db_list::sort_by(&window, &column);
        }
    });
    let weak = window.as_weak();
    window.on_source_chosen(move |source| {
        if let Some(window) = weak.upgrade() {
            db_list::choose(&window, &source);
        }
    });
    let weak = window.as_weak();
    window.on_clear_filters(move || {
        if let Some(window) = weak.upgrade() {
            db_list::clear_filters(&window);
        }
    });
    let weak = window.as_weak();
    window.on_list_step(move |delta| {
        weak.upgrade()
            .map_or(-1, |window| db_list::list_step(&window, delta))
    });
    let weak = window.as_weak();
    window.on_list_open(move || {
        if let Some(window) = weak.upgrade() {
            db_list::list_open(&window);
        }
    });
    let weak = window.as_weak();
    window.on_untick_games(move || {
        if let Some(window) = weak.upgrade() {
            remove_games::untick(&window);
        }
    });
    let weak = window.as_weak();
    window.on_game_ticked(move |index, range| {
        if let Some(window) = weak.upgrade() {
            remove_games::row_clicked(&window, index, range);
        }
    });
    let weak = window.as_weak();
    window.on_tick_all_games(move || {
        if let Some(window) = weak.upgrade() {
            remove_games::toggle_all(&window);
        }
    });
    let weak = window.as_weak();
    window.on_remove_games(move || {
        if let Some(window) = weak.upgrade() {
            remove_games::ask(&window);
        }
    });
    window.on_open_about(about::open);
    settings_page::show(&window);
    sync::show_accounts(&window);
    let weak = window.as_weak();
    window.on_add_account(move |index, username| {
        if let Some(window) = weak.upgrade() {
            sync::add_account(&window, index, &username);
        }
    });
    let weak = window.as_weak();
    window.on_remove_account(move |index| {
        if let Some(window) = weak.upgrade() {
            sync::remove_account(&window, index);
        }
    });
    let weak = window.as_weak();
    window.on_bring_back(move |index| {
        if let Some(window) = weak.upgrade() {
            sync::bring_back(&window, index);
        }
    });
    let weak = window.as_weak();
    window.on_sync_clicked(move || {
        if let Some(window) = weak.upgrade() {
            sync::clicked(&window);
        }
    });
    let weak = window.as_weak();
    window.on_check_stockfish_update(move || {
        if let Some(window) = weak.upgrade() {
            engine_setup::check_for_update(&window);
        }
    });
    let weak = window.as_weak();
    window.on_settings_changed(move || {
        if let Some(window) = weak.upgrade() {
            settings_page::changed(&window);
        }
    });
    let weak = window.as_weak();
    window.on_clear_position(move || {
        if let Some(window) = weak.upgrade() {
            db_list::clear_position(&window);
        }
    });
    let weak = window.as_weak();
    window.on_filter_changed(move || {
        if let Some(window) = weak.upgrade() {
            db_list::filter_changed(&window);
        }
    });
    let weak = window.as_weak();
    window.on_download_engine(move || {
        if let Some(window) = weak.upgrade() {
            engine_setup::download(&window);
        }
    });
    let weak = window.as_weak();
    window.on_choose_engine(move || {
        if let Some(window) = weak.upgrade() {
            engine_setup::choose_file(&window);
        }
    });
    let weak = window.as_weak();
    window.on_toggle_analysis(move || {
        if let Some(window) = weak.upgrade() {
            toggle_analysis(&window);
        }
    });
    let weak = window.as_weak();
    window.on_review_game(move || {
        if let Some(window) = weak.upgrade() {
            review::toggle(&window);
        }
    });
    let weak = window.as_weak();
    window.on_play_out(move || {
        if let Some(window) = weak.upgrade() {
            play_out::clicked(&window);
        }
    });
    engine_setup::detect_at_startup(&window);
    databases::open_defaults(&window);
    review_many::show_state(&window);

    // `chal some.pgn` opens that file straight away.
    // Otherwise the list starts on My games.
    match std::env::args_os().nth(1) {
        Some(path) => game_list::open(&window, path.into()),
        None => db_list::choose(&window, "My games"),
    }

    #[cfg(target_os = "macos")]
    listen_for_files(&window);

    let result = window.run();
    side_lines::save_before_closing();
    result
}

/// Opens the files that macOS hands over, now or while Chal runs.
#[cfg(target_os = "macos")]
fn listen_for_files(window: &MainWindow) {
    let weak = window.as_weak();
    open_files::listen(move |path| {
        // Queued, because the first file can come before the event loop is
        // ready to draw.
        let _ = weak.upgrade_in_event_loop(move |window| game_list::open(&window, path));
    });
}

pub fn open_page(window: &MainWindow, page: &str) {
    window.set_page(page.into());
    page_opened(window, page);
}

/// Brings a page up to date as it opens. Live analysis rests while its
/// board is out of sight, so that it does not keep the computer busy.
fn page_opened(window: &MainWindow, page: &str) {
    if page == "game" {
        if PAUSED.with(|paused| paused.replace(false)) {
            start_analysis(window);
        }
    } else if analysis::is_running() {
        analysis::stop(window);
        PAUSED.with(|paused| paused.set(true));
    }
    let left = PAGE.with(|current| current.replace(page.to_owned()));
    if left == DATABASE && page != DATABASE && !window.get_importing() {
        // What an import or removal did has been read by now.
        window.set_import_status("".into());
    }
    match page {
        "game" => STATE.with(|state| review::show_offer(window, &state.borrow())),
        openings::PAGE => openings::opened(window),
        reports::PAGE => reports::opened(window),
        "settings" => sync::show_accounts(window),
        _ => {}
    }
}

fn toggle_analysis(window: &MainWindow) {
    if analysis::is_running() {
        analysis::stop(window);
    } else {
        start_analysis(window);
    }
}

fn start_analysis(window: &MainWindow) {
    match engine_setup::engine_path() {
        Some(path) => {
            let fen = STATE.with(|state| state.borrow().fen());
            analysis::start(window, path, fen);
        }
        None => window.set_analysis_depth("Choose an engine first.".into()),
    }
}

/// Wires a one-argument UI callback to a board update.
fn on<A: 'static>(
    window: &MainWindow,
    register: impl FnOnce(&MainWindow, Box<dyn Fn(A)>),
    update: impl Fn(&mut BoardState, A) + 'static,
) {
    let weak = window.as_weak();
    register(
        window,
        Box::new(move |arg| {
            if let Some(window) = weak.upgrade() {
                update_board(&window, |state| update(state, arg));
            }
        }),
    );
}

/// Shows a loaded game from its start position, with its players. Main-line
/// moves after the first `plies` are the user's own.
pub fn show_game(window: &MainWindow, game: Game, plies: usize) {
    review::leave(window);
    play_out::leave();
    review::forget_source();
    window.set_save_destination(SharedString::default());
    players::show(window, &game);
    update_board(window, |state| *state = BoardState::with_plies(game, plies));
}

/// The moves that lead to the position on the board, as a game of their
/// own, and how many they are.
pub fn line_on_board() -> (Game, usize) {
    STATE.with(|state| {
        let state = state.borrow();
        line_to(state.game(), state.current())
    })
}

fn line_to(game: &Game, node: NodeId) -> (Game, usize) {
    let mut moves: Vec<&str> = std::iter::successors(Some(node), |&id| game.node(id).parent)
        .filter_map(|id| game.node(id).played.as_ref())
        .map(|played| played.san.as_str())
        .collect();
    moves.reverse();
    let mut line = Game::new(game.node(Game::ROOT).position.clone());
    let mut end = Game::ROOT;
    for san in moves {
        // Always legal: it was played in the same position.
        let Ok(next) = line.add_san(end, san) else {
            break;
        };
        end = next;
    }
    let plies = line.ply(end);
    (line, plies)
}

/// A copy of the game on the board for background work, without the moves
/// the user added after its end.
pub fn played_game() -> Game {
    STATE.with(|state| state.borrow().played_game())
}

/// The game on the board as it was played, the same with the user's moves,
/// and how many main-line moves were played.
pub fn games_on_board() -> (Game, Game, usize) {
    STATE.with(|state| {
        let state = state.borrow();
        (state.played_game(), state.kept_game(), state.played_plies())
    })
}

/// Whether Stockfish added moves after the end of the board's game.
pub fn has_finish() -> bool {
    STATE.with(|state| !state.borrow().finish().is_empty())
}

/// Shows the bar under the move list again after something was saved.
pub fn refresh_side_lines(window: &MainWindow) {
    STATE.with(|state| side_lines::show(window, &state.borrow()));
}

/// Runs `update` on the game on the board, then redraws.
pub fn update_game(window: &MainWindow, update: impl FnOnce(&mut Game)) {
    update_board(window, |state| update(state.game_mut()));
}

fn refresh(window: &MainWindow, state: &BoardState) {
    let squares = board_view::squares(state);
    let animate = ANIMATE.with(|animate| animate.replace(true));
    PIECES.with(|pieces| pieces.show(&squares, animate));
    window.set_material(material_balance(&squares));
    window.set_squares(ModelRc::from(Rc::new(VecModel::from(squares))));
    window.set_status(state.status().into());
    window.set_white_to_move(state.position().side_to_move() == Color::White);
    window.set_promotion_colour(board_view::promotion_colour(state).into());
    show_move_lines(window, state);
    let (move_label, text) = explanation(state);
    window.set_explanation_move(move_label.into());
    window.set_explanation(text.into());
    review::show(window, state.current());
    review::show_offer(window, state);
    side_lines::show(window, state);
    play_out::show(window, state);
}

/// ("12. Nf3", "Develops the knight to f3.") for the current move, or who
/// is playing and what the game's author wrote about it at the start.
fn explanation(state: &BoardState) -> (String, String) {
    let game = state.game();
    let Some(label) = move_text(game, state.current()) else {
        return introduction(game);
    };
    let reviewed = review::explanation(state.current());
    match reviewed.or_else(|| chal_analysis::explain_node(game, state.current())) {
        Some(text) => (label, text),
        None => (String::new(), String::new()),
    }
}

fn introduction(game: &Game) -> (String, String) {
    let comment = move_list::clean_comment(&game.node(Game::ROOT).comment);
    if comment.is_empty() {
        return (String::new(), String::new());
    }
    let name = |side| players::player(game, side).name;
    let title = format!("{} – {}", name(Color::White), name(Color::Black));
    (title, comment)
}

/// "12. Nf3" or "12... Nc6" for a move; nothing for the start position.
pub fn move_text(game: &Game, node: NodeId) -> Option<String> {
    let node = game.node(node);
    let played = node.played.as_ref()?;
    let before = &game.node(node.parent?).position;
    let dots = match before.side_to_move() {
        Color::White => ".",
        Color::Black => "...",
    };
    Some(format!("{}{dots} {}", before.fullmove_number(), played.san))
}

/// White's material minus Black's, in pawns, from the board's piece codes.
fn material_balance(squares: &[SquareData]) -> i32 {
    squares
        .iter()
        .map(|square| {
            let mut code = square.piece.chars();
            let sign = match code.next() {
                Some('w') => 1,
                Some('b') => -1,
                _ => return 0,
            };
            let value = match code.next() {
                Some('Q') => 9,
                Some('R') => 5,
                Some('B' | 'N') => 3,
                Some('P') => 1,
                _ => 0,
            };
            sign * value
        })
        .sum()
}

thread_local! {
    // The move list's rows and each row's tokens. They are updated in place,
    // so stepping through a game changes only the cells that differ instead
    // of rebuilding the list, which made it flash and lose its scroll.
    static MOVE_LINES: Rc<VecModel<MoveLine>> = Rc::new(VecModel::default());
    static LINE_TOKENS: RefCell<Vec<Rc<VecModel<MoveToken>>>> = const { RefCell::new(Vec::new()) };
}

/// Shows the game's move list and which row holds the current move.
fn show_move_lines(window: &MainWindow, state: &BoardState) {
    use slint::Model;

    let lines = move_lines(state);
    let count = lines.len();
    let current_line = lines
        .iter()
        .position(|line| line.tokens.iter().any(|token| token.current));
    MOVE_LINES.with(|model| {
        LINE_TOKENS.with(|line_tokens| {
            let mut line_tokens = line_tokens.borrow_mut();
            for (row, line) in lines.into_iter().enumerate() {
                let same_shape = model.row_data(row).is_some_and(|old| {
                    old.indent == line.indent
                        && old.comment == line.comment
                        && old.heading == line.heading
                        && line_tokens
                            .get(row)
                            .is_some_and(|old| old.row_count() == line.tokens.len())
                });
                if same_shape {
                    let old = &line_tokens[row];
                    for (index, token) in line.tokens.into_iter().enumerate() {
                        if old.row_data(index).as_ref() != Some(&token) {
                            old.set_row_data(index, token);
                        }
                    }
                    continue;
                }
                let new_tokens = Rc::new(VecModel::from(line.tokens));
                let line = MoveLine {
                    indent: line.indent,
                    tokens: ModelRc::from(Rc::clone(&new_tokens)),
                    comment: line.comment,
                    heading: line.heading,
                };
                if row < model.row_count() {
                    line_tokens[row] = new_tokens;
                    model.set_row_data(row, line);
                } else {
                    line_tokens.push(new_tokens);
                    model.push(line);
                }
            }
            while model.row_count() > count {
                model.remove(model.row_count() - 1);
            }
            line_tokens.truncate(count);
        });
        window.set_move_lines(ModelRc::from(Rc::clone(model)));
    });
    window.set_current_line(
        current_line
            .and_then(|row| i32::try_from(row).ok())
            .unwrap_or(-1),
    );
}

/// A row of the move list before its tokens go into a model.
struct Row {
    indent: i32,
    tokens: Vec<MoveToken>,
    comment: SharedString,
    heading: SharedString,
}

/// The game's move list rows.
fn move_lines(state: &BoardState) -> Vec<Row> {
    let current = state.current();
    move_list::lines(state.game(), state.finish().first().copied())
        .into_iter()
        .map(column_main_line)
        .map(|line| {
            let tokens: Vec<MoveToken> = line
                .tokens
                .into_iter()
                .map(|token| MoveToken {
                    text: token.text.into(),
                    node: token
                        .node
                        .and_then(|id| i32::try_from(id.0).ok())
                        .unwrap_or(-1),
                    current: token.node == Some(current),
                    engine: token.node.is_some_and(|id| state.finish().contains(&id)),
                    eval: token
                        .eval
                        .map(analysis::eval_text)
                        .unwrap_or_default()
                        .into(),
                    class: token
                        .node
                        .and_then(review::classification)
                        .map(review::class_name)
                        .unwrap_or_default()
                        .into(),
                })
                .collect();
            Row {
                indent: i32::try_from(line.indent).unwrap_or(0),
                tokens,
                comment: line.comment.into(),
                heading: line.heading.into(),
            }
        })
        .collect()
}

/// Main-line rows are shown as columns (number, White, Black), so a row
/// that starts with Black's move gets "N." and an empty White cell.
fn column_main_line(mut line: move_list::Line) -> move_list::Line {
    if line.indent > 0 || line.tokens.is_empty() {
        return line;
    }
    if let Some(number) = line.tokens.first_mut()
        && number.node.is_none()
        && let Some(n) = number.text.strip_suffix("...")
    {
        number.text = format!("{n}.");
        line.tokens.insert(
            1,
            move_list::Token {
                text: "…".to_owned(),
                node: None,
                eval: None,
            },
        );
    }
    line
}

fn promotion_role(letter: &str) -> Option<Role> {
    match letter {
        "Q" => Some(Role::Queen),
        "R" => Some(Role::Rook),
        "B" => Some(Role::Bishop),
        "N" => Some(Role::Knight),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promotion_letters_map_to_roles() {
        assert_eq!(promotion_role("N"), Some(Role::Knight));
        assert_eq!(promotion_role(""), None);
    }

    #[test]
    fn the_line_on_the_board_stops_at_the_current_move() {
        let mut game = Game::default();
        let e4 = game.add_san(Game::ROOT, "e4").unwrap();
        let e5 = game.add_san(e4, "e5").unwrap();
        let c5 = game.add_san(e4, "c5").unwrap();
        game.add_san(e5, "Nf3").unwrap();
        let (line, plies) = line_to(&game, c5);
        assert_eq!(plies, 2);
        let end = line.line_end(Game::ROOT);
        assert_eq!(line.ply(end), 2);
        assert_eq!(move_text(&line, end).as_deref(), Some("1... c5"));
        assert_eq!(move_text(&line, Game::ROOT), None);
    }

    #[test]
    fn material_counts_pieces_by_colour() {
        let square = |piece: &str| SquareData {
            piece: piece.into(),
            ..Default::default()
        };
        let squares = [
            square("wQ"),
            square("bN"),
            square("bP"),
            square(""),
            square("wK"),
        ];
        assert_eq!(material_balance(&squares), 5);
    }

    #[test]
    fn every_piece_code_has_an_image() {
        let pieces = concat!(env!("CARGO_MANIFEST_DIR"), "/ui/pieces");
        for colour in ['w', 'b'] {
            for letter in ['K', 'Q', 'R', 'B', 'N', 'P'] {
                let path = format!("{pieces}/{colour}{letter}.svg");
                assert!(std::path::Path::new(&path).exists(), "missing {path}");
            }
        }
    }
}

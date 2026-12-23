// SPDX-License-Identifier: GPL-3.0-or-later
// Chal: an open-source chess database and analysis app. See LICENSE.

// Release builds are GUI apps on Windows, so no console window opens beside
// Chal. Debug builds keep the console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod analysis;
mod arrows;
mod board_state;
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
mod pieces;
mod players;
mod remove_games;
mod reports;
mod review;
mod settings;
mod settings_page;
mod side_lines;
mod sounds;
mod sync;

use std::cell::RefCell;
use std::rc::Rc;

use chal_core::{Color, Game, NodeId, Role};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use board_state::BoardState;

// Code generated from ui/*.slint. Lints are relaxed for generated code only.
mod ui {
    #![allow(clippy::unwrap_used)]
    slint::include_modules!();
}

use ui::{MainWindow, MoveLine, MoveToken, PieceSprite, SquareData};

thread_local! {
    // The board lives on the UI thread. Worker threads reach it through
    // `slint::invoke_from_event_loop`, which runs their closures here.
    static STATE: RefCell<BoardState> = RefCell::new(BoardState::default());
    // The board's piece sprites; kept so each piece keeps its identity and
    // can slide. Shared with the window's `pieces` property.
    static SPRITES: Rc<VecModel<PieceSprite>> = Rc::new(VecModel::default());
    // False for the next redraw after a drag: the piece is already there.
    static ANIMATE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static SETTLE: slint::Timer = slint::Timer::default();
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
            side_lines::save(window, state.game());
        }
        refresh(window, &state);
        state.fen()
    });
    analysis::position_changed(window, &fen);
    openings::position_changed(window);
}

fn main() -> Result<(), slint::PlatformError> {
    let window = MainWindow::new()?;
    window.set_pieces(SPRITES.with(|sprites| ModelRc::from(Rc::clone(sprites))));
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
            review::cancel(&window);
            review::forget_source();
            update_board(&window, BoardState::reset);
            players::show(&window, &Game::default());
            window.set_selected_game(0);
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
    window.on_save_to_my_games(move || {
        if let Some(window) = weak.upgrade() {
            side_lines::save_to_my_games(&window);
        }
    });
    let weak = window.as_weak();
    window.on_export_board(move || {
        if let Some(window) = weak.upgrade() {
            export_games::ask_board(&window);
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
    window.on_game_chosen(move |number| {
        let Some(window) = weak.upgrade() else {
            return;
        };
        if window.get_list_source() != "file" {
            db_list::load_game(&window, i64::from(number));
        } else if let Ok(number) = usize::try_from(number) {
            game_list::load_game(&window, number);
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
    window.on_select_games(move |selecting| {
        if let Some(window) = weak.upgrade() {
            remove_games::set_selecting(&window, selecting);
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
    window.on_settings_opened(move || {
        if let Some(window) = weak.upgrade() {
            sync::show_accounts(&window);
        }
    });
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
    window.on_open_error_report(move || {
        if let Some(window) = weak.upgrade() {
            reports::open(&window);
        }
    });
    let weak = window.as_weak();
    window.on_opening_chosen(move |index| {
        if let Some(window) = weak.upgrade() {
            openings::row_clicked(&window, index);
        }
    });
    let weak = window.as_weak();
    window.on_position_toggled(move || {
        if let Some(window) = weak.upgrade() {
            db_list::position_toggled(&window);
        }
    });
    let weak = window.as_weak();
    window.on_filter_changed(move || {
        if let Some(window) = weak.upgrade() {
            db_list::refresh(&window);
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
    engine_setup::detect_at_startup(&window);
    databases::open_defaults(&window);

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

fn toggle_analysis(window: &MainWindow) {
    if analysis::is_running() {
        analysis::stop(window);
        return;
    }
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
    review::cancel(window);
    review::forget_source();
    players::show(window, &game);
    update_board(window, |state| *state = BoardState::with_plies(game, plies));
}

/// The Zobrist hash of the position on the board.
pub fn current_zobrist() -> u64 {
    STATE.with(|state| state.borrow().position().zobrist())
}

/// Whose move it is on the board.
pub fn current_side() -> Color {
    STATE.with(|state| state.borrow().position().side_to_move())
}

/// A copy of the game on the board for background work, without the moves
/// the user added after its end.
pub fn played_game() -> Game {
    STATE.with(|state| state.borrow().played_game())
}

/// The game on the board as it was played, the same with every added move,
/// and how many main-line moves were played.
pub fn games_on_board() -> (Game, Game, usize) {
    STATE.with(|state| {
        let state = state.borrow();
        (
            state.played_game(),
            state.game().clone(),
            state.played_plies(),
        )
    })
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
    let squares: Vec<SquareData> = state
        .squares()
        .into_iter()
        .map(|sq| SquareData {
            piece: sq.piece.into(),
            in_check: sq.in_check,
            movable: sq.movable,
            selected: sq.selected,
            target: sq.target,
            last_move: sq.last_move,
            last_move_to: sq.last_move_to,
        })
        .collect();
    update_sprites(&squares);
    window.set_material(material_balance(&squares));
    window.set_squares(ModelRc::from(Rc::new(VecModel::from(squares))));
    window.set_status(state.status().into());
    window.set_white_to_move(state.position().side_to_move() == Color::White);
    let colour = match state.promotion_pending() {
        Some(Color::White) => "w",
        Some(Color::Black) => "b",
        None => "",
    };
    window.set_promotion_colour(colour.into());
    show_move_lines(window, state);
    let (move_label, text) = explanation(state);
    window.set_explanation_move(move_label.into());
    window.set_explanation(text.into());
    review::show(window, state.current());
    side_lines::show(window, state);
}

/// ("12. Nf3", "Develops the knight to f3.") for the current move.
fn explanation(state: &BoardState) -> (String, String) {
    let game = state.game();
    let node = game.node(state.current());
    let (Some(played), Some(parent)) = (&node.played, node.parent) else {
        return (String::new(), String::new());
    };
    let reviewed = review::explanation(state.current());
    let Some(text) = reviewed.or_else(|| chal_analysis::explain_node(game, state.current())) else {
        return (String::new(), String::new());
    };
    let before = &game.node(parent).position;
    let dots = match before.side_to_move() {
        Color::White => ".",
        Color::Black => "...",
    };
    (
        format!("{}{dots} {}", before.fullmove_number(), played.san),
        text,
    )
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

/// Moves the piece sprites to the new position, sliding moved pieces.
fn update_sprites(squares: &[SquareData]) {
    use slint::Model;

    let board: Vec<String> = squares.iter().map(|sq| sq.piece.to_string()).collect();
    let animate = ANIMATE.with(|animate| animate.replace(true));
    SPRITES.with(|model| {
        let old: Vec<pieces::Sprite> = model.iter().map(from_ui_sprite).collect();
        let new = pieces::place(&old, &board, animate);
        for (slot, sprite) in new.iter().enumerate() {
            let sprite = to_ui_sprite(sprite);
            if slot < model.row_count() {
                if model.row_data(slot).as_ref() != Some(&sprite) {
                    model.set_row_data(slot, sprite);
                }
            } else {
                model.push(sprite);
            }
        }
    });
    // Once the slide is over, clear the flags so that flipping the board
    // later does not slide those pieces again.
    SETTLE.with(|timer| {
        timer.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_millis(250),
            || {
                SPRITES.with(|model| {
                    for slot in 0..model.row_count() {
                        if let Some(mut sprite) = model.row_data(slot)
                            && sprite.moving
                        {
                            sprite.moving = false;
                            model.set_row_data(slot, sprite);
                        }
                    }
                });
            },
        );
    });
}

fn from_ui_sprite(sprite: PieceSprite) -> pieces::Sprite {
    pieces::Sprite {
        code: sprite.code.into(),
        square: usize::try_from(sprite.square).unwrap_or_default(),
        visible: sprite.visible,
        moving: sprite.moving,
    }
}

fn to_ui_sprite(sprite: &pieces::Sprite) -> PieceSprite {
    PieceSprite {
        code: sprite.code.as_str().into(),
        square: i32::try_from(sprite.square).unwrap_or_default(),
        visible: sprite.visible,
        moving: sprite.moving,
    }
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
        .position(|(_, _, tokens)| tokens.iter().any(|token| token.current));
    MOVE_LINES.with(|model| {
        LINE_TOKENS.with(|line_tokens| {
            let mut line_tokens = line_tokens.borrow_mut();
            for (row, (indent, comment, tokens)) in lines.into_iter().enumerate() {
                let same_shape = model.row_data(row).is_some_and(|old| {
                    old.indent == indent
                        && old.comment == comment
                        && line_tokens
                            .get(row)
                            .is_some_and(|old| old.row_count() == tokens.len())
                });
                if same_shape {
                    let old = &line_tokens[row];
                    for (index, token) in tokens.into_iter().enumerate() {
                        if old.row_data(index).as_ref() != Some(&token) {
                            old.set_row_data(index, token);
                        }
                    }
                    continue;
                }
                let new_tokens = Rc::new(VecModel::from(tokens));
                let line = MoveLine {
                    indent,
                    tokens: ModelRc::from(Rc::clone(&new_tokens)),
                    comment,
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

/// The game's move list rows: indent, comment and the row's tokens.
fn move_lines(state: &BoardState) -> Vec<(i32, SharedString, Vec<MoveToken>)> {
    let current = state.current();
    move_list::lines(state.game())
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
            (
                i32::try_from(line.indent).unwrap_or(0),
                line.comment.into(),
                tokens,
            )
        })
        .collect()
}

/// Main-line rows are shown as columns (number, White, Black), so a row
/// that starts with Black's move gets "N." and an empty White cell.
fn column_main_line(mut line: move_list::Line) -> move_list::Line {
    if line.indent > 0 || !line.comment.is_empty() {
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

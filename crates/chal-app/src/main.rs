// SPDX-License-Identifier: GPL-3.0-or-later
// Chal: an open-source chess database and analysis app. See LICENSE.

mod board_state;
mod game_list;

use std::cell::RefCell;
use std::rc::Rc;

use chal_core::{Color, Role};
use slint::{ComponentHandle, ModelRc, VecModel};

use board_state::BoardState;

// Code generated from ui/*.slint. Lints are relaxed for generated code only.
mod ui {
    #![allow(clippy::unwrap_used)]
    slint::include_modules!();
}

use ui::{MainWindow, SquareData};

fn main() -> Result<(), slint::PlatformError> {
    let window = MainWindow::new()?;
    let state = Rc::new(RefCell::new(BoardState::default()));
    refresh(&window, &state.borrow());

    connect(
        &window,
        &state,
        |state, index: i32| {
            if let Ok(index) = usize::try_from(index) {
                state.press(index);
            }
        },
        MainWindow::on_square_pressed,
    );
    connect(
        &window,
        &state,
        |state, index: i32| {
            state.release(usize::try_from(index).ok());
        },
        MainWindow::on_square_released,
    );
    connect(
        &window,
        &state,
        |state, letter: slint::SharedString| {
            state.promote(promotion_role(&letter));
        },
        MainWindow::on_promotion_chosen,
    );
    connect(
        &window,
        &state,
        |state, ()| state.reset(),
        |w, f| {
            w.on_reset(move || f(()));
        },
    );

    let weak = window.as_weak();
    window.on_open_pgn(move || {
        if let Some(window) = weak.upgrade() {
            game_list::choose_and_open(&window);
        }
    });
    // `chal some.pgn` opens that file straight away.
    if let Some(path) = std::env::args_os().nth(1) {
        game_list::open(&window, path.into());
    }

    window.run()
}

/// Wires a UI callback to a `BoardState` update followed by a redraw.
fn connect<A: 'static>(
    window: &MainWindow,
    state: &Rc<RefCell<BoardState>>,
    update: impl Fn(&mut BoardState, A) + 'static,
    register: impl FnOnce(&MainWindow, Box<dyn Fn(A)>),
) {
    let weak = window.as_weak();
    let state = Rc::clone(state);
    register(
        window,
        Box::new(move |arg| {
            update(&mut state.borrow_mut(), arg);
            if let Some(window) = weak.upgrade() {
                refresh(&window, &state.borrow());
            }
        }),
    );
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
        })
        .collect();
    window.set_squares(ModelRc::from(Rc::new(VecModel::from(squares))));
    window.set_status(state.status().into());
    let colour = match state.promotion_pending() {
        Some(Color::White) => "w",
        Some(Color::Black) => "b",
        None => "",
    };
    window.set_promotion_colour(colour.into());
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

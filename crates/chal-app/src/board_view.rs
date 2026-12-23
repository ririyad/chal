// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns a [`BoardState`] into what a board component draws. The Game and
//! Openings pages and the small preview boards all use it.

use std::rc::Rc;
use std::time::Duration;

use slint::{Model, ModelRc, Timer, TimerMode, VecModel};

use crate::board_state::BoardState;
use crate::pieces;
use crate::ui::{PieceSprite, SquareData};

/// A little longer than the slide in `board.slint`.
const SETTLE: Duration = Duration::from_millis(250);

pub fn squares(state: &BoardState) -> Vec<SquareData> {
    state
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
        .collect()
}

/// "w" or "b" while a pawn waits for its promotion piece, or "".
pub fn promotion_colour(state: &BoardState) -> &'static str {
    match state.promotion_pending() {
        Some(chal_core::Color::White) => "w",
        Some(chal_core::Color::Black) => "b",
        None => "",
    }
}

/// One board's pieces. They are kept, so that each piece keeps its identity
/// and can slide to its next square.
#[derive(Default)]
pub struct PieceLayer {
    sprites: Rc<VecModel<PieceSprite>>,
    settle: Timer,
}

impl PieceLayer {
    /// The pieces for the board's `pieces` property; the same model for as
    /// long as the layer lives.
    pub fn model(&self) -> ModelRc<PieceSprite> {
        ModelRc::from(Rc::clone(&self.sprites))
    }

    /// Moves the pieces to the new position, sliding them if `animate`.
    pub fn show(&self, squares: &[SquareData], animate: bool) {
        let board: Vec<String> = squares.iter().map(|sq| sq.piece.to_string()).collect();
        let old: Vec<pieces::Sprite> = self.sprites.iter().map(from_ui).collect();
        for (slot, sprite) in pieces::place(&old, &board, animate).iter().enumerate() {
            let sprite = to_ui(sprite);
            if slot < self.sprites.row_count() {
                if self.sprites.row_data(slot).as_ref() != Some(&sprite) {
                    self.sprites.set_row_data(slot, sprite);
                }
            } else {
                self.sprites.push(sprite);
            }
        }
        // Once the slide is over, clear the flags so that flipping the board
        // later does not slide those pieces again.
        let sprites = Rc::clone(&self.sprites);
        self.settle
            .start(TimerMode::SingleShot, SETTLE, move || stop(&sprites));
    }
}

fn stop(sprites: &VecModel<PieceSprite>) {
    for slot in 0..sprites.row_count() {
        if let Some(mut sprite) = sprites.row_data(slot)
            && sprite.moving
        {
            sprite.moving = false;
            sprites.set_row_data(slot, sprite);
        }
    }
}

fn from_ui(sprite: PieceSprite) -> pieces::Sprite {
    pieces::Sprite {
        code: sprite.code.into(),
        square: usize::try_from(sprite.square).unwrap_or_default(),
        visible: sprite.visible,
        moving: sprite.moving,
    }
}

fn to_ui(sprite: &pieces::Sprite) -> PieceSprite {
    PieceSprite {
        code: sprite.code.as_str().into(),
        square: i32::try_from(sprite.square).unwrap_or_default(),
        visible: sprite.visible,
        moving: sprite.moving,
    }
}

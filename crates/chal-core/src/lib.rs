// SPDX-License-Identifier: GPL-3.0-or-later
//! Chess domain types for Chal, built on [`shakmaty`].
//!
//! The UI never sees shakmaty types directly: it gets plain view models such
//! as [`BoardView`], so that the app crate holds no chess logic.

mod board_view;
mod game;
mod position;

pub use board_view::{BoardView, PieceView, SquareView, display_index, square_at};
pub use game::{Eval, Game, MoveNode, NodeId, RemovedLine};
pub use position::{MoveError, MoveInput, PlayedMove, Position, PositionError};
pub use shakmaty::{Color, Role, Square};

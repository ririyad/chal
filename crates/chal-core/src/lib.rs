// SPDX-License-Identifier: GPL-3.0-or-later
//! Chess domain types for Chal, built on [`shakmaty`].
//!
//! The UI never sees shakmaty types directly: it gets plain view models such
//! as [`BoardView`], so that the app crate holds no chess logic.

mod board_view;
mod position;

pub use board_view::{BoardView, PieceView, SquareView};
pub use position::{Position, PositionError};
pub use shakmaty::{Color, Role};

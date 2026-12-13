// SPDX-License-Identifier: GPL-3.0-or-later
// Chal: an open-source chess database and analysis app. See LICENSE.

use std::rc::Rc;

use chal_core::{BoardView, Color, PieceView, Position, Role};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

// Code generated from ui/*.slint. Lints are relaxed for generated code only.
mod ui {
    #![allow(clippy::unwrap_used)]
    slint::include_modules!();
}

use ui::MainWindow;

fn main() -> Result<(), slint::PlatformError> {
    let window = MainWindow::new()?;

    let view = BoardView::new(&Position::start());
    let squares: Vec<SharedString> = view
        .squares
        .iter()
        .map(|square| square.piece.map(piece_glyph).unwrap_or_default().into())
        .collect();
    window.set_pieces(ModelRc::from(Rc::new(VecModel::from(squares))));

    window.run()
}

/// Unicode glyph for a piece. U+FE0E asks for text, not emoji, presentation
/// (the black pawn otherwise renders as an emoji on some systems). The SVG
/// piece set replaces this in M1.2.
fn piece_glyph(piece: PieceView) -> String {
    let glyph = match (piece.color, piece.role) {
        (Color::White, Role::King) => '♔',
        (Color::White, Role::Queen) => '♕',
        (Color::White, Role::Rook) => '♖',
        (Color::White, Role::Bishop) => '♗',
        (Color::White, Role::Knight) => '♘',
        (Color::White, Role::Pawn) => '♙',
        (Color::Black, Role::King) => '♚',
        (Color::Black, Role::Queen) => '♛',
        (Color::Black, Role::Rook) => '♜',
        (Color::Black, Role::Bishop) => '♝',
        (Color::Black, Role::Knight) => '♞',
        (Color::Black, Role::Pawn) => '♟',
    };
    format!("{glyph}\u{FE0E}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_position_shows_32_glyphs() {
        let view = BoardView::new(&Position::start());
        let glyphs: Vec<String> = view
            .squares
            .iter()
            .filter_map(|sq| sq.piece.map(piece_glyph))
            .collect();
        assert_eq!(glyphs.len(), 32);
        assert!(glyphs[0].starts_with('♜')); // a8
        assert!(glyphs[31].starts_with('♖')); // h1
    }
}

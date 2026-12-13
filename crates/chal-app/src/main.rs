// SPDX-License-Identifier: GPL-3.0-or-later
// Chal: an open-source chess database and analysis app. See LICENSE.

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

// Code generated from ui/*.slint. Lints are relaxed for generated code only.
mod ui {
    #![allow(clippy::unwrap_used)]
    slint::include_modules!();
}

use ui::MainWindow;

/// Standard starting position, piece placement field only.
const START_PLACEMENT: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR";

fn main() -> Result<(), slint::PlatformError> {
    let window = MainWindow::new()?;

    let squares: Vec<SharedString> = placement_to_squares(START_PLACEMENT)
        .into_iter()
        .map(|square| square.map(piece_glyph).unwrap_or_default().into())
        .collect();
    window.set_pieces(ModelRc::from(Rc::new(VecModel::from(squares))));

    window.run()
}

/// Expands a FEN piece-placement field into 64 squares, a8 first and h1 last.
///
/// This is a throwaway helper for the starter window. Real position handling
/// moves to `chal-core` (on top of `shakmaty`) in milestone M1.
fn placement_to_squares(placement: &str) -> Vec<Option<char>> {
    let mut squares = Vec::with_capacity(64);
    for c in placement.chars() {
        match c {
            '/' => {}
            '1'..='8' => {
                let empty = c.to_digit(10).unwrap_or(0) as usize;
                squares.extend(std::iter::repeat_n(None, empty));
            }
            piece => squares.push(Some(piece)),
        }
    }
    squares.resize(64, None);
    squares
}

/// Unicode glyph for a FEN piece letter. U+FE0E asks for text, not emoji,
/// presentation (the black pawn otherwise renders as an emoji on some systems).
fn piece_glyph(piece: char) -> String {
    let glyph = match piece {
        'K' => '♔',
        'Q' => '♕',
        'R' => '♖',
        'B' => '♗',
        'N' => '♘',
        'P' => '♙',
        'k' => '♚',
        'q' => '♛',
        'r' => '♜',
        'b' => '♝',
        'n' => '♞',
        'p' => '♟',
        _ => return String::new(),
    };
    format!("{glyph}\u{FE0E}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_position_has_64_squares_and_32_pieces() {
        let squares = placement_to_squares(START_PLACEMENT);
        assert_eq!(squares.len(), 64);
        assert_eq!(squares.iter().flatten().count(), 32);
        assert_eq!(squares[0], Some('r')); // a8
        assert_eq!(squares[4], Some('k')); // e8
        assert_eq!(squares[60], Some('K')); // e1
        assert_eq!(squares[63], Some('R')); // h1
    }

    #[test]
    fn unknown_letters_have_no_glyph() {
        assert!(piece_glyph('x').is_empty());
        assert!(piece_glyph('K').starts_with('♔'));
    }
}

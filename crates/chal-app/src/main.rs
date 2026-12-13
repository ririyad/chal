// SPDX-License-Identifier: GPL-3.0-or-later
// Chal: an open-source chess database and analysis app. See LICENSE.

use std::rc::Rc;

use chal_core::{BoardView, Color, PieceView, Position};
use slint::{ComponentHandle, ModelRc, VecModel};

// Code generated from ui/*.slint. Lints are relaxed for generated code only.
mod ui {
    #![allow(clippy::unwrap_used)]
    slint::include_modules!();
}

use ui::{MainWindow, SquareData};

fn main() -> Result<(), slint::PlatformError> {
    let window = MainWindow::new()?;
    let squares = square_data(&BoardView::new(&Position::start()));
    window.set_squares(ModelRc::from(Rc::new(VecModel::from(squares))));
    window.run()
}

fn square_data(view: &BoardView) -> Vec<SquareData> {
    view.squares
        .iter()
        .map(|square| SquareData {
            piece: square.piece.map(piece_code).unwrap_or_default().into(),
            in_check: square.in_check,
        })
        .collect()
}

/// The piece's image name in `ui/pieces`, such as `wK` or `bp` -> `bP`.
fn piece_code(piece: PieceView) -> String {
    let colour = match piece.color {
        Color::White => 'w',
        Color::Black => 'b',
    };
    format!("{colour}{}", piece.role.upper_char())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_position_maps_to_piece_codes() {
        let data = square_data(&BoardView::new(&Position::start()));
        assert_eq!(data.len(), 64);
        assert_eq!(data[0].piece, "bR"); // a8
        assert_eq!(data[4].piece, "bK"); // e8
        assert_eq!(data[60].piece, "wK"); // e1
        assert_eq!(data[32].piece, ""); // a4
        assert!(data.iter().all(|sq| !sq.in_check));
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

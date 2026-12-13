// SPDX-License-Identifier: GPL-3.0-or-later

use shakmaty::{File, Position as _, Rank, Square};

use crate::{Color, Position, Role};

/// A piece as the board shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PieceView {
    pub color: Color,
    pub role: Role,
}

impl PieceView {
    /// The FEN letter: upper case for white, lower case for black.
    pub fn fen_char(self) -> char {
        self.role.of(self.color).char()
    }
}

/// One square of the board view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SquareView {
    /// Square name such as `e4`.
    pub name: &'static str,
    pub piece: Option<PieceView>,
    /// True for the king of the side to move when it is in check.
    pub in_check: bool,
}

/// The 64 squares of a position in display order: a8 first, h1 last, so
/// index `rank_from_top * 8 + file` from White's side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardView {
    pub squares: Vec<SquareView>,
    pub side_to_move: Color,
}

impl BoardView {
    pub fn new(position: &Position) -> Self {
        let chess = position.inner();
        let board = chess.board();
        let checked_king = chess
            .checkers()
            .any()
            .then(|| board.king_of(chess.turn()))
            .flatten();
        let squares = display_order()
            .map(|square| SquareView {
                name: SQUARE_NAMES[usize::from(square)],
                piece: board.piece_at(square).map(|piece| PieceView {
                    color: piece.color,
                    role: piece.role,
                }),
                in_check: checked_king == Some(square),
            })
            .collect();
        Self {
            squares,
            side_to_move: chess.turn(),
        }
    }
}

/// The square at a [`BoardView`] index (0 is a8, 63 is h1).
pub fn square_at(index: usize) -> Option<Square> {
    let index = u32::try_from(index).ok().filter(|&i| i < 64)?;
    let file = File::new(index % 8);
    let rank = Rank::new(7 - index / 8);
    Some(Square::from_coords(file, rank))
}

/// The [`BoardView`] index of a square: the inverse of [`square_at`].
pub fn display_index(square: Square) -> usize {
    let file = usize::from(square.file());
    let rank = usize::from(square.rank());
    (7 - rank) * 8 + file
}

fn display_order() -> impl Iterator<Item = Square> {
    (0..64).filter_map(square_at)
}

/// Names in shakmaty's square order (a1, b1, ... h8), kept static so the
/// view model can hand out `&'static str`.
const SQUARE_NAMES: [&str; 64] = [
    "a1", "b1", "c1", "d1", "e1", "f1", "g1", "h1", "a2", "b2", "c2", "d2", "e2", "f2", "g2", "h2",
    "a3", "b3", "c3", "d3", "e3", "f3", "g3", "h3", "a4", "b4", "c4", "d4", "e4", "f4", "g4", "h4",
    "a5", "b5", "c5", "d5", "e5", "f5", "g5", "h5", "a6", "b6", "c6", "d6", "e6", "f6", "g6", "h6",
    "a7", "b7", "c7", "d7", "e7", "f7", "g7", "h7", "a8", "b8", "c8", "d8", "e8", "f8", "g8", "h8",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn fen_chars(view: &BoardView) -> String {
        view.squares
            .iter()
            .map(|sq| sq.piece.map_or('.', PieceView::fen_char))
            .collect()
    }

    #[test]
    fn start_position_in_display_order() {
        let view = BoardView::new(&Position::start());
        assert_eq!(view.squares.len(), 64);
        assert_eq!(view.squares[0].name, "a8");
        assert_eq!(view.squares[63].name, "h1");
        assert_eq!(view.squares[36].name, "e4");
        assert_eq!(
            fen_chars(&view),
            format!("rnbqkbnrpppppppp{}PPPPPPPPRNBQKBNR", ".".repeat(32))
        );
        assert_eq!(view.side_to_move, Color::White);
        assert!(view.squares.iter().all(|sq| !sq.in_check));
    }

    #[test]
    fn square_names_match_shakmaty() {
        for square in Square::ALL {
            assert_eq!(SQUARE_NAMES[usize::from(square)], square.to_string());
        }
    }

    #[test]
    fn display_index_and_square_at_are_inverse() {
        assert_eq!(square_at(0), Some(Square::A8));
        assert_eq!(square_at(63), Some(Square::H1));
        assert_eq!(square_at(64), None);
        for index in 0..64 {
            assert_eq!(display_index(square_at(index).unwrap()), index);
        }
    }

    #[test]
    fn marks_the_checked_king() {
        let pos = Position::from_fen("4k3/4Q3/8/8/8/8/8/4K3 b - - 0 1").unwrap();
        let view = BoardView::new(&pos);
        let checked: Vec<_> = view.squares.iter().filter(|sq| sq.in_check).collect();
        assert_eq!(checked.len(), 1);
        assert_eq!(checked[0].name, "e8");
    }
}

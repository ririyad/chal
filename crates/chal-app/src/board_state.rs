// SPDX-License-Identifier: GPL-3.0-or-later
//! What the user is doing on the board: the selected piece, a move waiting
//! for a promotion choice, and the last move played. Chess rules come from
//! `chal-core`; this module only tracks clicks and drags.

use chal_core::{BoardView, Color, MoveInput, Position, Role, Square, square_at};

/// One square as the UI draws it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SquareState {
    /// Image name such as `wK`; empty for no piece.
    pub piece: String,
    pub in_check: bool,
    /// A piece of the side to move, which may be picked up.
    pub movable: bool,
    pub selected: bool,
    /// A legal destination of the selected piece.
    pub target: bool,
    pub last_move: bool,
}

#[derive(Debug, Default)]
pub struct BoardState {
    position: Position,
    selected: Option<Square>,
    /// The press that started this click landed on the already selected
    /// square, so releasing there deselects it.
    pressed_selected: bool,
    pending_promotion: Option<(Square, Square)>,
    last_move: Option<(Square, Square)>,
}

impl BoardState {
    /// The user pressed on the square at a `BoardView` index.
    pub fn press(&mut self, index: usize) {
        let Some(square) = square_at(index) else {
            return;
        };
        if self.pending_promotion.is_some() {
            return;
        }
        self.pressed_selected = self.selected == Some(square);
        if let Some(from) = self.selected
            && self.position.legal_targets(from).contains(&square)
        {
            self.try_move(from, square);
        } else if self.is_movable(square) {
            self.selected = Some(square);
        } else {
            self.selected = None;
        }
    }

    /// The user released the pointer over a `BoardView` index, or off the
    /// board (`None`). A release on another square finishes a drag.
    pub fn release(&mut self, index: Option<usize>) {
        let (Some(from), Some(square)) = (self.selected, index.and_then(square_at)) else {
            return;
        };
        if square == from {
            if self.pressed_selected {
                self.selected = None;
            }
        } else if self.position.legal_targets(from).contains(&square) {
            self.try_move(from, square);
        }
    }

    /// The user picked a promotion piece, or cancelled with `None`.
    pub fn promote(&mut self, role: Option<Role>) {
        let Some((from, to)) = self.pending_promotion.take() else {
            return;
        };
        if let Some(role) = role {
            self.play(from, to, Some(role));
        }
        self.selected = None;
    }

    /// The colour of the pawn waiting for a promotion choice, if any.
    pub fn promotion_pending(&self) -> Option<Color> {
        self.pending_promotion.map(|_| self.position.side_to_move())
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// A one-line status such as "White to move" or "Checkmate".
    pub fn status(&self) -> String {
        let side = match self.position.side_to_move() {
            Color::White => "White",
            Color::Black => "Black",
        };
        if self.position.is_checkmate() {
            format!("Checkmate. {side} is mated.")
        } else if self.position.is_stalemate() {
            "Stalemate.".to_owned()
        } else if self.position.is_check() {
            format!("{side} to move, in check.")
        } else {
            format!("{side} to move.")
        }
    }

    /// The 64 squares in `BoardView` order.
    pub fn squares(&self) -> Vec<SquareState> {
        let targets = self
            .selected
            .map(|from| self.position.legal_targets(from))
            .unwrap_or_default();
        BoardView::new(&self.position)
            .squares
            .iter()
            .enumerate()
            .map(|(index, view)| {
                let square = square_at(index);
                SquareState {
                    piece: view.piece.map(piece_code).unwrap_or_default(),
                    in_check: view.in_check,
                    movable: square.is_some_and(|sq| self.is_movable(sq)),
                    selected: square.is_some() && square == self.selected,
                    target: square.is_some_and(|sq| targets.contains(&sq)),
                    last_move: self
                        .last_move
                        .is_some_and(|(from, to)| Some(from) == square || Some(to) == square),
                }
            })
            .collect()
    }

    fn is_movable(&self, square: Square) -> bool {
        !self.position.legal_targets(square).is_empty()
    }

    fn try_move(&mut self, from: Square, to: Square) {
        if self.position.needs_promotion(from, to) {
            self.pending_promotion = Some((from, to));
        } else {
            self.play(from, to, None);
            self.selected = None;
        }
    }

    fn play(&mut self, from: Square, to: Square, promotion: Option<Role>) {
        let input = MoveInput {
            from,
            to,
            promotion,
        };
        // try_move only offers legal targets, so a failure here means the
        // position changed underneath us; ignoring the input is the safe answer.
        if let Ok(next) = self.position.play(input) {
            self.position = next;
            self.last_move = Some((from, to));
        }
    }
}

/// The piece's image name in `ui/pieces`, such as `wK` or `bP`.
fn piece_code(piece: chal_core::PieceView) -> String {
    let colour = match piece.color {
        Color::White => 'w',
        Color::Black => 'b',
    };
    format!("{colour}{}", piece.role.upper_char())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chal_core::display_index;

    fn idx(square: Square) -> usize {
        display_index(square)
    }

    fn piece_on(state: &BoardState, square: Square) -> String {
        state.squares()[idx(square)].piece.clone()
    }

    fn from_fen(fen: &str) -> BoardState {
        BoardState {
            position: Position::from_fen(fen).unwrap(),
            ..BoardState::default()
        }
    }

    #[test]
    fn start_position_maps_to_piece_codes() {
        let squares = BoardState::default().squares();
        assert_eq!(squares.len(), 64);
        assert_eq!(squares[0].piece, "bR"); // a8
        assert_eq!(squares[4].piece, "bK"); // e8
        assert_eq!(squares[60].piece, "wK"); // e1
        assert_eq!(squares[32].piece, ""); // a4
        assert!(squares[idx(Square::G1)].movable);
        assert!(!squares[idx(Square::E1)].movable); // the king is boxed in
        assert!(!squares[idx(Square::G8)].movable); // not Black's turn
    }

    #[test]
    fn click_then_click_moves() {
        let mut state = BoardState::default();
        state.press(idx(Square::G1));
        state.release(Some(idx(Square::G1)));
        let squares = state.squares();
        assert!(squares[idx(Square::G1)].selected);
        assert!(squares[idx(Square::F3)].target);
        assert!(!squares[idx(Square::G3)].target);

        state.press(idx(Square::F3));
        assert_eq!(piece_on(&state, Square::F3), "wN");
        let squares = state.squares();
        assert!(squares[idx(Square::G1)].last_move && squares[idx(Square::F3)].last_move);
        assert!(squares.iter().all(|sq| !sq.selected && !sq.target));
        assert_eq!(state.status(), "Black to move.");
    }

    #[test]
    fn drag_moves_and_illegal_drop_keeps_position() {
        let mut state = BoardState::default();
        state.press(idx(Square::E2));
        state.release(Some(idx(Square::E5)));
        assert_eq!(piece_on(&state, Square::E2), "wP");
        state.press(idx(Square::E2));
        state.release(Some(idx(Square::E4)));
        assert_eq!(piece_on(&state, Square::E4), "wP");
        assert_eq!(piece_on(&state, Square::E2), "");
    }

    #[test]
    fn clicking_the_selected_piece_again_deselects() {
        let mut state = BoardState::default();
        state.press(idx(Square::E2));
        state.release(Some(idx(Square::E2)));
        state.press(idx(Square::E2));
        state.release(Some(idx(Square::E2)));
        assert!(state.squares().iter().all(|sq| !sq.selected));
    }

    #[test]
    fn clicking_an_empty_square_deselects() {
        let mut state = BoardState::default();
        state.press(idx(Square::E2));
        state.press(idx(Square::A5));
        assert!(state.squares().iter().all(|sq| !sq.selected));
    }

    #[test]
    fn promotion_waits_for_a_choice() {
        let mut state = from_fen("7k/P7/8/8/8/8/8/K7 w - - 0 1");
        state.press(idx(Square::A7));
        state.release(Some(idx(Square::A8)));
        assert_eq!(state.promotion_pending(), Some(Color::White));
        assert_eq!(piece_on(&state, Square::A7), "wP");

        state.promote(Some(Role::Knight));
        assert_eq!(state.promotion_pending(), None);
        assert_eq!(piece_on(&state, Square::A8), "wN");
    }

    #[test]
    fn cancelled_promotion_leaves_the_pawn() {
        let mut state = from_fen("7k/P7/8/8/8/8/8/K7 w - - 0 1");
        state.press(idx(Square::A7));
        state.press(idx(Square::A8));
        state.promote(None);
        assert_eq!(state.promotion_pending(), None);
        assert_eq!(piece_on(&state, Square::A7), "wP");
    }

    #[test]
    fn reports_checkmate() {
        let mut state = from_fen("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1");
        state.press(idx(Square::A1));
        state.press(idx(Square::A8));
        assert_eq!(state.status(), "Checkmate. Black is mated.");
        assert!(state.squares()[idx(Square::G8)].in_check);
    }
}

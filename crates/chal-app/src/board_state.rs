// SPDX-License-Identifier: GPL-3.0-or-later
//! What the user is doing on the board: the game being shown, the move the
//! board is at, the selected piece and a move waiting for a promotion choice.
//! Chess rules come from `chal-core`; this module only tracks clicks, drags
//! and stepping through the game.

use chal_core::{BoardView, Color, Game, MoveInput, NodeId, Position, Role, Square, square_at};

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
    /// The square the last move went to, where a review's badge goes.
    pub last_move_to: bool,
}

#[derive(Debug)]
pub struct BoardState {
    game: Game,
    /// The move the board shows the position after.
    current: NodeId,
    selected: Option<Square>,
    /// The press that started this click landed on the already selected
    /// square, so releasing there deselects it.
    pressed_selected: bool,
    pending_promotion: Option<(Square, Square)>,
}

impl Default for BoardState {
    fn default() -> Self {
        Self::with_game(Game::default())
    }
}

impl BoardState {
    pub fn with_game(game: Game) -> Self {
        Self {
            game,
            current: Game::ROOT,
            selected: None,
            pressed_selected: false,
            pending_promotion: None,
        }
    }

    pub fn game(&self) -> &Game {
        &self.game
    }

    /// For edits that keep the tree's shape, such as filling in evals.
    pub fn game_mut(&mut self) -> &mut Game {
        &mut self.game
    }

    pub fn current(&self) -> NodeId {
        self.current
    }

    /// Shows the position after `node`; ignores ids from another game.
    pub fn go_to(&mut self, node: NodeId) {
        if node.0 < self.game.len() {
            self.current = node;
            self.clear_selection();
        }
    }

    pub fn step_forward(&mut self) {
        if let Some(next) = self.game.next(self.current) {
            self.go_to(next);
        }
    }

    pub fn step_back(&mut self) {
        if let Some(previous) = self.game.previous(self.current) {
            self.go_to(previous);
        }
    }

    pub fn go_to_start(&mut self) {
        self.go_to(Game::ROOT);
    }

    pub fn go_to_end(&mut self) {
        self.go_to(self.game.line_end(self.current));
    }

    /// The move to make a sound for after the board went from `before` (a
    /// node whose position had `before_fen`) to the current node: the move
    /// taken back when stepping back, otherwise the move now shown. `None`
    /// when nothing moved or another game was loaded.
    pub fn moved_san(&self, before: NodeId, before_fen: &str) -> Option<&str> {
        if before == self.current
            || before.0 >= self.game.len()
            || self.game.node(before).position.fen() != before_fen
        {
            return None;
        }
        let mut back = before;
        let went_back = loop {
            match self.game.previous(back) {
                Some(parent) if parent == self.current => break true,
                Some(parent) => back = parent,
                None => break false,
            }
        };
        let voiced = if went_back { before } else { self.current };
        self.game
            .node(voiced)
            .played
            .as_ref()
            .map(|played| played.san.as_str())
    }

    /// FEN of the position on the board, for the engine.
    pub fn fen(&self) -> String {
        self.position().fen()
    }

    pub fn position(&self) -> &Position {
        &self.game.node(self.current).position
    }

    fn clear_selection(&mut self) {
        self.selected = None;
        self.pending_promotion = None;
    }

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
            && self.position().legal_targets(from).contains(&square)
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
        } else if self.position().legal_targets(from).contains(&square) {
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
        self.pending_promotion
            .map(|_| self.position().side_to_move())
    }

    /// Plays `san` from the current position, following the move if the
    /// game already has it. Does nothing if it is not legal here.
    pub fn play_san(&mut self, san: &str) {
        let existing = self
            .game
            .node(self.current)
            .children
            .iter()
            .copied()
            .find(|&child| {
                self.game
                    .node(child)
                    .played
                    .as_ref()
                    .map(|p| p.san.as_str())
                    == Some(san)
            });
        let node = existing.or_else(|| self.game.add_san(self.current, san).ok());
        if let Some(node) = node {
            self.current = node;
            self.clear_selection();
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The side to move's state for its player bar: "To move", "In check",
    /// "Checkmated" or "Stalemate".
    pub fn status(&self) -> &'static str {
        if self.position().is_checkmate() {
            "Checkmated"
        } else if self.position().is_stalemate() {
            "Stalemate"
        } else if self.position().is_check() {
            "In check"
        } else {
            "To move"
        }
    }

    /// The 64 squares in `BoardView` order.
    pub fn squares(&self) -> Vec<SquareState> {
        let targets = self
            .selected
            .map(|from| self.position().legal_targets(from))
            .unwrap_or_default();
        let last_move = self
            .game
            .node(self.current)
            .played
            .as_ref()
            .map(|played| (played.input.from, played.input.to));
        BoardView::new(self.position())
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
                    last_move: last_move
                        .is_some_and(|(from, to)| Some(from) == square || Some(to) == square),
                    last_move_to: last_move.is_some_and(|(_, to)| Some(to) == square),
                }
            })
            .collect()
    }

    fn is_movable(&self, square: Square) -> bool {
        !self.position().legal_targets(square).is_empty()
    }

    fn try_move(&mut self, from: Square, to: Square) {
        if self.position().needs_promotion(from, to) {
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
        if let Ok(node) = self.game.play(self.current, input) {
            self.current = node;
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
        BoardState::with_game(Game::new(Position::from_fen(fen).unwrap()))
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
        assert_eq!(state.status(), "To move");
    }

    #[test]
    fn only_the_destination_is_marked_as_last_move_to() {
        let mut game = Game::default();
        game.add_san(Game::ROOT, "Nf3").unwrap();
        let mut state = BoardState::with_game(game);
        state.step_forward();
        let squares = state.squares();
        assert!(squares[idx(Square::F3)].last_move_to);
        assert!(!squares[idx(Square::G1)].last_move_to);
    }

    #[test]
    fn sounds_follow_the_move_shown_or_taken_back() {
        let mut game = Game::default();
        let e4 = game.add_san(Game::ROOT, "e4").unwrap();
        let d5 = game.add_san(e4, "d5").unwrap();
        game.add_san(d5, "exd5").unwrap();
        let mut state = BoardState::with_game(game);

        let fen = state.fen();
        state.go_to_end();
        assert_eq!(state.moved_san(Game::ROOT, &fen), Some("exd5"));

        let (before, fen) = (state.current(), state.fen());
        state.step_back();
        assert_eq!(state.moved_san(before, &fen), Some("exd5"));

        let (before, fen) = (state.current(), state.fen());
        assert_eq!(state.moved_san(before, &fen), None);

        // A node id from a game that has since been replaced is silent.
        let other = state.fen();
        state.go_to_start();
        assert_eq!(state.moved_san(d5, "8/8/8/8/8/8/8/8 w - - 0 1"), None);
        assert_ne!(other, state.fen());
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
    fn moves_on_the_board_extend_the_game_and_step_back() {
        let mut state = BoardState::default();
        state.press(idx(Square::E2));
        state.press(idx(Square::E4));
        state.press(idx(Square::E7));
        state.press(idx(Square::E5));
        state.step_back();
        assert_eq!(piece_on(&state, Square::E5), "");
        assert_eq!(state.status(), "To move");
        // A different move here becomes a variation, not a replacement.
        state.press(idx(Square::C7));
        state.press(idx(Square::C5));
        let e4 = state.game().next(Game::ROOT).unwrap();
        assert_eq!(state.game().node(e4).children.len(), 2);
        state.go_to_start();
        assert_eq!(piece_on(&state, Square::E2), "wP");
        state.go_to_end();
        assert_eq!(piece_on(&state, Square::E5), "bP"); // main line end
        state.step_forward(); // already at the end
        assert_eq!(piece_on(&state, Square::E5), "bP");
    }

    #[test]
    fn stepping_clears_the_selection() {
        let mut state = BoardState::default();
        state.press(idx(Square::E2));
        state.press(idx(Square::E4));
        state.press(idx(Square::E7));
        state.step_back();
        assert!(state.squares().iter().all(|sq| !sq.selected));
    }

    #[test]
    fn reports_checkmate() {
        let mut state = from_fen("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1");
        state.press(idx(Square::A1));
        state.press(idx(Square::A8));
        assert_eq!(state.status(), "Checkmated");
        assert!(state.squares()[idx(Square::G8)].in_check);
    }
}

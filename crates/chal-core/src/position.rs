// SPDX-License-Identifier: GPL-3.0-or-later

use shakmaty::fen::Fen;
use shakmaty::uci::UciMove;
use shakmaty::{CastlingMode, Chess, EnPassantMode, Position as _, Role as ShakRole};
use thiserror::Error;

use crate::{Color, Role, Square};

/// A legal standard-chess position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Position {
    inner: Chess,
}

/// Why a FEN string could not become a [`Position`].
#[derive(Debug, Error)]
pub enum PositionError {
    #[error("invalid FEN: {0}")]
    Syntax(#[from] shakmaty::fen::ParseFenError),
    #[error("illegal position: {0}")]
    Illegal(String),
}

/// A move given by its squares, as a board UI produces it. Castling is the
/// king's two-square move (e1 to g1), as in UCI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoveInput {
    pub from: Square,
    pub to: Square,
    pub promotion: Option<Role>,
}

/// Why a [`MoveInput`] could not be played.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MoveError {
    #[error("{0} is not a legal move here")]
    Illegal(String),
}

impl Position {
    /// The standard starting position.
    pub fn start() -> Self {
        Self::default()
    }

    /// Parses a full FEN string (standard chess, not Chess960).
    pub fn from_fen(fen: &str) -> Result<Self, PositionError> {
        let fen: Fen = fen.parse()?;
        let inner = fen
            .into_position(CastlingMode::Standard)
            .map_err(|err| PositionError::Illegal(err.to_string()))?;
        Ok(Self { inner })
    }

    /// The position as a FEN string.
    pub fn fen(&self) -> String {
        Fen::from_position(&self.inner, EnPassantMode::Legal).to_string()
    }

    pub fn side_to_move(&self) -> Color {
        self.inner.turn()
    }

    pub fn is_check(&self) -> bool {
        self.inner.is_check()
    }

    pub fn is_checkmate(&self) -> bool {
        self.inner.is_checkmate()
    }

    pub fn is_stalemate(&self) -> bool {
        self.inner.is_stalemate()
    }

    /// Squares the piece on `from` can legally move to, without repeats.
    pub fn legal_targets(&self, from: Square) -> Vec<Square> {
        let mut targets: Vec<Square> = self
            .inner
            .legal_moves()
            .into_iter()
            .filter(|m| m.from() == Some(from))
            .filter_map(|m| m.to_uci(CastlingMode::Standard).to())
            .collect();
        targets.sort();
        targets.dedup();
        targets
    }

    /// True when moving from `from` to `to` is legal only with a promotion
    /// piece, so the UI must ask which one.
    pub fn needs_promotion(&self, from: Square, to: Square) -> bool {
        let with_queen = MoveInput {
            from,
            to,
            promotion: Some(ShakRole::Queen),
        };
        self.to_legal_move(with_queen).is_ok()
    }

    /// Plays a move and returns the new position. `self` is unchanged.
    pub fn play(&self, input: MoveInput) -> Result<Position, MoveError> {
        let m = self.to_legal_move(input)?;
        let mut inner = self.inner.clone();
        inner.play_unchecked(m);
        Ok(Self { inner })
    }

    fn to_legal_move(&self, input: MoveInput) -> Result<shakmaty::Move, MoveError> {
        let uci = UciMove::Normal {
            from: input.from,
            to: input.to,
            promotion: input.promotion,
        };
        uci.to_move(&self.inner)
            .map_err(|_| MoveError::Illegal(uci.to_string()))
    }

    pub(crate) fn inner(&self) -> &Chess {
        &self.inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

    fn mv(from: Square, to: Square) -> MoveInput {
        MoveInput {
            from,
            to,
            promotion: None,
        }
    }

    #[test]
    fn start_round_trips_through_fen() {
        assert_eq!(Position::start().fen(), START_FEN);
        assert_eq!(Position::from_fen(START_FEN).unwrap(), Position::start());
    }

    #[test]
    fn rejects_bad_syntax() {
        assert!(matches!(
            Position::from_fen("not a fen"),
            Err(PositionError::Syntax(_))
        ));
    }

    #[test]
    fn rejects_illegal_positions() {
        // White is to move but black is in check.
        let err = Position::from_fen("4k3/4Q3/8/8/8/8/8/4K3 w - - 0 1").unwrap_err();
        assert!(matches!(err, PositionError::Illegal(_)));
    }

    #[test]
    fn reports_side_to_move_and_check() {
        let pos = Position::from_fen("4k3/4Q3/8/8/8/8/8/4K3 b - - 0 1").unwrap();
        assert_eq!(pos.side_to_move(), Color::Black);
        assert!(pos.is_check());
    }

    #[test]
    fn detects_mate_and_stalemate() {
        let mate = Position::from_fen("R5k1/5ppp/8/8/8/8/8/6K1 b - - 0 1").unwrap();
        assert!(mate.is_checkmate());
        let stale = Position::from_fen("7k/5Q2/8/8/8/8/8/6K1 b - - 0 1").unwrap();
        assert!(stale.is_stalemate());
        assert!(!Position::start().is_checkmate());
    }

    #[test]
    fn legal_targets_of_a_knight_and_an_empty_square() {
        let pos = Position::start();
        assert_eq!(pos.legal_targets(Square::G1), vec![Square::F3, Square::H3]);
        assert!(pos.legal_targets(Square::E4).is_empty());
        // Black pieces cannot move on White's turn.
        assert!(pos.legal_targets(Square::G8).is_empty());
    }

    #[test]
    fn plays_legal_moves_and_rejects_illegal_ones() {
        let pos = Position::start().play(mv(Square::E2, Square::E4)).unwrap();
        assert_eq!(
            pos.fen(),
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1"
        );
        assert_eq!(
            Position::start().play(mv(Square::E2, Square::E5)),
            Err(MoveError::Illegal("e2e5".into()))
        );
    }

    #[test]
    fn castling_is_the_kings_two_square_move() {
        let pos = Position::from_fen("4k3/8/8/8/8/8/8/4K2R w K - 0 1").unwrap();
        assert!(pos.legal_targets(Square::E1).contains(&Square::G1));
        let castled = pos.play(mv(Square::E1, Square::G1)).unwrap();
        assert_eq!(castled.fen(), "4k3/8/8/8/8/8/8/5RK1 b - - 1 1");
    }

    #[test]
    fn promotion_needs_a_piece() {
        let pos = Position::from_fen("7k/P7/8/8/8/8/8/K7 w - - 0 1").unwrap();
        assert!(pos.needs_promotion(Square::A7, Square::A8));
        assert!(!pos.needs_promotion(Square::A1, Square::A2));
        assert!(pos.play(mv(Square::A7, Square::A8)).is_err());
        let promoted = pos
            .play(MoveInput {
                from: Square::A7,
                to: Square::A8,
                promotion: Some(Role::Knight),
            })
            .unwrap();
        assert_eq!(promoted.fen(), "N6k/8/8/8/8/8/8/K7 b - - 0 1");
    }
}

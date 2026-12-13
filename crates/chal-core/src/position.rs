// SPDX-License-Identifier: GPL-3.0-or-later

use shakmaty::fen::Fen;
use shakmaty::{CastlingMode, Chess, EnPassantMode, Position as _};
use thiserror::Error;

use crate::Color;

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

    pub(crate) fn inner(&self) -> &Chess {
        &self.inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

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
}

// SPDX-License-Identifier: GPL-3.0-or-later

use shakmaty::fen::Fen;
use shakmaty::san::{San, SanPlus};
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

impl MoveInput {
    /// The move as engines write it: `e2e4`, or `e7e8q` for a promotion.
    pub fn uci(self) -> String {
        UciMove::Normal {
            from: self.from,
            to: self.to,
            promotion: self.promotion,
        }
        .to_string()
    }
}

/// A move that was played, with its SAN and the squares a board highlights.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayedMove {
    /// Standard algebraic notation with check or mate suffix, like `Nf3+`.
    pub san: String,
    /// The squares as a board UI enters them (castling is e1 to g1).
    pub input: MoveInput,
}

/// Why a [`MoveInput`] could not be played.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MoveError {
    #[error("{0} is not a legal move here")]
    Illegal(String),
    #[error("{0} is not a move in SAN")]
    BadSan(String),
}

impl Position {
    /// The standard starting position.
    pub fn start() -> Self {
        Self::default()
    }

    /// The underlying shakmaty position, for analysis code that needs the
    /// board and attack maps. The UI never uses it.
    pub fn as_chess(&self) -> &Chess {
        &self.inner
    }

    /// Parses a full FEN string (standard chess, not Chess960).
    pub fn from_fen(fen: &str) -> Result<Self, PositionError> {
        let fen: Fen = fen.parse()?;
        let inner = fen
            .into_position(CastlingMode::Standard)
            .map_err(|err| PositionError::Illegal(err.to_string()))?;
        Ok(Self { inner })
    }

    /// A 64-bit Zobrist hash of pieces, side to move, castling rights and
    /// a capturable en passant square: equal for transposed positions, used
    /// to index and find positions in a database.
    pub fn zobrist(&self) -> u64 {
        let hash: shakmaty::zobrist::Zobrist64 = self.inner.zobrist_hash(EnPassantMode::Legal);
        hash.0
    }

    /// The position as a FEN string.
    pub fn fen(&self) -> String {
        Fen::from_position(&self.inner, EnPassantMode::Legal).to_string()
    }

    pub fn side_to_move(&self) -> Color {
        self.inner.turn()
    }

    /// The FEN full-move counter: 1 at the start, increased after Black moves.
    pub fn fullmove_number(&self) -> u32 {
        self.inner.fullmoves().get()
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

    /// True when neither side has the pieces left to give mate.
    pub fn is_insufficient_material(&self) -> bool {
        self.inner.is_insufficient_material()
    }

    /// Plies since the last capture or pawn move; the game is a draw by the
    /// 50-move rule at 100.
    pub fn halfmove_clock(&self) -> u32 {
        self.inner.halfmoves()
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

    /// Plays a move and also returns its SAN, for move lists.
    pub fn play_move(&self, input: MoveInput) -> Result<(Position, PlayedMove), MoveError> {
        let m = self.to_legal_move(input)?;
        Ok(self.apply(m))
    }

    /// Plays a move given in SAN, such as `Nf3` or `exd8=Q+`.
    pub fn play_san(&self, san: &str) -> Result<(Position, PlayedMove), MoveError> {
        let parsed: San = san.parse().map_err(|_| MoveError::BadSan(san.to_owned()))?;
        let m = parsed
            .to_move(&self.inner)
            .map_err(|_| MoveError::Illegal(san.to_owned()))?;
        Ok(self.apply(m))
    }

    /// Plays a line of UCI moves (an engine's principal variation) and
    /// returns their SAN. Stops at the first move that is not legal.
    pub fn uci_line_to_san(&self, line: &[String]) -> Vec<String> {
        let mut position = self.clone();
        let mut sans = Vec::with_capacity(line.len());
        for uci in line {
            let Ok(parsed) = uci.parse::<UciMove>() else {
                break;
            };
            let Ok(m) = parsed.to_move(&position.inner) else {
                break;
            };
            let (next, played) = position.apply(m);
            sans.push(played.san);
            position = next;
        }
        sans
    }

    fn apply(&self, m: shakmaty::Move) -> (Position, PlayedMove) {
        let uci = m.to_uci(CastlingMode::Standard);
        let mut inner = self.inner.clone();
        let san = SanPlus::from_move_and_play_unchecked(&mut inner, m);
        let input = match uci {
            UciMove::Normal {
                from,
                to,
                promotion,
            } => MoveInput {
                from,
                to,
                promotion,
            },
            // Standard chess has no drops or null moves; fall back to the
            // move's own squares so a highlight is still sensible.
            _ => MoveInput {
                from: m.from().unwrap_or(m.to()),
                to: m.to(),
                promotion: None,
            },
        };
        let played = PlayedMove {
            san: san.to_string(),
            input,
        };
        (Self { inner }, played)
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

    fn after(sans: &[&str]) -> Position {
        sans.iter().fold(Position::start(), |position, san| {
            position.play_san(san).unwrap().0
        })
    }

    #[test]
    fn transpositions_share_a_zobrist_hash() {
        let a = after(&["Nf3", "Nf6", "c4", "e6"]);
        let b = after(&["c4", "e6", "Nf3", "Nf6"]);
        assert_eq!(a.zobrist(), b.zobrist());
        assert_ne!(a.zobrist(), Position::start().zobrist());
        // Same pieces, other side to move.
        let c = after(&["Nf3", "Nf6", "Ng1", "Ng8"]);
        assert_eq!(c.zobrist(), Position::start().zobrist());
        assert_ne!(
            after(&["Nf3", "Nf6", "Ng1"]).zobrist(),
            after(&["Nf3"]).zobrist()
        );
    }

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
    fn detects_drawn_endings() {
        let bare = Position::from_fen("4k3/8/8/8/8/8/8/4KB2 w - - 99 80").unwrap();
        assert!(bare.is_insufficient_material());
        assert_eq!(bare.halfmove_clock(), 99);
        assert!(!Position::start().is_insufficient_material());
    }

    #[test]
    fn writes_moves_as_uci() {
        assert_eq!(mv(Square::E1, Square::G1).uci(), "e1g1");
        let promotion = MoveInput {
            promotion: Some(Role::Queen),
            ..mv(Square::A7, Square::A8)
        };
        assert_eq!(promotion.uci(), "a7a8q");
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
    fn play_san_returns_squares_and_check_suffix() {
        let (pos, played) = Position::start().play_san("e4").unwrap();
        assert_eq!(played.san, "e4");
        assert_eq!(played.input, mv(Square::E2, Square::E4));
        let (pos, _) = pos.play_san("f5").unwrap();
        let (_, played) = pos.play_san("Qh5").unwrap();
        assert_eq!(played.san, "Qh5+");
        assert_eq!(
            Position::start().play_san("Nf6"),
            Err(MoveError::Illegal("Nf6".into()))
        );
        assert_eq!(
            Position::start().play_san("hello"),
            Err(MoveError::BadSan("hello".into()))
        );
    }

    #[test]
    fn played_castling_uses_king_squares() {
        let pos = Position::from_fen("4k3/8/8/8/8/8/8/4K2R w K - 0 1").unwrap();
        let (_, played) = pos.play_san("O-O").unwrap();
        assert_eq!(played.san, "O-O");
        assert_eq!(played.input, mv(Square::E1, Square::G1));
        let (_, played) = pos.play_move(mv(Square::E1, Square::G1)).unwrap();
        assert_eq!(played.san, "O-O");
    }

    #[test]
    fn converts_an_engine_line_to_san() {
        let line: Vec<String> = ["e2e4", "e7e5", "g1f3", "e8e6", "b1c3"]
            .map(String::from)
            .into();
        // e8e6 is illegal, so the line stops before it.
        assert_eq!(
            Position::start().uci_line_to_san(&line),
            ["e4", "e5", "Nf3"]
        );
        let castle = Position::from_fen("4k3/8/8/8/8/8/8/4K2R w K - 0 1").unwrap();
        assert_eq!(castle.uci_line_to_san(&["e1g1".into()]), ["O-O"]);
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

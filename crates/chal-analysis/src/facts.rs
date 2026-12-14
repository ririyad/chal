// SPDX-License-Identifier: GPL-3.0-or-later
//! Plain facts about a single move, read from the board before and after it:
//! what the move did and what it changed. The wording lives in
//! [`crate::templates`]; this module only finds the facts.

use crate::tactics::{Tactic, tactics};
use chal_core::{Color, Position, Role, Square};
use shakmaty::san::San;
use shakmaty::{Bitboard, Board, CastlingSide, Chess, Move, Position as _, attacks};

/// What a move did and what it changed, from the mover's point of view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveFacts {
    pub mover: Color,
    pub piece: Role,
    pub to: Square,
    pub captured: Option<Role>,
    pub castled: Option<Castle>,
    pub promotion: Option<Role>,
    pub check: bool,
    pub mate: bool,
    pub stalemate: bool,
    /// A knight or bishop left its starting square.
    pub develops: bool,
    /// A pawn moved up to attack an enemy pawn on this square.
    pub pawn_break: Option<Square>,
    /// Enemy pieces the moved piece now attacks that are worth more than it
    /// or are left undefended.
    pub threatens: Vec<(Role, Square)>,
    /// The mover's passed pawns that were not passed before the move.
    pub new_passed_pawns: Vec<Square>,
    /// The mover's pieces the opponent can now win, that were safe before.
    pub hanging: Vec<(Role, Square)>,
    /// Tactics the move creates: fork, pin, skewer, discovered attack,
    /// back-rank mate.
    pub tactics: Vec<Tactic>,
    /// Material from White's side (pawn 1, knight and bishop 3, rook 5,
    /// queen 9), before and after the move.
    pub material_before: i32,
    pub material_after: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Castle {
    Kingside,
    Queenside,
}

/// The usual point values; the king has none.
pub fn value(role: Role) -> i32 {
    match role {
        Role::Pawn => 1,
        Role::Knight | Role::Bishop => 3,
        Role::Rook => 5,
        Role::Queen => 9,
        Role::King => 0,
    }
}

/// The facts of `san` played in `before`, or `None` if it is not legal there.
pub fn move_facts(before: &Position, san: &str) -> Option<MoveFacts> {
    let chess = before.as_chess();
    let m = san.parse::<San>().ok()?.to_move(chess).ok()?;
    let mut after = chess.clone();
    after.play_unchecked(m);

    let mover = chess.turn();
    let board_before = chess.board();
    let board_after = after.board();
    let to = landing_square(m, mover);

    let mut facts = MoveFacts {
        mover,
        piece: m.role(),
        to,
        captured: m.capture(),
        castled: m.castling_side().map(|side| match side {
            CastlingSide::KingSide => Castle::Kingside,
            CastlingSide::QueenSide => Castle::Queenside,
        }),
        promotion: m.promotion(),
        check: after.is_check(),
        mate: after.is_checkmate(),
        stalemate: after.is_stalemate(),
        develops: develops(m, mover),
        material_before: material(board_before),
        material_after: material(board_after),
        pawn_break: None,
        threatens: Vec::new(),
        new_passed_pawns: Vec::new(),
        hanging: Vec::new(),
        tactics: tactics(chess, &after, m, to),
    };
    // A fork by a piece the opponent can simply take is no fork.
    if capture_gain(&after, to) > 0 {
        facts.tactics.retain(|t| !matches!(t, Tactic::Fork { .. }));
    }
    if facts.mate || facts.stalemate || facts.castled.is_some() {
        return Some(facts);
    }
    facts.pawn_break = pawn_break(m, mover, board_after);
    facts.threatens = threatens(&after, to, mover);
    // The pawn break already names the pawn it hits.
    facts
        .threatens
        .retain(|&(_, sq)| Some(sq) != facts.pawn_break);
    facts.new_passed_pawns = new_passed_pawns(m, mover, board_before, board_after);
    facts.hanging = newly_hanging(chess, &after, m, mover);
    // Name the most valuable pieces first.
    facts.threatens.sort_by_key(|&(role, _)| -value(role));
    facts.hanging.sort_by_key(|&(role, _)| -value(role));
    Some(facts)
}

/// Where the moving piece ends up. shakmaty writes castling as the king
/// taking its own rook, so that case needs the king's real square.
fn landing_square(m: Move, mover: Color) -> Square {
    match m.castling_side() {
        Some(side) => side.king_to(mover),
        None => m.to(),
    }
}

fn material(board: &Board) -> i32 {
    board
        .occupied()
        .into_iter()
        .filter_map(|sq| board.piece_at(sq))
        .map(|piece| match piece.color {
            Color::White => value(piece.role),
            Color::Black => -value(piece.role),
        })
        .sum()
}

fn develops(m: Move, mover: Color) -> bool {
    let home = match mover {
        Color::White => [Square::B1, Square::G1, Square::C1, Square::F1],
        Color::Black => [Square::B8, Square::G8, Square::C8, Square::F8],
    };
    matches!(m.role(), Role::Knight | Role::Bishop) && m.from().is_some_and(|f| home.contains(&f))
}

/// A quiet pawn move that now attacks an enemy pawn.
fn pawn_break(m: Move, mover: Color, board: &Board) -> Option<Square> {
    if m.role() != Role::Pawn || m.is_capture() || m.promotion().is_some() {
        return None;
    }
    let enemy_pawns = board.pawns() & board.by_color(!mover);
    (attacks::pawn_attacks(mover, m.to()) & enemy_pawns).first()
}

/// Enemy pieces the moved piece attacks that it could win: worth more than
/// it, or not defended at all.
fn threatens(after: &Chess, to: Square, mover: Color) -> Vec<(Role, Square)> {
    let board = after.board();
    let Some(attacker) = board.role_at(to) else {
        return Vec::new();
    };
    let targets = board.attacks_from(to) & board.by_color(!mover);
    targets
        .into_iter()
        .filter_map(|sq| board.role_at(sq).map(|role| (role, sq)))
        .filter(|&(role, sq)| {
            role != Role::King
                && (value(role) > value(attacker) || defenders(board, sq, !mover).is_empty())
        })
        .collect()
}

fn defenders(board: &Board, sq: Square, owner: Color) -> Bitboard {
    board.attacks_to(sq, owner, board.occupied())
}

/// What the side to move in `position` could gain by capturing on `sq`,
/// counting only its cheapest legal capture there (so pinned pieces do not
/// count) and whether the piece is defended at all. This is a rough rule,
/// not a full exchange evaluation.
fn capture_gain(position: &Chess, sq: Square) -> i32 {
    let board = position.board();
    let Some(piece) = board.piece_at(sq) else {
        return 0;
    };
    if piece.role == Role::King || piece.color == position.turn() {
        return 0;
    }
    let Some(cheapest) = position
        .legal_moves()
        .into_iter()
        .filter(|m| m.is_capture() && m.to() == sq)
        .map(|m| value_or_king(m.role()))
        .min()
    else {
        return 0;
    };
    if defenders(board, sq, piece.color).is_empty() {
        value(piece.role)
    } else {
        (value(piece.role) - cheapest).max(0)
    }
}

/// A king can only capture an undefended piece, so it counts as the most
/// valuable attacker.
fn value_or_king(role: Role) -> i32 {
    match role {
        Role::King => 100,
        other => value(other),
    }
}

/// The mover's pieces that the opponent can now win and could not before.
/// The piece that just captured counts only if it would be lost for more
/// than it took, so an even trade is not called hanging.
fn newly_hanging(before: &Chess, after: &Chess, m: Move, mover: Color) -> Vec<(Role, Square)> {
    // The position before the move with the opponent to move, to ask what
    // they could already take. Not possible when the mover was in check.
    let before = before.clone().swap_turn().ok();
    let board = after.board();
    let taken = m.capture().map_or(0, value);
    (board.by_color(mover) & !board.kings())
        .into_iter()
        .filter_map(|sq| {
            let gain = capture_gain(after, sq);
            let lost = if sq == m.to() { gain - taken } else { gain };
            let was_hanging =
                sq != m.to() && before.as_ref().is_some_and(|b| capture_gain(b, sq) > 0);
            (lost > 0 && !was_hanging).then(|| board.role_at(sq).map(|role| (role, sq)))?
        })
        .collect()
}

fn passed_pawns(board: &Board, colour: Color) -> Vec<Square> {
    let enemy = board.pawns() & board.by_color(!colour);
    (board.pawns() & board.by_color(colour))
        .into_iter()
        .filter(|&sq| {
            !enemy.into_iter().any(|e| {
                let files_close = sq.file().to_u32().abs_diff(e.file().to_u32()) <= 1;
                let ahead = match colour {
                    Color::White => e.rank() > sq.rank(),
                    Color::Black => e.rank() < sq.rank(),
                };
                files_close && ahead
            })
        })
        .collect()
}

fn new_passed_pawns(m: Move, mover: Color, before: &Board, after: &Board) -> Vec<Square> {
    let old = passed_pawns(before, mover);
    passed_pawns(after, mover)
        .into_iter()
        .filter(|&sq| {
            // The pawn that just moved was already passed if its old square was.
            let origin = if sq == m.to() && m.role() == Role::Pawn {
                m.from()
            } else {
                Some(sq)
            };
            !origin.is_some_and(|o| old.contains(&o))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(fen: &str, san: &str) -> MoveFacts {
        let position = if fen.is_empty() {
            Position::start()
        } else {
            Position::from_fen(fen).unwrap()
        };
        move_facts(&position, san).unwrap()
    }

    #[test]
    fn rejects_illegal_moves() {
        assert_eq!(move_facts(&Position::start(), "e5"), None);
    }

    #[test]
    fn development() {
        let f = facts("", "Nf3");
        assert!(f.develops);
        assert_eq!(f.piece, Role::Knight);
        assert_eq!(f.to, Square::F3);
        assert!(f.hanging.is_empty() && f.threatens.is_empty());
        assert!(!facts("", "e4").develops);
    }

    #[test]
    fn castling_lands_on_the_kings_square() {
        let f = facts(
            "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 4 4",
            "O-O",
        );
        assert_eq!(f.castled, Some(Castle::Kingside));
        assert_eq!(f.to, Square::G1);
    }

    #[test]
    fn capture_changes_material() {
        // 1. e4 d5 2. exd5
        let f = facts(
            "rnbqkbnr/ppp1pppp/8/3p4/4P3/8/PPPP1PPP/RNBQKBNR w KQkq d6 0 2",
            "exd5",
        );
        assert_eq!(f.captured, Some(Role::Pawn));
        assert_eq!((f.material_before, f.material_after), (0, 1));
    }

    #[test]
    fn pawn_break() {
        // 1. e4 e6 2. d4 d5: the d-pawn hits e4.
        let f = facts(
            "rnbqkbnr/pppp1ppp/4p3/8/3PP3/8/PPP2PPP/RNBQKBNR b KQkq - 0 2",
            "d5",
        );
        assert_eq!(f.pawn_break, Some(Square::E4));
    }

    #[test]
    fn hanging_piece() {
        // 1. e4 e5 2. Nf3 Nc6 3. Nh4: the queen on d8 takes the knight.
        let f = facts(
            "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3",
            "Nh4",
        );
        assert_eq!(f.hanging, vec![(Role::Knight, Square::H4)]);
    }

    #[test]
    fn hanging_after_moving_a_defender() {
        // The queen on e2 guards the bishop on c4 against the knight on a5;
        // Qe3 walks away from it.
        let f = facts("7k/8/8/n7/2B5/8/4Q3/4K3 w - - 0 1", "Qe3");
        assert_eq!(f.hanging, vec![(Role::Bishop, Square::C4)]);
    }

    #[test]
    fn an_even_trade_is_not_hanging() {
        // 3. Bb5 a6 4. Bxc6: the bishop takes a knight and is recaptured.
        let f = facts(
            "r1bqkbnr/1ppp1ppp/p1n5/1B2p3/4P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 0 4",
            "Bxc6",
        );
        assert!(f.hanging.is_empty(), "{:?}", f.hanging);
        // Taking a defended pawn with the knight loses it for a pawn.
        let f = facts(
            "rnbqkbnr/ppp2ppp/3p4/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 0 3",
            "Nxe5",
        );
        assert_eq!(f.hanging, vec![(Role::Knight, Square::E5)]);
    }

    #[test]
    fn a_pinned_attacker_does_not_count() {
        // Italian, 6. cxd4 Bb4+ 7. Nc3 Nxe4: the knight on c3 is pinned, so
        // the knight on e4 is safe.
        let f = facts(
            "r1bqk2r/pppp1ppp/2n2n2/8/1bBPP3/2N2N2/PP3PPP/R1BQK2R b KQkq - 2 7",
            "Nxe4",
        );
        assert!(f.hanging.is_empty(), "{:?}", f.hanging);
    }

    #[test]
    fn a_fork_by_a_hanging_piece_is_no_fork() {
        // The queen checks and hits the rook on a7, but the knight takes her.
        let f = facts("4k3/r7/1n6/8/8/8/3Q4/4K3 w - - 0 1", "Qd7+");
        assert!(f.tactics.is_empty(), "{:?}", f.tactics);
    }

    #[test]
    fn threats() {
        // A knight fork of king and rook: the rook is undefended.
        let f = facts("r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", "Nc7+");
        assert!(f.check);
        assert_eq!(f.threatens, vec![(Role::Rook, Square::A8)]);
    }

    #[test]
    fn passed_pawn() {
        let f = facts("4k3/8/8/2p5/1P6/8/8/4K3 w - - 0 1", "bxc5");
        assert_eq!(f.new_passed_pawns, vec![Square::C5]);
        // A pawn that was already passed does not count again.
        let f = facts("4k3/8/8/8/1P6/8/8/4K3 w - - 0 1", "b5");
        assert!(f.new_passed_pawns.is_empty());
    }

    #[test]
    fn mate() {
        let f = facts(
            "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4",
            "Qxf7#",
        );
        assert!(f.mate && f.check);
        assert_eq!(f.captured, Some(Role::Pawn));
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Simple tactic tags read from attack maps after a move: fork, pin,
//! skewer, discovered attack and back-rank mate. These are rules of thumb,
//! not proofs: a tagged fork may still lose to a better reply.

use chal_core::{Color, Role, Square};
use shakmaty::{Bitboard, Board, Chess, Move, Position as _, attacks};

use crate::facts::value;

/// A piece on a square, for naming in explanations.
pub type Target = (Role, Square);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tactic {
    /// The moved piece attacks two or more enemy pieces it could win (or
    /// the king and one of them).
    Fork { targets: Vec<Target> },
    /// The moved piece pins an enemy piece to a more valuable one (or to
    /// the king) behind it.
    Pin { pinned: Target, behind: Target },
    /// The moved piece attacks a valuable piece (or the king) that must
    /// move and expose a lesser piece behind it.
    Skewer { front: Target, behind: Target },
    /// Moving the piece opened a line for another piece to attack.
    Discovered { attacker: Target, target: Target },
    /// Mate by a rook or queen along the king's back rank.
    BackRankMate,
}

impl Tactic {
    /// A short tag for reports and the move list.
    pub fn name(&self) -> &'static str {
        match self {
            Tactic::Fork { .. } => "fork",
            Tactic::Pin { .. } => "pin",
            Tactic::Skewer { .. } => "skewer",
            Tactic::Discovered { .. } => "discovered attack",
            Tactic::BackRankMate => "back-rank mate",
        }
    }
}

/// The tactics `m` creates. `to` is where the moved piece landed.
pub fn tactics(before: &Chess, after: &Chess, m: Move, to: Square) -> Vec<Tactic> {
    let mover = before.turn();
    let board = after.board();
    let mut found = Vec::new();
    if after.is_checkmate() && back_rank_mate(board, to, !mover) {
        found.push(Tactic::BackRankMate);
    }
    if let Some(fork) = fork(board, to, mover) {
        found.push(fork);
    }
    found.extend(lines_through(board, to, mover));
    found.extend(discovered(before.board(), board, m, to, mover));
    found
}

fn role_at(board: &Board, sq: Square) -> Option<Target> {
    board.role_at(sq).map(|role| (role, sq))
}

/// Squares of enemy pieces that the piece on `from` attacks.
fn enemy_targets(board: &Board, from: Square, mover: Color) -> Bitboard {
    board.attacks_from(from) & board.by_color(!mover)
}

/// Worth attacking with a piece of value `attacker`: the king, anything
/// more valuable, or anything undefended.
fn worth_it(board: &Board, sq: Square, attacker: i32) -> bool {
    let Some(piece) = board.piece_at(sq) else {
        return false;
    };
    piece.role == Role::King
        || value(piece.role) > attacker
        || board
            .attacks_to(sq, piece.color, board.occupied())
            .is_empty()
}

fn fork(board: &Board, to: Square, mover: Color) -> Option<Tactic> {
    let attacker = value(board.role_at(to)?);
    let mut targets: Vec<Target> = enemy_targets(board, to, mover)
        .into_iter()
        .filter(|&sq| worth_it(board, sq, attacker))
        .filter_map(|sq| role_at(board, sq))
        .collect();
    targets.sort_by_key(|&(role, _)| std::cmp::Reverse(king_first(role)));
    (targets.len() >= 2).then_some(Tactic::Fork { targets })
}

fn king_first(role: Role) -> i32 {
    match role {
        Role::King => 100,
        other => value(other),
    }
}

/// Pins and skewers by the moved piece, if it slides: an enemy piece it
/// attacks with another enemy piece straight behind it.
fn lines_through(board: &Board, to: Square, mover: Color) -> Vec<Tactic> {
    let Some(piece) = board.piece_at(to) else {
        return Vec::new();
    };
    if !matches!(piece.role, Role::Bishop | Role::Rook | Role::Queen) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for front_sq in enemy_targets(board, to, mover) {
        let Some(behind_sq) = next_on_line(board, to, front_sq) else {
            continue;
        };
        if !board.by_color(!mover).contains(behind_sq) {
            continue;
        }
        let (Some(front), Some(behind)) = (role_at(board, front_sq), role_at(board, behind_sq))
        else {
            continue;
        };
        let more = |a: Role, b: Role| king_first(a) > king_first(b);
        if more(behind.0, front.0) && front.0 != Role::Pawn {
            found.push(Tactic::Pin {
                pinned: front,
                behind,
            });
        } else if more(front.0, behind.0) && king_first(front.0) > value(piece.role) {
            found.push(Tactic::Skewer { front, behind });
        }
    }
    found
}

/// The first occupied square beyond `through`, on the line from `from`.
fn next_on_line(board: &Board, from: Square, through: Square) -> Option<Square> {
    let line = attacks::ray(from, through);
    line.into_iter()
        .filter(|&sq| sq != from && sq != through && board.occupied().contains(sq))
        // Beyond `through`: `through` lies between `from` and the square.
        .filter(|&sq| attacks::between(from, sq).contains(through))
        .min_by_key(|&sq| attacks::between(from, sq).count())
}

/// Another of the mover's pieces now attacks something worth attacking
/// that it did not attack before the move.
fn discovered(before: &Board, after: &Board, m: Move, to: Square, mover: Color) -> Vec<Tactic> {
    let Some(from) = m.from() else {
        return Vec::new();
    };
    let sliders = (after.bishops() | after.rooks() | after.queens()) & after.by_color(mover);
    let mut found = Vec::new();
    for sq in sliders {
        if sq == to {
            continue;
        }
        // Only lines that ran through the square the piece left.
        if attacks::ray(sq, from).is_empty() {
            continue;
        }
        let Some(attacker) = role_at(after, sq) else {
            continue;
        };
        let old = before.attacks_from(sq);
        for target in enemy_targets(after, sq, mover) {
            if old.contains(target) || !attacks::between(sq, target).contains(from) {
                continue;
            }
            if worth_it(after, target, value(attacker.0))
                && let Some(target) = role_at(after, target)
            {
                found.push(Tactic::Discovered { attacker, target });
            }
        }
    }
    found
}

/// Mate by a rook or queen on the mated king's back rank.
fn back_rank_mate(board: &Board, to: Square, mated: Color) -> bool {
    let Some(king) = board.king_of(mated) else {
        return false;
    };
    let back_rank = match mated {
        Color::White => shakmaty::Rank::First,
        Color::Black => shakmaty::Rank::Eighth,
    };
    king.rank() == back_rank
        && to.rank() == back_rank
        && matches!(board.role_at(to), Some(Role::Rook | Role::Queen))
}

#[cfg(test)]
mod tests {
    use chal_core::Position;
    use shakmaty::san::San;

    use super::*;

    fn tags(fen: &str, san: &str) -> Vec<Tactic> {
        let before = Position::from_fen(fen).unwrap().as_chess().clone();
        let m = san.parse::<San>().unwrap().to_move(&before).unwrap();
        let mut after = before.clone();
        after.play_unchecked(m);
        let to = match m.castling_side() {
            Some(side) => side.king_to(before.turn()),
            None => m.to(),
        };
        tactics(&before, &after, m, to)
    }

    #[test]
    fn knight_fork() {
        let t = tags("r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", "Nc7+");
        assert_eq!(
            t,
            vec![Tactic::Fork {
                targets: vec![(Role::King, Square::E8), (Role::Rook, Square::A8)]
            }]
        );
    }

    #[test]
    fn pin_to_the_king() {
        // Bb5 pins the knight on c6 to the king on e8.
        let t = tags("4k3/8/2n5/8/8/8/8/4KB2 w - - 0 1", "Bb5");
        assert_eq!(
            t,
            vec![Tactic::Pin {
                pinned: (Role::Knight, Square::C6),
                behind: (Role::King, Square::E8)
            }]
        );
    }

    #[test]
    fn skewer() {
        // Rook to the e-file: check, and the rook on e8 hangs behind... the
        // king on e5 is in front of the rook on e8.
        let t = tags("4r3/8/8/4k3/8/8/8/R5K1 w - - 0 1", "Re1+");
        assert_eq!(
            t,
            vec![Tactic::Skewer {
                front: (Role::King, Square::E5),
                behind: (Role::Rook, Square::E8)
            }]
        );
    }

    #[test]
    fn discovered_check() {
        // The knight leaves d4 and the rook on d1 checks the king on d8.
        let t = tags("3k4/8/8/8/3N4/8/8/3R2K1 w - - 0 1", "Nb5");
        assert!(t.contains(&Tactic::Discovered {
            attacker: (Role::Rook, Square::D1),
            target: (Role::King, Square::D8)
        }));
    }

    #[test]
    fn back_rank_mate() {
        let t = tags("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1", "Ra8#");
        assert_eq!(t, vec![Tactic::BackRankMate]);
    }

    #[test]
    fn a_quiet_move_has_no_tags() {
        let t = tags(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "Nf3",
        );
        assert!(t.is_empty());
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Plays a game on from one of its positions with the engine choosing the
//! moves of both sides, to show how a resigned game would have ended.

use std::collections::HashMap;

use chal_core::{Eval, Game, NodeId, Position};
use chal_engine::{Engine, EngineError, Limit};
use thiserror::Error;

/// Added moves per side after which a playout gives up on a mate.
pub const PLAYOUT_MOVES: usize = 100;

/// The engine's move in a position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// In UCI notation; `None` if the engine has no move.
    pub best: Option<String>,
    /// The position's evaluation from White's side.
    pub eval: Option<Eval>,
}

/// Something that can choose a move: the real engine, or a stand-in in tests.
pub trait Chooser {
    /// Chooses a move after `moves` (in UCI notation) from `start`, a
    /// line that ends in `position`.
    fn choose(
        &mut self,
        start: &Position,
        moves: &[String],
        position: &Position,
        limit: Limit,
    ) -> Result<Choice, EngineError>;
}

impl Chooser for Engine {
    fn choose(
        &mut self,
        start: &Position,
        moves: &[String],
        position: &Position,
        limit: Limit,
    ) -> Result<Choice, EngineError> {
        let mut score = None;
        let best = self.analyse_after(&start.fen(), moves, limit, |info| score = info.score)?;
        Ok(Choice {
            best: best.best,
            eval: score.map(|score| score.to_white_eval(position.side_to_move())),
        })
    }
}

/// One move of a playout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayoutMove {
    pub san: String,
    /// The evaluation before the move, from White's side.
    pub eval_before: Option<Eval>,
}

/// Why a playout ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayoutEnd {
    Checkmate,
    Stalemate,
    Repetition,
    FiftyMoves,
    InsufficientMaterial,
    /// Still undecided after [`PLAYOUT_MOVES`].
    MoveLimit,
}

#[derive(Debug, Error)]
pub enum PlayoutError {
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("the engine gave no legal move")]
    NoMove,
    #[error("the playout was cancelled")]
    Cancelled,
}

/// Plays on from the position after `from` until the game is over or
/// [`PLAYOUT_MOVES`] were added. `on_move` gets each move as it is chosen;
/// returning `false` from it cancels the playout.
pub fn play_out(
    chooser: &mut impl Chooser,
    game: &Game,
    from: NodeId,
    limit: Limit,
    mut on_move: impl FnMut(PlayoutMove) -> bool,
) -> Result<PlayoutEnd, PlayoutError> {
    let mut seen = positions_before(game, from);
    let mut moves: Vec<String> = game
        .line_to(from)
        .iter()
        .map(|played| played.input.uci())
        .collect();
    let mut position = game.node(from).position.clone();
    for _ in 0..PLAYOUT_MOVES * 2 {
        let choice = chooser.choose(game.start(), &moves, &position, limit)?;
        let best = choice.best.ok_or(PlayoutError::NoMove)?;
        let san = position
            .uci_line_to_san(std::slice::from_ref(&best))
            .pop()
            .ok_or(PlayoutError::NoMove)?;
        let (next, _) = position.play_san(&san).map_err(|_| PlayoutError::NoMove)?;
        position = next;
        moves.push(best);
        let going_on = on_move(PlayoutMove {
            san,
            eval_before: choice.eval,
        });
        if !going_on {
            return Err(PlayoutError::Cancelled);
        }
        let times = seen.entry(position.zobrist()).or_default();
        *times += 1;
        if let Some(end) = end_of_game(&position, *times) {
            return Ok(end);
        }
    }
    Ok(PlayoutEnd::MoveLimit)
}

/// How often each position came up on the way to `node`, itself included.
fn positions_before(game: &Game, node: NodeId) -> HashMap<u64, usize> {
    let mut seen = HashMap::new();
    for id in std::iter::successors(Some(node), |&id| game.previous(id)) {
        *seen.entry(game.node(id).position.zobrist()).or_default() += 1;
    }
    seen
}

fn end_of_game(position: &Position, times_seen: usize) -> Option<PlayoutEnd> {
    if position.is_checkmate() {
        Some(PlayoutEnd::Checkmate)
    } else if position.is_stalemate() {
        Some(PlayoutEnd::Stalemate)
    } else if position.is_insufficient_material() {
        Some(PlayoutEnd::InsufficientMaterial)
    } else if times_seen >= 3 {
        Some(PlayoutEnd::Repetition)
    } else if position.halfmove_clock() >= 100 {
        Some(PlayoutEnd::FiftyMoves)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays the given moves, over and over, and notes what it was sent.
    struct Scripted {
        moves: Vec<&'static str>,
        turn: usize,
        sent: Vec<Vec<String>>,
    }

    impl Chooser for Scripted {
        fn choose(
            &mut self,
            _start: &Position,
            moves: &[String],
            _position: &Position,
            _limit: Limit,
        ) -> Result<Choice, EngineError> {
            self.sent.push(moves.to_vec());
            let best = self.moves.get(self.turn % self.moves.len().max(1));
            self.turn += 1;
            Ok(Choice {
                best: best.map(|&best| best.to_owned()),
                eval: Some(Eval::Centipawns(-50)),
            })
        }
    }

    fn scripted(moves: &[&'static str]) -> Scripted {
        Scripted {
            moves: moves.to_vec(),
            turn: 0,
            sent: Vec::new(),
        }
    }

    fn game(fen: Option<&str>, moves: &[&str]) -> (Game, NodeId) {
        let start = fen.map_or_else(Position::start, |fen| Position::from_fen(fen).unwrap());
        let mut game = Game::new(start);
        let mut node = Game::ROOT;
        for san in moves {
            node = game.add_san(node, san).unwrap();
        }
        (game, node)
    }

    fn run(
        chooser: &mut Scripted,
        (game, from): &(Game, NodeId),
    ) -> (Result<PlayoutEnd, PlayoutError>, Vec<String>) {
        let mut sans = Vec::new();
        let end = play_out(chooser, game, *from, Limit::default(), |step| {
            assert_eq!(step.eval_before, Some(Eval::Centipawns(-50)));
            sans.push(step.san);
            true
        });
        (end, sans)
    }

    #[test]
    fn plays_on_to_mate_and_sends_the_whole_game() {
        let mut chooser = scripted(&["g2g4", "d8h4"]);
        let (end, sans) = run(&mut chooser, &game(None, &["f3", "e5"]));
        assert_eq!(end.unwrap(), PlayoutEnd::Checkmate);
        assert_eq!(sans, ["g4", "Qh4#"]);
        assert_eq!(
            chooser.sent,
            [vec!["f2f3", "e7e5"], vec!["f2f3", "e7e5", "g2g4"]]
        );
    }

    #[test]
    fn repetition_counts_the_positions_of_the_game() {
        // The start position came up twice in the game already.
        let shuffled = game(None, &["Nf3", "Nf6", "Ng1", "Ng8"]);
        let mut chooser = scripted(&["g1f3", "g8f6", "f3g1", "f6g8"]);
        let (end, sans) = run(&mut chooser, &shuffled);
        assert_eq!(end.unwrap(), PlayoutEnd::Repetition);
        assert_eq!(sans.len(), 4);
    }

    #[test]
    fn stops_at_the_other_draws() {
        let end = |fen, best| {
            run(&mut scripted(&[best]), &game(Some(fen), &[]))
                .0
                .unwrap()
        };
        assert_eq!(
            end("7k/8/5KQ1/8/8/8/8/8 w - - 0 1", "g6f7"),
            PlayoutEnd::Stalemate
        );
        assert_eq!(
            end("4k3/8/8/8/8/8/3p4/4K3 w - - 0 1", "e1d2"),
            PlayoutEnd::InsufficientMaterial
        );
        assert_eq!(
            end("4k3/8/8/8/8/8/8/R3K3 w - - 99 80", "a1a2"),
            PlayoutEnd::FiftyMoves
        );
    }

    /// Walks two kings and pushes pawns so slowly that nothing ends.
    struct Wanderer;

    impl Chooser for Wanderer {
        fn choose(
            &mut self,
            _start: &Position,
            _moves: &[String],
            position: &Position,
            _limit: Limit,
        ) -> Result<Choice, EngineError> {
            // White's king goes round a long loop; Black's steps to and fro.
            const LOOP: [&str; 14] = [
                "a1", "b1", "c1", "d1", "e1", "f1", "g1", "g2", "f2", "e2", "d2", "c2", "b2", "a2",
            ];
            let fen = position.fen();
            let turn = usize::try_from(position.fullmove_number()).unwrap() - 1;
            let best = if fen.contains(" w ") {
                // A pawn move now and then keeps the 50-move rule away.
                match turn {
                    45 => "h2h3".to_owned(),
                    90 => "h3h4".to_owned(),
                    _ => {
                        let step = turn - usize::from(turn > 45) - usize::from(turn > 90);
                        format!("{}{}", LOOP[step % 14], LOOP[(step + 1) % 14])
                    }
                }
            } else {
                const BLACK: [&str; 5] = ["a8", "b8", "c8", "c7", "b7"];
                format!("{}{}", BLACK[turn % 5], BLACK[(turn + 1) % 5])
            };
            Ok(Choice {
                best: Some(best),
                eval: None,
            })
        }
    }

    #[test]
    fn gives_up_after_a_hundred_moves() {
        let (game, from) = game(Some("k7/8/8/8/8/8/7P/K7 w - - 0 1"), &[]);
        let mut plies = 0;
        let end = play_out(&mut Wanderer, &game, from, Limit::default(), |_| {
            plies += 1;
            true
        });
        assert_eq!(end.unwrap(), PlayoutEnd::MoveLimit);
        assert_eq!(plies, 200);
    }

    #[test]
    fn can_be_cancelled_and_survives_a_bad_engine() {
        let start = game(None, &[]);
        let mut chooser = scripted(&["e2e4"]);
        let cancelled = play_out(&mut chooser, &start.0, start.1, Limit::default(), |_| false);
        assert!(matches!(cancelled, Err(PlayoutError::Cancelled)));
        let (end, _) = run(&mut scripted(&["e2e5"]), &start);
        assert!(matches!(end, Err(PlayoutError::NoMove)));
        let (end, _) = run(&mut scripted(&[]), &start);
        assert!(matches!(end, Err(PlayoutError::NoMove)));
    }
}

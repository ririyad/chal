// SPDX-License-Identifier: GPL-3.0-or-later
//! Analyses every position of a game's main line with an engine.

use chal_core::{Color, Eval, Game, NodeId};
use chal_engine::{Engine, EngineError, Limit, Score};
use thiserror::Error;

/// The engine's verdict on one position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Evaluation {
    /// From the side to move's point of view, as UCI reports it.
    pub score: Option<Score>,
    pub depth: Option<u32>,
    /// The best line in UCI notation; its first move is the best move.
    pub pv: Vec<String>,
    /// The score of the second-best move (MultiPV 2), from the side to
    /// move's point of view; `None` when the engine gave only one line.
    pub second_score: Option<Score>,
}

/// Something that can evaluate a position: the real engine, or a stand-in
/// in tests.
pub trait Evaluator {
    fn evaluate(&mut self, fen: &str, limit: Limit) -> Result<Evaluation, EngineError>;

    /// Called before each game when one evaluator reviews several.
    fn new_game(&mut self) -> Result<(), EngineError> {
        Ok(())
    }
}

impl Evaluator for Engine {
    fn new_game(&mut self) -> Result<(), EngineError> {
        Engine::new_game(self)
    }

    fn evaluate(&mut self, fen: &str, limit: Limit) -> Result<Evaluation, EngineError> {
        let mut evaluation = Evaluation::default();
        let best = self.analyse(fen, limit, |info| {
            if info.multipv.unwrap_or(1) == 1 {
                evaluation.score = info.score;
                evaluation.depth = info.depth;
                evaluation.pv.clone_from(&info.pv);
            } else if info.multipv == Some(2) {
                evaluation.second_score = info.score;
            }
        })?;
        // Trust bestmove over a pv that ended early or never came.
        if let Some(best) = best.best
            && evaluation.pv.first() != Some(&best)
        {
            evaluation.pv = vec![best];
        }
        Ok(evaluation)
    }
}

/// One position of the reviewed line.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionReview {
    /// The node whose position this is (the start, or the move just played).
    pub node: NodeId,
    /// White's winning chances, 0 to 100.
    pub white_win: f64,
    /// The engine's evaluation from White's side. `None` for checkmate and
    /// stalemate, which need no engine.
    pub eval: Option<Eval>,
    /// The engine's best line from here, in SAN.
    pub best_line: Vec<String>,
    pub depth: Option<u32>,
    /// The second-best move's evaluation from White's side, when the
    /// engine searched two lines. Tells "only good move" positions apart.
    pub second_eval: Option<Eval>,
}

impl PositionReview {
    pub fn best_move(&self) -> Option<&str> {
        self.best_line.first().map(String::as_str)
    }
}

/// The review of a game's main line: the start position, then the position
/// after each move.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameReview {
    pub positions: Vec<PositionReview>,
}

impl GameReview {
    /// Writes each evaluation into its move's `eval` field, so it shows in
    /// the move list and is saved as `[%eval ...]` in PGN.
    pub fn apply_evals(&self, game: &mut Game) {
        for position in &self.positions {
            if position.node != Game::ROOT
                && let Some(eval) = position.eval
            {
                game.node_mut(position.node).eval = Some(eval);
            }
        }
    }
}

#[derive(Debug, Error)]
pub enum ReviewError {
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("the review was cancelled")]
    Cancelled,
}

/// Reviews the main line of `game`. `progress(done, total)` is called after
/// each position; returning `false` from it cancels the review.
pub fn review_game(
    evaluator: &mut impl Evaluator,
    game: &Game,
    limit: Limit,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<GameReview, ReviewError> {
    let nodes: Vec<NodeId> = std::iter::successors(Some(Game::ROOT), |&id| game.next(id)).collect();
    let mut review = GameReview::default();
    for (done, &node) in nodes.iter().enumerate() {
        review
            .positions
            .push(review_position(evaluator, game, node, limit)?);
        if !progress(done + 1, nodes.len()) {
            return Err(ReviewError::Cancelled);
        }
    }
    Ok(review)
}

fn review_position(
    evaluator: &mut impl Evaluator,
    game: &Game,
    node: NodeId,
    limit: Limit,
) -> Result<PositionReview, EngineError> {
    let position = &game.node(node).position;
    let side = position.side_to_move();
    if position.is_checkmate() || position.is_stalemate() {
        let white_win = match (position.is_checkmate(), side) {
            (false, _) => 50.0,
            (true, Color::White) => 0.0,
            (true, Color::Black) => 100.0,
        };
        return Ok(PositionReview {
            node,
            white_win,
            eval: None,
            best_line: Vec::new(),
            depth: None,
            second_eval: None,
        });
    }
    let evaluation = evaluator.evaluate(&position.fen(), limit)?;
    let eval = evaluation.score.map(|score| score.to_white_eval(side));
    Ok(PositionReview {
        node,
        white_win: eval.map_or(50.0, Eval::white_win_percent),
        eval,
        best_line: position.uci_line_to_san(&evaluation.pv),
        depth: evaluation.depth,
        second_eval: evaluation
            .second_score
            .map(|score| score.to_white_eval(side)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives scripted answers in order (then empty ones) and counts calls.
    struct Scripted {
        answers: Vec<Evaluation>,
        calls: usize,
    }

    impl Evaluator for Scripted {
        fn evaluate(&mut self, _fen: &str, _limit: Limit) -> Result<Evaluation, EngineError> {
            let answer = self.answers.get(self.calls).cloned().unwrap_or_default();
            self.calls += 1;
            Ok(answer)
        }
    }

    fn eval(cp: i32, pv: &[&str]) -> Evaluation {
        Evaluation {
            score: Some(Score::Centipawns(cp)),
            depth: Some(18),
            pv: pv.iter().map(|m| (*m).to_owned()).collect(),
            second_score: None,
        }
    }

    fn game(moves: &[&str]) -> Game {
        let mut game = Game::default();
        let mut node = Game::ROOT;
        for san in moves {
            node = game.add_san(node, san).unwrap();
        }
        game
    }

    #[test]
    fn reviews_every_main_line_position_from_whites_side() {
        let game = game(&["e4", "e5"]);
        let mut engine = Scripted {
            // Scores are for the side to move: White, Black, White.
            answers: vec![
                eval(30, &["e2e4", "e7e5"]),
                eval(-25, &["e7e5"]),
                eval(40, &["g1f3"]),
            ],
            calls: 0,
        };
        let review = review_game(&mut engine, &game, Limit::default(), |_, _| true).unwrap();
        assert_eq!(review.positions.len(), 3);
        assert_eq!(review.positions[0].eval, Some(Eval::Centipawns(30)));
        assert_eq!(review.positions[1].eval, Some(Eval::Centipawns(25)));
        assert_eq!(review.positions[0].best_line, ["e4", "e5"]);
        assert_eq!(review.positions[1].best_move(), Some("e5"));
        assert_eq!(review.positions[2].best_move(), Some("Nf3"));
        assert!(review.positions[2].white_win > 50.0);
    }

    #[test]
    fn mate_needs_no_engine() {
        let game = game(&["f3", "e5", "g4", "Qh4#"]);
        let mut engine = Scripted {
            answers: vec![eval(0, &[]); 4],
            calls: 0,
        };
        let review = review_game(&mut engine, &game, Limit::default(), |_, _| true).unwrap();
        assert_eq!(engine.calls, 4);
        let last = review.positions.last().unwrap();
        assert_eq!(last.white_win, 0.0);
        assert_eq!(last.eval, None);
    }

    #[test]
    fn progress_counts_and_can_cancel() {
        let game = game(&["e4", "e5", "Nf3"]);
        let mut engine = Scripted {
            answers: Vec::new(),
            calls: 0,
        };
        let mut seen = Vec::new();
        let result = review_game(&mut engine, &game, Limit::default(), |done, total| {
            seen.push((done, total));
            done < 2
        });
        assert!(matches!(result, Err(ReviewError::Cancelled)));
        assert_eq!(seen, [(1, 4), (2, 4)]);
    }

    #[test]
    fn apply_evals_fills_move_nodes() {
        let mut game = game(&["e4"]);
        let mut engine = Scripted {
            answers: vec![eval(30, &[]), eval(-20, &[])],
            calls: 0,
        };
        let review = review_game(&mut engine, &game, Limit::default(), |_, _| true).unwrap();
        review.apply_evals(&mut game);
        let e4 = game.next(Game::ROOT).unwrap();
        assert_eq!(game.node(e4).eval, Some(Eval::Centipawns(20)));
        assert_eq!(game.node(Game::ROOT).eval, None);
    }
}

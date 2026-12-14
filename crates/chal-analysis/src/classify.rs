// SPDX-License-Identifier: GPL-3.0-or-later
//! Judges each move of a reviewed game with Lichess's win-percentage model:
//! how much of the mover's winning chances the move threw away.

use chal_core::{Color, Game, NodeId};

use crate::GameReview;

/// Win-percentage drops at which a move becomes an inaccuracy, a mistake
/// and a blunder (CLAUDE.md).
const INACCURACY: f64 = 5.0;
const MISTAKE: f64 = 10.0;
const BLUNDER: f64 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Classification {
    /// The engine's own first choice.
    Best,
    /// Not the engine's choice, but lost less than an inaccuracy would.
    Good,
    Inaccuracy,
    Mistake,
    Blunder,
}

impl Classification {
    /// The lower-case name stored in the database and used by the UI.
    pub fn name(self) -> &'static str {
        match self {
            Classification::Best => "best",
            Classification::Good => "good",
            Classification::Inaccuracy => "inaccuracy",
            Classification::Mistake => "mistake",
            Classification::Blunder => "blunder",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MoveJudgement {
    pub node: NodeId,
    pub mover: Color,
    pub classification: Classification,
    /// Winning chances the mover lost, in percentage points (never negative).
    pub win_drop: f64,
    /// 0 to 100, from the drop.
    pub accuracy: f64,
    /// What the engine preferred, in SAN.
    pub best_move: Option<String>,
}

/// Per-colour totals for a reviewed game.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// Mean of the colour's move accuracies; `None` if it made no moves.
    pub accuracy: Option<f64>,
    pub best: usize,
    pub good: usize,
    pub inaccuracies: usize,
    pub mistakes: usize,
    pub blunders: usize,
}

/// Judges every move of the reviewed main line.
pub fn judge_moves(game: &Game, review: &GameReview) -> Vec<MoveJudgement> {
    review
        .positions
        .windows(2)
        .map(|pair| {
            let (before, after) = (&pair[0], &pair[1]);
            let mover = game.node(before.node).position.side_to_move();
            let win = |white_win: f64| match mover {
                Color::White => white_win,
                Color::Black => 100.0 - white_win,
            };
            let win_drop = (win(before.white_win) - win(after.white_win)).max(0.0);
            let played = game
                .node(after.node)
                .played
                .as_ref()
                .map(|p| p.san.as_str());
            let best_move = before.best_move().map(str::to_owned);
            let is_best = played.is_some() && played == best_move.as_deref();
            MoveJudgement {
                node: after.node,
                mover,
                classification: classify(win_drop, is_best),
                win_drop,
                accuracy: move_accuracy(win_drop),
                best_move,
            }
        })
        .collect()
}

/// The engine's own move counts as best even when a deeper look at the next
/// position scores it a little lower; otherwise the drop decides.
fn classify(win_drop: f64, is_best: bool) -> Classification {
    if is_best {
        Classification::Best
    } else if win_drop >= BLUNDER {
        Classification::Blunder
    } else if win_drop >= MISTAKE {
        Classification::Mistake
    } else if win_drop >= INACCURACY {
        Classification::Inaccuracy
    } else {
        Classification::Good
    }
}

/// `103.1668 * exp(-0.04354 * drop) - 3.1669`, clamped to 0..100.
pub fn move_accuracy(win_drop: f64) -> f64 {
    (103.1668 * (-0.04354 * win_drop).exp() - 3.1669).clamp(0.0, 100.0)
}

pub fn summarize(judgements: &[MoveJudgement], colour: Color) -> Summary {
    let mut summary = Summary::default();
    let mut total = 0.0;
    let mut count = 0_u32;
    for judgement in judgements.iter().filter(|j| j.mover == colour) {
        total += judgement.accuracy;
        count += 1;
        match judgement.classification {
            Classification::Best => summary.best += 1,
            Classification::Good => summary.good += 1,
            Classification::Inaccuracy => summary.inaccuracies += 1,
            Classification::Mistake => summary.mistakes += 1,
            Classification::Blunder => summary.blunders += 1,
        }
    }
    summary.accuracy = (count > 0).then(|| total / f64::from(count));
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PositionReview;

    fn position(node: NodeId, white_win: f64, best: &[&str]) -> PositionReview {
        PositionReview {
            node,
            white_win,
            eval: None,
            best_line: best.iter().map(|m| (*m).to_owned()).collect(),
            depth: Some(18),
        }
    }

    /// 1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6?? 4. Qxf7#
    fn scholars_mate() -> (Game, Vec<NodeId>) {
        let mut game = Game::default();
        let mut ids = vec![Game::ROOT];
        for san in ["e4", "e5", "Qh5", "Nc6", "Bc4", "Nf6", "Qxf7#"] {
            let id = game.add_san(*ids.last().unwrap(), san).unwrap();
            ids.push(id);
        }
        (game, ids)
    }

    #[test]
    fn classifies_by_the_movers_drop() {
        let (game, ids) = scholars_mate();
        let review = GameReview {
            positions: vec![
                position(ids[0], 53.0, &["e4"]),
                position(ids[1], 53.0, &["e5"]),
                position(ids[2], 52.0, &["Nf3"]),
                position(ids[3], 45.0, &["Nc6"]), // White lost 7: inaccuracy
                position(ids[4], 46.0, &["Bc4"]),
                position(ids[5], 46.0, &["g6"]),
                position(ids[6], 100.0, &["Qxf7#"]), // Black lost 54: blunder
                position(ids[7], 100.0, &[]),
            ],
        };
        let judged = judge_moves(&game, &review);
        let classes: Vec<_> = judged.iter().map(|j| j.classification).collect();
        use Classification::*;
        assert_eq!(classes, [Best, Best, Inaccuracy, Best, Best, Blunder, Best]);
        assert_eq!(judged[5].mover, Color::Black);
        assert!((judged[5].win_drop - 54.0).abs() < 1e-9);
        assert_eq!(judged[5].best_move.as_deref(), Some("g6"));
        assert!(judged[5].accuracy < 10.0);
    }

    #[test]
    fn a_non_engine_move_that_loses_little_is_good() {
        assert_eq!(classify(0.0, false), Classification::Good);
        assert_eq!(classify(4.9, false), Classification::Good);
        assert_eq!(classify(5.0, false), Classification::Inaccuracy);
        assert_eq!(classify(10.0, false), Classification::Mistake);
        assert_eq!(classify(15.0, false), Classification::Blunder);
        assert_eq!(classify(30.0, true), Classification::Best);
    }

    #[test]
    fn accuracy_curve() {
        assert!((move_accuracy(0.0) - 99.9999).abs() < 0.01);
        assert!(
            (move_accuracy(10.0) - 63.3).abs() < 0.5,
            "{}",
            move_accuracy(10.0)
        );
        assert_eq!(move_accuracy(200.0), 0.0);
    }

    #[test]
    fn summary_counts_one_colour() {
        let (game, ids) = scholars_mate();
        let review = GameReview {
            positions: vec![
                position(ids[0], 50.0, &["d4"]),
                position(ids[1], 50.0, &["c5"]),
                position(ids[2], 62.0, &["d4"]),
            ],
        };
        let judged = judge_moves(&game, &review);
        let white = summarize(&judged, Color::White);
        assert_eq!(white.good, 1);
        assert!((white.accuracy.unwrap() - move_accuracy(0.0)).abs() < 1e-9);
        let black = summarize(&judged, Color::Black);
        assert_eq!(black.mistakes, 1);
        assert_eq!(summarize(&[], Color::White).accuracy, None);
    }
}

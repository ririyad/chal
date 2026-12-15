// SPDX-License-Identifier: GPL-3.0-or-later
//! Judges each move of a reviewed game with Lichess's win-percentage model:
//! how much of the mover's winning chances the move threw away. On top of
//! that, two labels in the style of Chess.com's game review: Brilliant (a
//! sound sacrifice) and Great (the only good move).

use chal_core::{Color, Game, NodeId, Role};

use crate::facts::{MoveFacts, move_facts};
use crate::{GameReview, PositionReview};

/// Win-percentage drops at which a move becomes an inaccuracy, a mistake
/// and a blunder (CLAUDE.md).
const INACCURACY: f64 = 5.0;
const MISTAKE: f64 = 10.0;
const BLUNDER: f64 = 15.0;

/// A move this close to the engine's choice can still be brilliant.
const NEAR_BEST: f64 = 2.0;
/// Past this, the mover was already winning easily: no sacrifice is needed.
const ALREADY_WINNING: f64 = 90.0;
/// Below this after the move, the mover is worse: the sacrifice did not
/// hold up.
const STILL_FINE: f64 = 45.0;
/// The second-best move must be at least a mistake for the played move to
/// be the only good one, and leave the mover no better than this.
const ONLY_MOVE_LEFT: f64 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Classification {
    /// The best move, or nearly, that sacrifices a piece the engine says
    /// is safe to give up, when the mover was not already winning easily.
    Brilliant,
    /// The engine's first choice when every other move would have been a
    /// mistake: the only good move in the position.
    Great,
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
            Classification::Brilliant => "brilliant",
            Classification::Great => "great",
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
    pub brilliant: usize,
    pub great: usize,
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
            let base = classify(win_drop, is_best);
            let classification = match played {
                Some(san) if matches!(base, Classification::Best | Classification::Good) => {
                    let found = Found {
                        before,
                        after,
                        mover,
                        win_drop,
                        is_best,
                        san,
                    };
                    found.special(game).unwrap_or(base)
                }
                _ => base,
            };
            MoveJudgement {
                node: after.node,
                mover,
                classification,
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

/// A best or good move, with what is needed to see whether it was more.
struct Found<'a> {
    before: &'a PositionReview,
    after: &'a PositionReview,
    mover: Color,
    win_drop: f64,
    is_best: bool,
    san: &'a str,
}

impl Found<'_> {
    /// Brilliant or Great, if the move earns either.
    fn special(&self, game: &Game) -> Option<Classification> {
        let facts = move_facts(&game.node(self.before.node).position, self.san)?;
        if self.is_brilliant(&facts) {
            Some(Classification::Brilliant)
        } else if self.is_great(game, &facts) {
            Some(Classification::Great)
        } else {
            None
        }
    }

    fn win(&self, white_win: f64) -> f64 {
        match self.mover {
            Color::White => white_win,
            Color::Black => 100.0 - white_win,
        }
    }

    /// Gives up a piece (not just a pawn) that the opponent can take, yet
    /// the engine says the mover is still fine, and the mover was not
    /// already winning so easily that a sacrifice was a luxury.
    fn is_brilliant(&self, facts: &MoveFacts) -> bool {
        (self.is_best || self.win_drop < NEAR_BEST)
            && is_sacrifice(facts)
            && self.win(self.before.white_win) <= ALREADY_WINNING
            && self.win(self.after.white_win) >= STILL_FINE
    }

    /// The engine's move, when its second choice would have been a mistake
    /// and left the mover no better than slightly ahead. Mates and plain
    /// recaptures are too easy to find to count.
    fn is_great(&self, game: &Game, facts: &MoveFacts) -> bool {
        let Some(second) = self.before.second_eval else {
            return false;
        };
        let second = self.win(second.white_win_percent());
        self.is_best
            && !facts.mate
            && self.win(self.before.white_win) - second >= MISTAKE
            && second <= ONLY_MOVE_LEFT
            && !is_recapture(game, self.before, facts)
    }
}

/// The move leaves one of the mover's pieces (knight or better) where the
/// opponent can win it.
fn is_sacrifice(facts: &MoveFacts) -> bool {
    facts.hanging.iter().any(|&(role, _)| role != Role::Pawn)
}

/// The opponent's last move captured on the square this move captures on.
fn is_recapture(game: &Game, before: &PositionReview, facts: &MoveFacts) -> bool {
    if facts.captured.is_none() {
        return false;
    }
    let node = game.node(before.node);
    let (Some(played), Some(parent)) = (node.played.as_ref(), node.parent) else {
        return false;
    };
    move_facts(&game.node(parent).position, &played.san)
        .is_some_and(|last| last.captured.is_some() && last.to == facts.to)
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
            Classification::Brilliant => summary.brilliant += 1,
            Classification::Great => summary.great += 1,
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
    use chal_core::Eval;

    fn position(node: NodeId, white_win: f64, best: &[&str]) -> PositionReview {
        PositionReview {
            node,
            white_win,
            eval: None,
            best_line: best.iter().map(|m| (*m).to_owned()).collect(),
            depth: Some(18),
            second_eval: None,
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

    fn line(moves: &[&str]) -> (Game, Vec<NodeId>) {
        let mut game = Game::default();
        let mut ids = vec![Game::ROOT];
        for san in moves {
            let id = game.add_san(*ids.last().unwrap(), san).unwrap();
            ids.push(id);
        }
        (game, ids)
    }

    /// The judgement of the last move of `moves`, with White's chances
    /// `before` and `after` it, the engine's best move and its second
    /// choice's evaluation.
    fn judge_last(
        moves: &[&str],
        (before, after): (f64, f64),
        best: &str,
        second: Option<Eval>,
    ) -> Classification {
        let (game, ids) = line(moves);
        let n = ids.len();
        let mut positions: Vec<_> = ids[..n - 2]
            .iter()
            .map(|&id| position(id, 50.0, &[]))
            .collect();
        let mut last = position(ids[n - 2], before, &[best]);
        last.second_eval = second;
        positions.push(last);
        positions.push(position(ids[n - 1], after, &[]));
        let judged = judge_moves(&game, &GameReview { positions });
        judged.last().unwrap().classification
    }

    /// Legal's mate: 5. Nxe5 leaves the queen to Bxd1.
    const LEGAL: [&str; 9] = ["e4", "e5", "Nf3", "d6", "Bc4", "Bg4", "Nc3", "g6", "Nxe5"];

    #[test]
    fn a_sound_piece_sacrifice_is_brilliant() {
        use Classification::*;
        assert_eq!(judge_last(&LEGAL, (60.0, 75.0), "Nxe5", None), Brilliant);
        // Nearly the engine's move is enough.
        assert_eq!(judge_last(&LEGAL, (60.0, 59.0), "h3", None), Brilliant);
        // Not when White was already winning easily.
        assert_eq!(judge_last(&LEGAL, (95.0, 95.0), "Nxe5", None), Best);
        // Not when it leaves White worse off.
        assert_eq!(judge_last(&LEGAL, (50.0, 40.0), "h3", None), Mistake);
        assert_eq!(judge_last(&LEGAL, (44.0, 43.0), "Nxe5", None), Best);
    }

    #[test]
    fn a_pawn_sacrifice_is_not_brilliant() {
        // 3...Nd4 leaves the e5 pawn, but the knight is defended.
        let moves = ["e4", "e5", "Nf3", "Nc6", "Bc4", "Nd4"];
        assert_eq!(
            judge_last(&moves, (45.0, 45.0), "Nd4", None),
            Classification::Best
        );
    }

    #[test]
    fn the_only_good_move_is_great() {
        use Classification::*;
        // 3...g6 stops Qxf7#; anything else the engine looked at loses.
        let moves = ["e4", "e5", "Qh5", "Nc6", "Bc4", "g6"];
        let bad = Some(Eval::Centipawns(300));
        assert_eq!(judge_last(&moves, (46.0, 46.0), "g6", bad), Great);
        // Without a second line, or with a decent one, it is just best.
        assert_eq!(judge_last(&moves, (46.0, 46.0), "g6", None), Best);
        let fine = Some(Eval::Centipawns(40));
        assert_eq!(judge_last(&moves, (46.0, 46.0), "g6", fine), Best);
        // Only the engine's own move counts.
        assert_eq!(judge_last(&moves, (46.0, 47.0), "Qe7", bad), Good);
        // Winning more is not the only good move: the second choice must
        // leave the mover no better than slightly ahead.
        let still_winning = Some(Eval::Centipawns(-400));
        assert_eq!(judge_last(&moves, (2.0, 2.0), "g6", still_winning), Best);
    }

    #[test]
    fn a_plain_recapture_is_not_great() {
        let moves = ["e4", "d5", "exd5", "Qxd5"];
        let bad = Some(Eval::Centipawns(400));
        assert_eq!(
            judge_last(&moves, (52.0, 52.0), "Qxd5", bad),
            Classification::Best
        );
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

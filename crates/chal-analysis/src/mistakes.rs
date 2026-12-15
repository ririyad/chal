// SPDX-License-Identifier: GPL-3.0-or-later
//! What the review adds to the explanation of a weak move: the opponent's
//! best answer (the refutation), a mate that was missed, and what the
//! engine would have played instead.

use chal_core::{Color, Eval, Game, Position};

use crate::facts::{MoveFacts, move_facts};
use crate::{Classification, GameReview, MoveJudgement};

/// The engine's side of a weak move's story.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MistakeFacts {
    pub classification: Classification,
    pub mover: Color,
    /// The mover could have mated in this many moves before the move.
    pub missed_mate: Option<u32>,
    /// After the move, the opponent mates in this many moves.
    pub opponent_mate: Option<u32>,
    /// The opponent's best answer in SAN, and its facts.
    pub refutation: Option<(String, MoveFacts)>,
    /// What the engine preferred in SAN, and its facts.
    pub best: Option<(String, MoveFacts)>,
    /// Whether the played move left one of the mover's pieces hanging.
    pub played_hangs: bool,
}

/// The facts for a judged move, or `None` when it was not an inaccuracy,
/// mistake or blunder, or the review does not cover it.
pub fn mistake_facts(
    game: &Game,
    review: &GameReview,
    judgement: &MoveJudgement,
) -> Option<MistakeFacts> {
    if matches!(
        judgement.classification,
        Classification::Brilliant
            | Classification::Great
            | Classification::Best
            | Classification::Good
    ) {
        return None;
    }
    let index = review
        .positions
        .iter()
        .position(|p| p.node == judgement.node)?;
    let before_review = review.positions.get(index.checked_sub(1)?)?;
    let after_review = &review.positions[index];
    let node = game.node(judgement.node);
    let played = node.played.as_ref()?;
    let before = &game.node(before_review.node).position;
    let after = &node.position;
    let mover = judgement.mover;

    Some(MistakeFacts {
        classification: judgement.classification,
        mover,
        missed_mate: before_review
            .eval
            .and_then(|eval| mate_for(eval, mover))
            .filter(|_| after_review.eval.and_then(|e| mate_for(e, mover)).is_none()),
        opponent_mate: after_review.eval.and_then(|eval| mate_for(eval, !mover)),
        refutation: with_facts(after, after_review.best_move()),
        best: with_facts(before, judgement.best_move.as_deref()),
        played_hangs: move_facts(before, &played.san).is_some_and(|f| !f.hanging.is_empty()),
    })
}

fn with_facts(position: &Position, san: Option<&str>) -> Option<(String, MoveFacts)> {
    let san = san?;
    move_facts(position, san).map(|facts| (san.to_owned(), facts))
}

/// Mate in how many moves for `colour`, if the evaluation is such a mate.
fn mate_for(eval: Eval, colour: Color) -> Option<u32> {
    match (eval, colour) {
        (Eval::Mate(n), Color::White) if n > 0 => n.try_into().ok(),
        (Eval::Mate(n), Color::Black) if n < 0 => n.checked_neg()?.try_into().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use chal_core::NodeId;

    use super::*;
    use crate::{PositionReview, judge_moves};

    fn position(node: NodeId, eval: Eval, best: &[&str]) -> PositionReview {
        PositionReview {
            node,
            white_win: eval.white_win_percent(),
            eval: Some(eval),
            best_line: best.iter().map(|m| (*m).to_owned()).collect(),
            depth: Some(18),
            second_eval: None,
        }
    }

    /// 1. e4 e5 2. Nf3 Nc6 3. Nh4?? with the queen able to take on h4.
    fn hanging_knight() -> (Game, GameReview) {
        let mut game = Game::default();
        let mut ids = vec![Game::ROOT];
        for san in ["e4", "e5", "Nf3", "Nc6", "Nh4"] {
            let id = game.add_san(*ids.last().unwrap(), san).unwrap();
            ids.push(id);
        }
        let review = GameReview {
            positions: vec![
                position(ids[0], Eval::Centipawns(30), &["e4"]),
                position(ids[1], Eval::Centipawns(30), &["e5"]),
                position(ids[2], Eval::Centipawns(30), &["Nf3"]),
                position(ids[3], Eval::Centipawns(30), &["Nc6"]),
                position(ids[4], Eval::Centipawns(30), &["Bb5", "a6"]),
                position(ids[5], Eval::Centipawns(-300), &["Qxh4", "d4"]),
            ],
        };
        (game, review)
    }

    #[test]
    fn a_blunder_gets_its_refutation_and_the_better_move() {
        let (game, review) = hanging_knight();
        let judgements = judge_moves(&game, &review);
        let last = judgements.last().unwrap();
        let facts = mistake_facts(&game, &review, last).unwrap();
        assert_eq!(facts.classification, Classification::Blunder);
        assert!(facts.played_hangs);
        assert_eq!(facts.opponent_mate, None);
        let (refutation, refutation_facts) = facts.refutation.unwrap();
        assert_eq!(refutation, "Qxh4");
        assert_eq!(refutation_facts.captured, Some(chal_core::Role::Knight));
        assert_eq!(facts.best.unwrap().0, "Bb5");
    }

    #[test]
    fn good_moves_have_no_mistake_facts() {
        let (game, review) = hanging_knight();
        let judgements = judge_moves(&game, &review);
        assert_eq!(mistake_facts(&game, &review, &judgements[0]), None);
    }

    #[test]
    fn mates() {
        assert_eq!(mate_for(Eval::Mate(3), Color::White), Some(3));
        assert_eq!(mate_for(Eval::Mate(3), Color::Black), None);
        assert_eq!(mate_for(Eval::Mate(-2), Color::Black), Some(2));
        assert_eq!(mate_for(Eval::Centipawns(900), Color::White), None);
    }
}

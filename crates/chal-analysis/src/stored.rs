// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns a game review into database rows and back, so a review is run
//! once and shown again whenever the game is opened.

use chal_core::{Color, Game, NodeId};
use chal_db::StoredAnalysis;

use crate::{GameReview, PositionReview, explain_judgement, judge_moves};

/// The rows to store for `review` of `game`'s main line: each position's
/// evaluation and best line, with the judgement and explanation of the
/// move that led there.
pub fn stored_review(game: &Game, review: &GameReview, engine_id: &str) -> Vec<StoredAnalysis> {
    let judgements = judge_moves(game, review);
    review
        .positions
        .iter()
        .enumerate()
        .map(|(ply, position)| {
            let judgement = judgements.iter().find(|j| j.node == position.node);
            StoredAnalysis {
                ply: u32::try_from(ply).unwrap_or(u32::MAX),
                engine_id: engine_id.to_owned(),
                depth: position.depth.unwrap_or(0),
                eval: position.eval,
                best_line: position.best_line.clone(),
                classification: judgement.map(|j| j.classification.name().to_owned()),
                explanation: judgement.map(|j| explain_judgement(game, review, j)),
                second_eval: position.second_eval,
            }
        })
        .collect()
}

/// The review stored in `rows`, matched to `game`'s main line; `None` if
/// there are no rows or they do not fit the game (it has since changed).
pub fn review_from_stored(game: &Game, rows: &[StoredAnalysis]) -> Option<GameReview> {
    let nodes: Vec<NodeId> = std::iter::successors(Some(Game::ROOT), |&id| game.next(id)).collect();
    let fits = rows.len() == nodes.len()
        && rows
            .iter()
            .enumerate()
            .all(|(ply, row)| usize::try_from(row.ply).ok() == Some(ply));
    if rows.is_empty() || !fits {
        return None;
    }
    let positions = rows
        .iter()
        .zip(nodes)
        .map(|(row, node)| PositionReview {
            node,
            white_win: row.eval.map_or_else(
                || end_of_game_win(game, node),
                |eval| eval.white_win_percent(),
            ),
            eval: row.eval,
            best_line: row.best_line.clone(),
            depth: (row.depth > 0).then_some(row.depth),
            second_eval: row.second_eval,
        })
        .collect();
    Some(GameReview { positions })
}

/// White's chances in a position the engine was not asked about:
/// checkmate decides it, anything else (stalemate) is a draw.
fn end_of_game_win(game: &Game, node: NodeId) -> f64 {
    let position = &game.node(node).position;
    if !position.is_checkmate() {
        return 50.0;
    }
    match position.side_to_move() {
        Color::White => 0.0,
        Color::Black => 100.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chal_core::Eval;

    fn game(moves: &[&str]) -> Game {
        let mut game = Game::default();
        let mut node = Game::ROOT;
        for san in moves {
            node = game.add_san(node, san).unwrap();
        }
        game
    }

    fn position(node: usize, eval: Option<Eval>, best: &[&str]) -> PositionReview {
        PositionReview {
            node: NodeId(node),
            white_win: eval.map_or(0.0, Eval::white_win_percent),
            eval,
            best_line: best.iter().map(|m| (*m).to_owned()).collect(),
            depth: eval.map(|_| 18),
            second_eval: None,
        }
    }

    fn fools_mate() -> (Game, GameReview) {
        let game = game(&["f3", "e5", "g4", "Qh4#"]);
        let review = GameReview {
            positions: vec![
                position(0, Some(Eval::Centipawns(30)), &["e4"]),
                position(1, Some(Eval::Centipawns(-40)), &["e5"]),
                position(2, Some(Eval::Centipawns(-35)), &["d4"]),
                position(3, Some(Eval::Mate(-1)), &["Qh4#"]),
                position(4, None, &[]),
            ],
        };
        (game, review)
    }

    #[test]
    fn rows_carry_judgements_and_explanations() {
        let (game, review) = fools_mate();
        let rows = stored_review(&game, &review, "Stockfish 17");
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].classification, None);
        assert_eq!(rows[3].classification.as_deref(), Some("blunder"));
        assert_eq!(rows[4].classification.as_deref(), Some("best"));
        assert!(rows[3].explanation.as_deref().unwrap().contains("Qh4"));
        assert_eq!(rows[4].depth, 0);
        assert_eq!(rows[2].engine_id, "Stockfish 17");
    }

    #[test]
    fn a_stored_review_comes_back_the_same() {
        let (game, mut review) = fools_mate();
        review.positions[2].second_eval = Some(Eval::Centipawns(-210));
        let rows = stored_review(&game, &review, "Stockfish 17");
        let restored = review_from_stored(&game, &rows).unwrap();
        assert_eq!(restored.positions.len(), review.positions.len());
        for (a, b) in restored.positions.iter().zip(&review.positions) {
            assert_eq!(a.node, b.node);
            assert_eq!(a.eval, b.eval);
            assert_eq!(a.best_line, b.best_line);
            assert_eq!(a.second_eval, b.second_eval);
            assert!((a.white_win - b.white_win).abs() < 1e-9);
        }
    }

    #[test]
    fn rows_for_another_line_are_refused() {
        let (game, review) = fools_mate();
        let rows = stored_review(&game, &review, "Stockfish 17");
        let shorter = super::tests::game(&["f3", "e5"]);
        assert_eq!(review_from_stored(&shorter, &rows), None);
        assert_eq!(review_from_stored(&game, &[]), None);
    }
}

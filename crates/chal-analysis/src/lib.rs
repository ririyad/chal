// SPDX-License-Identifier: GPL-3.0-or-later
//! Game review for Chal: runs the engine over every position of a game and
//! turns the results into per-move judgements and plain-English
//! explanations.

mod classify;
mod export;
mod facts;
mod mistakes;
mod playout;
mod progress;
mod queue;
mod report;
mod review;
mod stored;
mod style;
mod tactics;
mod templates;

use chal_core::{Game, NodeId, Position};

pub use classify::{Classification, MoveJudgement, Summary, judge_moves, move_accuracy, summarize};
pub use export::{ExportError, ExportOptions, ReviewMark, export_game, export_games};
pub use facts::{Castle, MoveFacts, move_facts};
pub use mistakes::{MistakeFacts, mistake_facts};
pub use playout::{
    Choice, Chooser, PLAYOUT_MOVES, PlayoutEnd, PlayoutError, PlayoutMove, play_out,
};
pub use progress::{
    CHART_MONTHS, ErrorKind, Estimate, MIN_GAMES, Measure, MeasureReport, Month, NowAndBefore,
    Period, ProgressGames, ProgressReport, Verdict, progress_games,
};
pub use queue::{GameInHand, QueueError, QueueProgress, queue_engine, review_queue};
pub use report::{ClockBand, Counts, DEFAULT_GAMES, ErrorEntry, ErrorReport, Phase, error_report};
pub use review::{Evaluation, Evaluator, GameReview, PositionReview, ReviewError, review_game};
pub use stored::{review_from_stored, stored_review};
pub use style::{StyleMeasure, StyleStats, style_profile};
pub use tactics::{Tactic, Target};

/// One or two sentences on what `san` does in `before`, or `None` if the
/// move is not legal there. Needs no engine.
pub fn explain_move(before: &Position, san: &str) -> Option<String> {
    move_facts(before, san).map(|facts| templates::explain(&facts))
}

/// The explanation of the move that led to `node`; `None` for the start.
pub fn explain_node(game: &Game, node: NodeId) -> Option<String> {
    let played = game.node(node).played.as_ref()?;
    let parent = game.node(node).parent?;
    explain_move(&game.node(parent).position, &played.san)
}

/// The full explanation of a reviewed move: what it did, and for an
/// inaccuracy, mistake or blunder, the refutation and the better move;
/// for a brilliant or great move, what made it so.
pub fn explain_judgement(game: &Game, review: &GameReview, judgement: &MoveJudgement) -> String {
    let mut text = explain_node(game, judgement.node).unwrap_or_default();
    if let Some(facts) = mistake_facts(game, review, judgement) {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&templates::explain_mistake(&facts));
    }
    let extra = match judgement.classification {
        Classification::Brilliant => {
            brilliant_facts(game, judgement.node).map(|facts| templates::explain_brilliant(&facts))
        }
        Classification::Great => Some(templates::explain_great()),
        _ => None,
    };
    if let Some(extra) = extra {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&extra);
    }
    text
}

fn brilliant_facts(game: &Game, node: NodeId) -> Option<MoveFacts> {
    let played = game.node(node).played.as_ref()?;
    let parent = game.node(node).parent?;
    move_facts(&game.node(parent).position, &played.san)
}

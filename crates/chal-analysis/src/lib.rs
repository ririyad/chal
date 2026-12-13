// SPDX-License-Identifier: GPL-3.0-or-later
//! Game review for Chal: runs the engine over every position of a game and
//! turns the results into per-move judgements.

mod review;

pub use review::{Evaluation, Evaluator, GameReview, PositionReview, ReviewError, review_game};

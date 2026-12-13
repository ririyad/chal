// SPDX-License-Identifier: GPL-3.0-or-later
//! PGN reading for Chal, built on the streaming [`pgn_reader`].
//!
//! Reading is tolerant: a game that cannot be read is reported with its
//! number and reason, and reading carries on with the next game.

mod game_reader;
mod summary;

pub use game_reader::{read_game_at, read_games};
pub use summary::{GameError, GameSummary, read_summaries};

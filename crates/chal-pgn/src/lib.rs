// SPDX-License-Identifier: GPL-3.0-or-later
//! PGN reading and writing for Chal, built on the streaming [`pgn_reader`].
//!
//! Reading is tolerant: a game that cannot be read is reported with its
//! number and reason, and reading carries on with the next game.

mod commands;
mod game_reader;
mod summary;
mod text;
mod writer;

pub use game_reader::{read_game_at, read_games};
pub use summary::{GameError, GameSummary, read_summaries};
pub use writer::write_game;

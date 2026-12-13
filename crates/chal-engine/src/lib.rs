// SPDX-License-Identifier: GPL-3.0-or-later
//! Talks to UCI chess engines such as Stockfish: starts the process, sends
//! commands and parses what it prints.

mod process;
mod uci;

pub use process::{Engine, EngineError, Limit};
pub use uci::{BestMove, Bound, EngineLine, Info, Score, parse_line};

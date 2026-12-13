// SPDX-License-Identifier: GPL-3.0-or-later
//! Talks to UCI chess engines such as Stockfish: starts the process, sends
//! commands and parses what it prints.

mod detect;
mod process;
mod uci;

pub use detect::{FoundEngine, VerifyError, candidates_in, find_stockfish, verify};
pub use process::{Engine, EngineError, Limit};
pub use uci::{BestMove, Bound, EngineLine, Info, Score, parse_line};

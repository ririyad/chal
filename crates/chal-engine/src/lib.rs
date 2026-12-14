// SPDX-License-Identifier: GPL-3.0-or-later
//! Talks to UCI chess engines such as Stockfish: starts the process, sends
//! commands and parses what it prints.

mod detect;
mod download;
mod process;
mod uci;

pub use detect::{FoundEngine, VerifyError, candidates_in, find_stockfish, verify};
pub use download::{
    DownloadError, STOCKFISH_RELEASE, StockfishAsset, download_stockfish, engine_version,
    latest_stockfish_release, release_version,
};
pub use process::{Engine, EngineError, Limit};
pub use uci::{BestMove, Bound, EngineLine, Info, Score, parse_line};

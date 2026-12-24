// SPDX-License-Identifier: GPL-3.0-or-later
//! A scripted UCI engine for Chal's tests. It plays no chess: it answers the
//! handshake and prints a fixed search for any position.
//!
//! Modes (first argument): none for normal behaviour, `silent` never sends
//! `uciok`, `crash` exits when asked to search, `other` gives a name that
//! is not Stockfish, `mate` plays the fool's mate from the start position by
//! counting the moves it is sent.

use std::io::{self, BufRead, Write};

const FOOLS_MATE: [&str; 4] = ["f2f3", "e7e5", "g2g4", "d8h4"];

fn main() -> io::Result<()> {
    // The mode can also come from the program's own name, so a test can
    // copy this binary to "stockfish-other" and run it without arguments.
    let own_name = std::env::args().next().unwrap_or_default();
    let mode = std::env::args().nth(1).unwrap_or_else(|| {
        if own_name.contains("other") {
            "other".into()
        } else {
            String::new()
        }
    });
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    let mut multipv = 1;
    let mut searching_infinite = false;
    let mut moves_sent = 0;

    for line in stdin.lock().lines() {
        let line = line?;
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["uci"] if mode == "silent" => {}
            ["uci"] => {
                if mode == "other" {
                    writeln!(out, "id name Other Engine 1.0")?;
                } else {
                    writeln!(out, "id name Stockfish 17 (fake)")?;
                }
                writeln!(out, "id author Chal tests")?;
                writeln!(out, "option name MultiPV type spin default 1 min 1 max 500")?;
                writeln!(out, "uciok")?;
            }
            ["isready"] => writeln!(out, "readyok")?,
            ["setoption", "name", "MultiPV", "value", value] => {
                multipv = value.parse().unwrap_or(1);
            }
            ["position", rest @ ..] => {
                let moves = rest.iter().skip_while(|&&word| word != "moves").skip(1);
                moves_sent = moves.count();
            }
            ["go", ..] if mode == "crash" => return Ok(()),
            ["go", ..] if mode == "mate" => {
                let best = FOOLS_MATE.get(moves_sent).unwrap_or(&"(none)");
                writeln!(out, "info depth 1 score cp -50 pv {best}")?;
                writeln!(out, "bestmove {best}")?;
            }
            ["go", rest @ ..] => {
                writeln!(out, "info string fake search")?;
                for depth in 1..=2 {
                    for pv in 1..=multipv {
                        let cp = 30 - 10 * pv;
                        writeln!(
                            out,
                            "info depth {depth} multipv {pv} score cp {cp} nodes 100 nps 1000 pv e2e4 e7e5"
                        )?;
                    }
                }
                if rest.contains(&"infinite") {
                    searching_infinite = true;
                } else {
                    writeln!(out, "bestmove e2e4 ponder e7e5")?;
                }
            }
            ["stop"] if searching_infinite => {
                searching_infinite = false;
                writeln!(out, "bestmove e2e4 ponder e7e5")?;
            }
            ["quit"] => return Ok(()),
            _ => {}
        }
        out.flush()?;
    }
    Ok(())
}

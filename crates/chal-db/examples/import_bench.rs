// SPDX-License-Identifier: GPL-3.0-or-later
//! Times a large import: `cargo run --release -p chal-db --example
//! import_bench -- 100000` writes that many random 80-ply games to a
//! temporary PGN file and imports them into a new database.

// A developer tool, not library code: failing loudly is what we want.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::ops::ControlFlow;
use std::time::Instant;

use chal_db::Database;
use shakmaty::san::SanPlus;
use shakmaty::{Chess, Position};

fn main() {
    let games: usize = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_000);
    let dir = tempfile::tempdir().unwrap();
    let pgn_path = dir.path().join("bench.pgn");
    let mut pgn = String::new();
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    for n in 0..games {
        write!(pgn, "[Event \"Bench\"]\n[White \"W{}\"]\n[Black \"B{}\"]\n[Result \"*\"]\n[WhiteElo \"2500\"]\n[TimeControl \"5400+30\"]\n\n", n % 997, n % 991).unwrap();
        let mut position = Chess::default();
        for ply in 0..80 {
            let moves = position.legal_moves();
            if moves.is_empty() {
                break;
            }
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let m = moves[(seed % moves.len() as u64) as usize];
            let san = SanPlus::from_move_and_play_unchecked(&mut position, m);
            if ply % 2 == 0 {
                write!(pgn, "{}. ", ply / 2 + 1).unwrap();
            }
            write!(pgn, "{san} ").unwrap();
        }
        pgn.push_str("*\n\n");
    }
    std::fs::write(&pgn_path, &pgn).unwrap();
    println!("{games} games, {} MB", pgn.len() / 1_000_000);

    let mut db = Database::open(&dir.path().join("bench.chal.sqlite")).unwrap();
    let start = Instant::now();
    let file = std::io::BufReader::new(std::fs::File::open(&pgn_path).unwrap());
    let report = db
        .import_pgn_bulk(file, |_| ControlFlow::Continue(()))
        .unwrap();
    let seconds = start.elapsed().as_secs_f64();
    println!(
        "added {} (skipped {}) in {seconds:.1} s: {:.0} games/s",
        report.added,
        report.skipped.len(),
        report.added as f64 / seconds
    );
}

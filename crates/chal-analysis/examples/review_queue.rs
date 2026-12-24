// SPDX-License-Identifier: GPL-3.0-or-later
//! Reviews the games of a PGN file with a real engine, in a database of its
//! own (run it again to go on after stopping it):
//!
//! `cargo run --release -p chal-analysis --example review_queue -- STOCKFISH GAMES.pgn NEW.sqlite [ENGINES] [GAMES]`

use std::fs::File;
use std::ops::ControlFlow;
use std::path::Path;
use std::time::{Duration, Instant};

use chal_analysis::{queue_engine, review_queue};
use chal_db::{Database, GameFilter, SortBy};
use chal_engine::Limit;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [engine, pgn, database, rest @ ..] = args.as_slice() else {
        return Err("give an engine, a PGN file and a database to create".into());
    };
    let number = |at: usize| rest.get(at).and_then(|text| text.parse::<usize>().ok());
    let engines = number(0).unwrap_or(2);
    let games = number(1).unwrap_or(usize::MAX);

    let mut db = Database::open(Path::new(database))?;
    db.import_pgn(File::open(pgn)?, |_| ControlFlow::Continue(()))?;
    if db.review_queue()?.waiting == 0 {
        let (listed, _) = db.find_games(&GameFilter::default(), SortBy::NEWEST, games)?;
        let ids: Vec<i64> = listed.iter().map(|game| game.id).collect();
        db.queue_reviews(&ids)?;
    }
    println!("{:?}", db.review_queue()?);

    let limit = Limit {
        depth: Some(18),
        movetime: Some(Duration::from_secs(1)),
    };
    let began = Instant::now();
    let start = || queue_engine(Path::new(engine), 32);
    let end = review_queue(&mut db, engines, start, limit, |progress| {
        if let Some(id) = progress.saved {
            let left = progress.time_left.map(|left| left.as_secs());
            let waiting = progress.waiting;
            println!("game {id} saved, {waiting} waiting, {left:?} s left");
        }
        ControlFlow::Continue(())
    })?;
    println!("{end:?} in {:.1} s", began.elapsed().as_secs_f64());
    Ok(())
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Tries a client against the real site, without storing anything:
//!
//! `cargo run -p chal-sync --example sync_check -- lichess NAME [SINCE] [BATCHES]`
//!
//! SINCE is a Unix time in seconds (0 for everything).

use std::ops::ControlFlow;

use chal_sync::{Cursor, Site, Update, Web, sync_account};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let site = match args.first().map(String::as_str) {
        Some("lichess") => Site::Lichess,
        _ => Site::ChessCom,
    };
    let name = args.get(1).map_or("", String::as_str);
    let number = |at: usize| args.get(at).and_then(|text| text.parse::<i64>().ok());
    let since = number(2).unwrap_or(0);
    let mut left = number(3).unwrap_or(3);
    let cursors: Vec<Cursor> = site
        .streams()
        .iter()
        .filter(|_| since > 0)
        .map(|stream| Cursor {
            stream,
            time: since,
        })
        .collect();
    let result = sync_account(&Web::new(), site, name, &cursors, &mut |update| {
        match update {
            Update::Waiting { seconds } => println!("waiting, {seconds} s left"),
            Update::Receiving { games } => println!("{games} games received"),
            Update::Games(batch) => {
                println!(
                    "{} games, {} unreadable, cursor {:?}, months {:?}",
                    batch.games.len(),
                    batch.unreadable.len(),
                    batch.cursor,
                    batch.months
                );
                for error in batch.unreadable.iter().take(3) {
                    println!("  {error}");
                }
                if let Some(last) = batch.games.last() {
                    println!("  last: {} {:?}", last.source_id, last.game.tags);
                }
                left -= 1;
            }
        }
        if left > 0 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    });
    println!("{result:?}");
}

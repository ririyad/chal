// SPDX-License-Identifier: GPL-3.0-or-later
//! Lichess: the public games export, `GET /api/games/user/{username}`, as
//! PGN with clocks, evals and openings.
//!
//! Games come oldest first in pages, each asking for games since the last
//! one, so a sync can stop anywhere and carry on later.

use chal_core::Game;
use chal_pgn::read_games;

use crate::time::{DAY, started_at};
use crate::{Batch, Cursor, Halt, Job, SyncError, SyncedGame, Update, has_moves};

/// Games per request.
const PAGE: usize = 300;
/// Games between two progress updates; about a second's worth.
const STEP: usize = 25;
/// The oldest `since` Lichess accepts, in milliseconds.
const FIRST_GAME_MS: i64 = 1_356_998_400_070;

/// Games are listed by when they started but only once finished, so each
/// sync looks back far enough to find those that were still going on.
struct Stream {
    name: &'static str,
    /// Lichess's names for the speeds; this leaves out the variants.
    speeds: &'static str,
    look_back: i64,
}

const STREAMS: [Stream; 2] = [
    Stream {
        name: "lichess",
        speeds: "ultraBullet,bullet,blitz,rapid,classical",
        look_back: DAY,
    },
    Stream {
        name: "lichess-correspondence",
        speeds: "correspondence",
        look_back: 365 * DAY,
    },
];

pub fn sync(job: &mut Job<'_>) -> Result<(), Halt> {
    for stream in &STREAMS {
        sync_stream(job, stream)?;
    }
    Ok(())
}

fn sync_stream(job: &mut Job<'_>, stream: &Stream) -> Result<(), Halt> {
    let mut newest = job.cursor(stream.name);
    let mut since = newest.map(|time| time - stream.look_back);
    loop {
        let page = fetch_page(job, stream, since)?;
        newest = newest.max(page.last_start);
        job.update(Update::Games(Batch {
            games: page.games,
            unreadable: page.unreadable,
            cursor: newest.map(|time| Cursor {
                stream: stream.name,
                time,
            }),
            months: None,
        }))?;
        let Some(last) = page.last_start.filter(|_| page.count >= PAGE) else {
            return Ok(());
        };
        // The next page repeats the last game, unless a page full of games
        // from one second would then come again for ever.
        since = Some(match since {
            Some(before) if last <= before => before + 1,
            _ => last,
        });
    }
}

#[derive(Default)]
struct Page {
    games: Vec<SyncedGame>,
    unreadable: Vec<chal_pgn::GameError>,
    /// Games received, readable or not.
    count: usize,
    last_start: Option<i64>,
}

fn fetch_page(job: &mut Job<'_>, stream: &Stream, since: Option<i64>) -> Result<Page, Halt> {
    let mut url = format!(
        "https://lichess.org/api/games/user/{}?perfType={}&sort=dateAsc&max={PAGE}&clocks=true&evals=true&opening=true",
        job.username, stream.speeds
    );
    if let Some(since) = since {
        let since = (since * 1000).max(FIRST_GAME_MS);
        url.push_str(&format!("&since={since}"));
    }
    let reply = job.get(&url, "application/x-chess-pgn")?;
    match reply.status {
        200 => {}
        404 => return Err(job.unknown_player().into()),
        status => {
            return Err(SyncError::Status {
                site: job.site,
                status,
            }
            .into());
        }
    }
    let mut page = Page::default();
    for item in read_games(reply.body) {
        let item = item.map_err(|error| SyncError::Unreachable {
            site: job.site,
            reason: error.to_string(),
        })?;
        page.count += 1;
        if page.count.is_multiple_of(STEP) {
            job.update(Update::Receiving { games: page.count })?;
        }
        match item {
            Ok(game) => {
                page.last_start = page.last_start.max(started_at(&game));
                // A game that ended before the first move says nothing.
                if let Some(source_id) = game_id(&game).filter(|_| has_moves(&game)) {
                    page.games.push(SyncedGame { game, source_id });
                }
            }
            Err(error) => page.unreadable.push(error),
        }
    }
    // Lichess answers 200 before it knows how the export goes, so anything
    // that is not a game would otherwise pass for "no new games".
    if page.count > 0 && page.games.is_empty() && page.last_start.is_none() {
        return Err(job.bad_answer("no games in the export").into());
    }
    Ok(page)
}

/// The `GameId` tag, or the id in the game's address
/// (`lichess.org/q7ZvsdUF`, since 2026 also `lichess.org/game/q7ZvsdUF`).
fn game_id(game: &Game) -> Option<String> {
    let id = game.tag("GameId").or_else(|| {
        game.tag("Site")?
            .strip_prefix("https://lichess.org/")
            .map(|path| path.strip_prefix("game/").unwrap_or(path))
            .and_then(|path| path.split(['/', '?', '#']).next())
    })?;
    (!id.is_empty()).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;
    use std::time::Duration;

    use super::*;
    use crate::testing::{FakeNet, ids, run};
    use crate::{Outcome, Site, sync_account};

    const GAMES: &str = include_str!("../tests/fixtures/lichess_games.pgn");
    const CORRESPONDENCE: &str = include_str!("../tests/fixtures/lichess_correspondence.pgn");

    fn cursor(stream: &'static str, time: i64) -> Cursor {
        Cursor { stream, time }
    }

    /// `count` one-move games, a second apart from midnight on `day`.
    fn page_of(count: usize, day: &str) -> String {
        (0..count)
            .map(|n| {
                format!(
                    "[Site \"https://lichess.org/g{n:07}\"]\n[GameId \"g{n:07}\"]\n\
                     [UTCDate \"{day}\"]\n[UTCTime \"00:{:02}:{:02}\"]\n\n1. e4 *\n\n",
                    n / 60,
                    n % 60
                )
            })
            .collect()
    }

    #[test]
    fn the_first_sync_downloads_everything() {
        let net = FakeNet::default()
            .answer(200, GAMES)
            .answer(200, CORRESPONDENCE);
        let (batches, result) = run(&net, Site::Lichess, &[]);
        assert_eq!(result.unwrap(), Outcome::Finished);
        assert_eq!(ids(&batches), ["q7ZvsdUF", "iet0Heir", "c0rrGame"]);
        // The first fixture has a game that was given up before a move.
        let first = &batches[0].games[0].game;
        assert_eq!(first.tag("Opening"), Some("Italian Game"));
        let e4 = first.next(Game::ROOT).unwrap();
        assert_eq!(first.node(e4).clock, Some(Duration::from_secs(300)));
        assert!(first.node(e4).eval.is_some());
        assert_eq!(
            batches[0].cursor,
            Some(cursor("lichess", 1_796_157_400)),
            "the newest start, also of a game left out"
        );
        let streams: Vec<&str> = batches
            .iter()
            .filter_map(|batch| batch.cursor.as_ref())
            .map(|cursor| cursor.stream)
            .collect();
        assert_eq!(streams, Site::Lichess.streams());

        let asked = net.asked();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].starts_with("https://lichess.org/api/games/user/Rook_Fan?perfType=ultra"));
        assert!(asked[0].contains("sort=dateAsc"));
        assert!(asked.iter().all(|url| !url.contains("since")));
    }

    #[test]
    fn the_id_is_found_in_both_forms_of_the_address() {
        for site in [
            "https://lichess.org/abcd1234",
            "https://lichess.org/game/abcd1234",
        ] {
            let pgn = format!("[Site \"{site}\"]\n\n1. e4 *\n");
            let game = read_games(pgn.as_bytes()).next().unwrap().unwrap().unwrap();
            assert_eq!(game_id(&game).as_deref(), Some("abcd1234"));
        }
    }

    #[test]
    fn a_later_sync_asks_only_for_newer_games_with_some_overlap() {
        let net = FakeNet::default().answer(200, "").answer(200, "");
        let known = [
            cursor("lichess", 1_800_000_000),
            cursor("lichess-correspondence", 1_300_000_000),
        ];
        let (batches, result) = run(&net, Site::Lichess, &known);
        assert_eq!(result.unwrap(), Outcome::Finished);
        assert!(ids(&batches).is_empty());
        // Nothing new: the cursor stays where it was.
        assert_eq!(batches[0].cursor.as_ref(), Some(&known[0]));
        let asked = net.asked();
        assert!(asked[0].ends_with("&since=1799913600000"), "{}", asked[0]);
        assert!(asked[1].ends_with("&since=1356998400070"), "{}", asked[1]);
    }

    #[test]
    fn full_pages_are_followed_by_the_next() {
        let net = FakeNet::default()
            .answer(200, &page_of(PAGE, "2026.01.01"))
            .answer(200, &page_of(2, "2026.01.02"))
            .answer(200, "");
        let (batches, result) = run(&net, Site::Lichess, &[]);
        assert_eq!(result.unwrap(), Outcome::Finished);
        assert_eq!(batches[0].games.len(), PAGE);
        assert_eq!(batches[1].games.len(), 2);
        // 2026-01-01 00:04:59, the last game of the first page.
        assert!(net.asked()[1].ends_with("&since=1767225899000"));
    }

    #[test]
    fn a_page_of_games_from_one_second_does_not_repeat_for_ever() {
        let same: String = page_of(1, "2026.01.01").repeat(PAGE);
        let net = FakeNet::default()
            .answer(200, &same)
            .answer(200, &same)
            .answer(200, "")
            .answer(200, "");
        let (_, result) = run(&net, Site::Lichess, &[]);
        assert_eq!(result.unwrap(), Outcome::Finished);
        assert!(net.asked()[2].ends_with("&since=1767225601000"));
    }

    #[test]
    fn a_lost_connection_hands_over_nothing_from_that_page() {
        let half = &GAMES[..GAMES.len() - 40];
        let net = FakeNet::default().answer_cut_off(half);
        let (batches, result) = run(&net, Site::Lichess, &[]);
        assert!(matches!(result, Err(SyncError::Unreachable { .. })));
        assert!(batches.is_empty());
    }

    #[test]
    fn waits_a_minute_when_asked_to_slow_down() {
        let net = FakeNet::default()
            .answer(429, "")
            .answer(200, GAMES)
            .answer(200, "");
        let (batches, result) = run(&net, Site::Lichess, &[]);
        assert_eq!(result.unwrap(), Outcome::Finished);
        assert_eq!(ids(&batches).len(), 2);
        assert_eq!(net.slept.get(), Duration::from_secs(60));
        assert_eq!(net.asked()[0], net.asked()[1]);
    }

    #[test]
    fn can_be_stopped_while_waiting() {
        let net = FakeNet::default().answer(429, "");
        let result = sync_account(
            &net,
            Site::Lichess,
            "Rook_Fan",
            &[],
            &mut |update| match update {
                Update::Waiting { seconds: 58 } => ControlFlow::Break(()),
                _ => ControlFlow::Continue(()),
            },
        );
        assert_eq!(result.unwrap(), Outcome::Stopped);
        assert_eq!(net.slept.get(), Duration::from_secs(2));
    }

    #[test]
    fn can_be_stopped_within_a_page() {
        let net = FakeNet::default().answer(200, &page_of(PAGE, "2026.01.01"));
        let mut batches = 0;
        let result = sync_account(&net, Site::Lichess, "Rook_Fan", &[], &mut |update| {
            batches += usize::from(matches!(update, Update::Games(_)));
            match update {
                Update::Receiving { games: 50 } => ControlFlow::Break(()),
                _ => ControlFlow::Continue(()),
            }
        });
        assert_eq!(result.unwrap(), Outcome::Stopped);
        assert_eq!(batches, 0);
    }

    #[test]
    fn unknown_players_and_other_errors_are_told_apart() {
        let net = FakeNet::default().answer(404, "");
        let (_, result) = run(&net, Site::Lichess, &[]);
        assert!(matches!(result, Err(SyncError::UnknownPlayer { .. })));
        let net = FakeNet::default().answer(503, "");
        let (_, result) = run(&net, Site::Lichess, &[]);
        assert!(matches!(result, Err(SyncError::Status { status: 503, .. })));
        let net = FakeNet::default().answer(200, "<html>Down for maintenance</html>");
        let (_, result) = run(&net, Site::Lichess, &[]);
        assert!(result.is_err());
    }
}

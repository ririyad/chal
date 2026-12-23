// SPDX-License-Identifier: GPL-3.0-or-later
//! Chess.com: the Published-Data API's monthly archives.
//!
//! The months are asked for as JSON, whose games carry the PGN along with
//! their address and rules, which the PGN download does not promise.

use std::io::Read;

use chal_pgn::{GameError, read_games};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::time::{DAY, month_end};
use crate::{Batch, Cursor, Halt, Job, SyncError, SyncedGame, Update, has_moves};

const API: &str = "https://api.chess.com/pub/player";
const STREAM: &str = "chesscom";
/// More than any month of games; stops a runaway answer.
const MAX_ANSWER: u64 = 512 * 1024 * 1024;

#[derive(Deserialize)]
struct Archives {
    archives: Vec<String>,
}

#[derive(Deserialize)]
struct Month {
    games: Vec<ApiGame>,
}

#[derive(Deserialize)]
struct ApiGame {
    url: String,
    uuid: Option<String>,
    /// `chess` for standard chess; variants have their own names.
    rules: String,
    end_time: i64,
    /// Missing for some games that were given up at once.
    pgn: Option<String>,
}

pub fn sync(job: &mut Job<'_>) -> Result<(), Halt> {
    let known = job.cursor(STREAM);
    // Chess.com's names are the same in any case, but its addresses are in
    // lower case and others are redirected.
    let player = format!("{API}/{}/games", job.username.to_ascii_lowercase());
    let archives: Archives =
        get_json(job, &format!("{player}/archives"))?.ok_or_else(|| job.unknown_player())?;
    let mut months: Vec<(i64, i64)> = archives
        .archives
        .iter()
        .filter_map(|url| year_and_month(url))
        .filter(|&(year, month)| is_due(known, year, month))
        .collect();
    months.sort_unstable();

    let mut newest = known;
    for (index, (year, month)) in months.iter().enumerate() {
        let answer: Option<Month> = get_json(job, &format!("{player}/{year}/{month:02}"))?;
        let mut batch = read_month(job, answer.map_or_else(Vec::new, |month| month.games))?;
        newest = newest.max(batch.cursor.map(|cursor| cursor.time));
        batch.cursor = newest.map(|time| Cursor {
            stream: STREAM,
            time,
        });
        batch.months = Some((index + 1, months.len()));
        job.update(Update::Games(batch))?;
    }
    Ok(())
}

/// Whether a month can have games newer than `known`. The day's margin is
/// for months that do not turn over at midnight UTC.
fn is_due(known: Option<i64>, year: i64, month: i64) -> bool {
    known.is_none_or(|time| month_end(year, month) > time - DAY)
}

/// The end of an archive's address, `.../games/2026/12`.
fn year_and_month(url: &str) -> Option<(i64, i64)> {
    let mut parts = url.rsplit('/');
    let month = parts.next()?.parse().ok()?;
    let year = parts.next()?.parse().ok()?;
    ((1..=12).contains(&month) && (1990..=9999).contains(&year)).then_some((year, month))
}

/// Asks for JSON; `None` when Chess.com has nothing there.
fn get_json<T: DeserializeOwned>(job: &mut Job<'_>, url: &str) -> Result<Option<T>, Halt> {
    let reply = job.get(url, "application/json")?;
    match reply.status {
        200 => {}
        404 | 410 => return Ok(None),
        status => {
            return Err(SyncError::Status {
                site: job.site,
                status,
            }
            .into());
        }
    }
    let mut text = Vec::new();
    reply
        .body
        .take(MAX_ANSWER)
        .read_to_end(&mut text)
        .map_err(|error| SyncError::Unreachable {
            site: job.site,
            reason: error.to_string(),
        })?;
    let answer = serde_json::from_slice(&text).map_err(|error| job.bad_answer(error))?;
    Ok(Some(answer))
}

fn read_month(job: &Job<'_>, mut answer: Vec<ApiGame>) -> Result<Batch, SyncError> {
    answer.sort_by_key(|game| game.end_time);
    let mut batch = Batch {
        games: Vec::new(),
        unreadable: Vec::new(),
        cursor: answer.last().map(|game| Cursor {
            stream: STREAM,
            time: game.end_time,
        }),
        months: None,
    };
    let standard = answer.iter().filter(|game| game.rules == "chess");
    for (index, api_game) in standard.enumerate() {
        let Some(pgn) = &api_game.pgn else { continue };
        let read = read_games(pgn.as_bytes()).next();
        match read.transpose().map_err(|error| job.bad_answer(error))? {
            Some(Ok(game)) if has_moves(&game) => batch.games.push(SyncedGame {
                game,
                source_id: game_id(api_game).to_owned(),
            }),
            Some(Err(error)) => batch.unreadable.push(GameError {
                number: index + 1,
                reason: format!("{} ({})", error.reason, api_game.url),
            }),
            _ => {}
        }
    }
    Ok(batch)
}

/// The game's `uuid`. Without one, `live/123` of its address
/// `https://www.chess.com/game/live/123`; the PGN's `Link` tag has begun to
/// use the uuid there, so the number may not last.
fn game_id(game: &ApiGame) -> &str {
    game.uuid.as_deref().unwrap_or_else(|| {
        let url = game.url.as_str();
        url.split_once("/game/").map_or(url, |(_, id)| id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeNet, ids, run};
    use crate::{Outcome, Site};

    const ARCHIVES: &str = include_str!("../tests/fixtures/chesscom_archives.json");
    const NOVEMBER: &str = include_str!("../tests/fixtures/chesscom_2026_11.json");
    const DECEMBER: &str = include_str!("../tests/fixtures/chesscom_2026_12.json");

    fn cursor(time: i64) -> Cursor {
        Cursor {
            stream: STREAM,
            time,
        }
    }

    #[test]
    fn the_first_sync_downloads_every_month_in_order() {
        let net = FakeNet::default()
            .answer(200, ARCHIVES)
            .answer(200, NOVEMBER)
            .answer(200, DECEMBER);
        let (batches, result) = run(&net, Site::ChessCom, &[]);
        assert_eq!(result.unwrap(), Outcome::Finished);
        // Sorted by when they ended, without the Chess960 game and the one
        // that has no moves.
        assert_eq!(
            ids(&batches),
            [
                "live/1001",
                "804c837c-ed98-11f1-961a-f1d1c101000b",
                "live/1005"
            ]
        );
        assert_eq!(batches[0].months, Some((1, 2)));
        assert_eq!(batches[1].months, Some((2, 2)));
        assert_eq!(batches[0].cursor, Some(cursor(1_795_000_000)));
        assert_eq!(batches[1].cursor, Some(cursor(1_796_200_000)));
        let game = &batches[0].games[0].game;
        assert_eq!(game.tag("ECO"), Some("B01"));
        let e4 = game.next(chal_core::Game::ROOT).unwrap();
        assert_eq!(
            game.node(e4).clock,
            Some(std::time::Duration::from_millis(179_900))
        );
        assert_eq!(
            net.asked(),
            [
                "https://api.chess.com/pub/player/rook_fan/games/archives",
                "https://api.chess.com/pub/player/rook_fan/games/2026/11",
                "https://api.chess.com/pub/player/rook_fan/games/2026/12",
            ]
        );
    }

    #[test]
    fn a_later_sync_downloads_only_the_months_since() {
        let net = FakeNet::default()
            .answer(200, ARCHIVES)
            .answer(200, DECEMBER);
        // 2026-12-05.
        let (batches, result) = run(&net, Site::ChessCom, &[cursor(1_796_428_800)]);
        assert_eq!(result.unwrap(), Outcome::Finished);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].cursor, Some(cursor(1_796_428_800)));
        assert!(net.asked()[1].ends_with("/2026/12"));
    }

    #[test]
    fn a_failing_month_keeps_the_months_before_it() {
        let net = FakeNet::default()
            .answer(200, ARCHIVES)
            .answer(200, NOVEMBER)
            .answer(500, "");
        let (batches, result) = run(&net, Site::ChessCom, &[]);
        assert!(matches!(result, Err(SyncError::Status { status: 500, .. })));
        assert_eq!(ids(&batches), ["live/1001"]);
        assert_eq!(batches[0].cursor, Some(cursor(1_795_000_000)));
    }

    #[test]
    fn unknown_players_and_strange_answers_are_errors() {
        let net = FakeNet::default().answer(404, r#"{"code":0,"message":"not found"}"#);
        let (_, result) = run(&net, Site::ChessCom, &[]);
        assert!(matches!(result, Err(SyncError::UnknownPlayer { .. })));
        let net = FakeNet::default().answer(200, "<html>");
        let (_, result) = run(&net, Site::ChessCom, &[]);
        assert!(matches!(result, Err(SyncError::BadAnswer { .. })));
    }

    #[test]
    fn a_player_without_games_is_fine() {
        let net = FakeNet::default().answer(200, r#"{"archives":[]}"#);
        let (batches, result) = run(&net, Site::ChessCom, &[]);
        assert_eq!(result.unwrap(), Outcome::Finished);
        assert!(batches.is_empty());
    }

    #[test]
    fn months_are_due_until_a_day_after_they_end() {
        // 2026-12-01 12:00 and 2026-12-03.
        assert!(is_due(Some(1_796_126_400), 2026, 11));
        assert!(!is_due(Some(1_796_256_000), 2026, 11));
        assert!(is_due(None, 2010, 1));
        assert_eq!(year_and_month("https://x/games/2026/02"), Some((2026, 2)));
        assert_eq!(year_and_month("https://x/games/2026/13"), None);
    }
}

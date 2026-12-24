// SPDX-License-Identifier: GPL-3.0-or-later
//! Listing a database's games with filters and a sort order.

use chal_core::Color;
use rusqlite::types::Value;
use rusqlite::{Row, params_from_iter};

use crate::import::zobrist_key;
use crate::{Database, QueueState, Result};

/// How fast a game was played, from its `TimeControl` tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    Bullet,
    Blitz,
    Rapid,
    Classical,
    Correspondence,
}

impl Speed {
    pub const ALL: [Speed; 5] = [
        Speed::Bullet,
        Speed::Blitz,
        Speed::Rapid,
        Speed::Classical,
        Speed::Correspondence,
    ];

    /// Reads tags like `300+3` (seconds plus increment) or `1/259200`
    /// (correspondence). Lichess's rule: base plus 40 times the increment.
    /// Lichess writes correspondence as `3 days per move`.
    /// Must match `migrations/0002_speed.sql` and `0005_sync.sql`.
    pub fn from_time_control(tc: &str) -> Option<Speed> {
        if tc.contains('/') || tc.ends_with("per move") {
            return Some(Speed::Correspondence);
        }
        let (base, increment) = tc.split_once('+').unwrap_or((tc, "0"));
        let base: u64 = base.parse().ok()?;
        let increment: u64 = increment.parse().ok()?;
        let estimate = base + 40 * increment;
        Some(match estimate {
            0..180 => Speed::Bullet,
            180..480 => Speed::Blitz,
            480..1500 => Speed::Rapid,
            _ => Speed::Classical,
        })
    }

    /// The name stored in the `speed` column.
    pub fn name(self) -> &'static str {
        match self {
            Speed::Bullet => "bullet",
            Speed::Blitz => "blitz",
            Speed::Rapid => "rapid",
            Speed::Classical => "classical",
            Speed::Correspondence => "correspondence",
        }
    }
}

/// A chess site with its own ratings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GameSite {
    Lichess,
    ChessCom,
}

impl GameSite {
    /// From a game's `source`, or for an imported PGN from its Site tag:
    /// Lichess writes the game's address there, Chess.com its own name.
    fn of(source: &str, site: &str) -> Option<GameSite> {
        let site = site.to_lowercase();
        if source == "lichess" || site.contains("lichess.org") {
            Some(GameSite::Lichess)
        } else if source == "chesscom" || site.contains("chess.com") {
            Some(GameSite::ChessCom)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            GameSite::Lichess => "Lichess",
            GameSite::ChessCom => "Chess.com",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameResult {
    WhiteWins,
    BlackWins,
    Draw,
}

impl GameResult {
    fn tag(self) -> &'static str {
        match self {
            GameResult::WhiteWins => "1-0",
            GameResult::BlackWins => "0-1",
            GameResult::Draw => "1/2-1/2",
        }
    }
}

/// Which games to list. Empty text and `None` mean "any".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameFilter {
    /// Words to look for, in any case and order: each must be in a player's
    /// name, the event, the site, the ECO code, the opening or the date.
    pub text: String,
    /// Part of a player's name, in any case.
    pub player: String,
    /// The user's own names, whole and in any case, such as their Lichess
    /// and Chess.com usernames: games that any of them played. Ignored when
    /// `player` is set.
    pub names: Vec<String>,
    /// The colour the player had. Ignored without a player.
    pub colour: Option<Color>,
    pub result: Option<GameResult>,
    /// Earliest date, as PGN writes it: `2024`, `2024.03` or `2024.03.15`.
    pub date_from: String,
    /// Latest date, same forms; `2024` includes the whole year.
    pub date_to: String,
    /// ECO code or its start, like `B` or `B90`.
    pub eco: String,
    pub speed: Option<Speed>,
    /// Only games that reach this position (a [`chal_core::Position`]
    /// Zobrist hash) within their indexed opening plies.
    pub position: Option<u64>,
    /// Only games with a saved review, or only those without.
    pub reviewed: Option<bool>,
}

impl GameFilter {
    /// Whether the filter picks a player, by `player` or `names`.
    pub fn has_player(&self) -> bool {
        !self.player.trim().is_empty() || !self.names.is_empty()
    }

    /// Whether `name` is the player the filter picks; false without one.
    pub fn is_player(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        let player = self.player.trim().to_lowercase();
        if player.is_empty() {
            self.names.iter().any(|own| own.to_lowercase() == name)
        } else {
            name.contains(&player)
        }
    }
}

/// What a list of games is sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortColumn {
    #[default]
    Date,
    White,
    Black,
    /// Both players' ratings together.
    Rating,
    Result,
    Event,
    Eco,
    Moves,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SortBy {
    pub column: SortColumn,
    /// Z to A, or the highest or newest first.
    pub descending: bool,
}

impl SortBy {
    pub const NEWEST: SortBy = SortBy {
        column: SortColumn::Date,
        descending: true,
    };

    pub fn up(column: SortColumn) -> SortBy {
        SortBy {
            column,
            descending: false,
        }
    }

    /// The `ORDER BY` terms; equal rows go newest first.
    pub(crate) fn order(self) -> String {
        let way = if self.descending { "DESC" } else { "ASC" };
        let column = match self.column {
            SortColumn::Date => return format!("date {way}, id {way}"),
            SortColumn::White => "white COLLATE NOCASE",
            SortColumn::Black => "black COLLATE NOCASE",
            SortColumn::Rating => "(coalesce(white_elo, 0) + coalesce(black_elo, 0))",
            // White's points, so that draws come between the wins.
            SortColumn::Result => {
                "CASE result WHEN '1-0' THEN 3 WHEN '1/2-1/2' THEN 2 WHEN '0-1' THEN 1 ELSE 0 END"
            }
            SortColumn::Event => "event COLLATE NOCASE",
            SortColumn::Eco => "eco",
            SortColumn::Moves => "ply_count",
        };
        format!("{column} {way}, date DESC, id DESC")
    }
}

/// One row of the game list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameListing {
    pub id: i64,
    pub white: String,
    pub black: String,
    pub white_elo: Option<u32>,
    pub black_elo: Option<u32>,
    pub result: String,
    pub date: String,
    pub event: String,
    pub eco: String,
    pub time_control: String,
    pub ply_count: u32,
    /// Whether the game has a saved review.
    pub reviewed: bool,
    /// Whether the game is in the review queue.
    pub queued: Option<QueueState>,
    /// Where the game was played online, if it was.
    pub played_on: Option<GameSite>,
}

impl GameListing {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            white: row.get(1)?,
            black: row.get(2)?,
            white_elo: row.get(3)?,
            black_elo: row.get(4)?,
            result: row.get(5)?,
            date: row.get(6)?,
            event: row.get(7)?,
            eco: row.get(8)?,
            time_control: row.get(9)?,
            ply_count: row.get(10)?,
            reviewed: row.get(11)?,
            queued: row.get::<_, Option<bool>>(12)?.map(|failed| {
                if failed {
                    QueueState::Failed
                } else {
                    QueueState::Waiting
                }
            }),
            played_on: GameSite::of(&row.get::<_, String>(13)?, &row.get::<_, String>(14)?),
        })
    }
}

impl Database {
    /// The first `limit` games matching `filter` in `sort` order, and how
    /// many match in all.
    pub fn find_games(
        &self,
        filter: &GameFilter,
        sort: SortBy,
        limit: usize,
    ) -> Result<(Vec<GameListing>, u64)> {
        let (clause, values) = where_clause(filter);
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM games{clause}"),
            params_from_iter(values.iter()),
            |row| row.get(0),
        )?;
        let sql = format!(
            "SELECT id, white, black, white_elo, black_elo, result, date, event, eco,
                    time_control, ply_count,
                    EXISTS (SELECT 1 FROM analyses WHERE analyses.game_id = games.id),
                    (SELECT problem IS NOT NULL FROM review_queue WHERE game_id = games.id),
                    source, site
             FROM games{clause} ORDER BY {} LIMIT {}",
            sort.order(),
            i64::try_from(limit).unwrap_or(i64::MAX),
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement
            .query_map(params_from_iter(values.iter()), GameListing::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((rows, u64::try_from(total).unwrap_or(0)))
    }

    /// The players of this database with how many games they have, the most
    /// frequent first.
    pub fn players(&self, limit: usize) -> Result<Vec<(String, u64)>> {
        let mut statement = self.conn.prepare(
            "SELECT name, COUNT(*) AS games
             FROM (SELECT white AS name FROM games UNION ALL SELECT black FROM games)
             WHERE name NOT IN ('', '?')
             GROUP BY name COLLATE NOCASE
             ORDER BY games DESC, name COLLATE NOCASE LIMIT ?1",
        )?;
        let rows = statement
            .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
                let games: i64 = row.get(1)?;
                Ok((row.get(0)?, u64::try_from(games).unwrap_or(0)))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Game `id`, read from its stored PGN; `None` if there is no such
    /// game or its PGN no longer reads.
    pub fn game(&self, id: i64) -> Result<Option<chal_core::Game>> {
        let Some(pgn) = self.game_pgn(id)? else {
            return Ok(None);
        };
        Ok(match chal_pgn::read_games(pgn.as_bytes()).next() {
            Some(Ok(Ok(game))) => Some(game),
            _ => None,
        })
    }

    /// The stored PGN of game `id`.
    pub fn game_pgn(&self, id: i64) -> Result<Option<String>> {
        let mut statement = self.conn.prepare("SELECT pgn FROM games WHERE id = ?1")?;
        let mut rows = statement.query([id])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }
}

/// Builds ` WHERE ...` (or nothing) with `?` placeholders and their values.
pub(crate) fn where_clause(filter: &GameFilter) -> (String, Vec<Value>) {
    let mut terms: Vec<&str> = Vec::new();
    let own_names;
    let mut values: Vec<Value> = Vec::new();
    let mut text = |value: String| values.push(Value::Text(value));

    for word in filter.text.split_whitespace() {
        terms.push(
            "(white || ' ' || black || ' ' || event || ' ' || site || ' ' || eco || ' ' ||
              opening || ' ' || date) LIKE ? ESCAPE '\\'",
        );
        text(format!("%{}%", escape_like(word)));
    }
    let player = filter.player.trim();
    if !player.is_empty() {
        let pattern = format!("%{}%", escape_like(player));
        match filter.colour {
            Some(Color::White) => terms.push("white LIKE ? ESCAPE '\\'"),
            Some(Color::Black) => terms.push("black LIKE ? ESCAPE '\\'"),
            None => {
                terms.push("(white LIKE ? ESCAPE '\\' OR black LIKE ? ESCAPE '\\')");
                text(pattern.clone());
            }
        }
        text(pattern);
    } else if !filter.names.is_empty() {
        let marks = vec!["?"; filter.names.len()].join(", ");
        let sides: &[&str] = match filter.colour {
            Some(Color::White) => &["white"],
            Some(Color::Black) => &["black"],
            None => &["white", "black"],
        };
        let mut either = Vec::new();
        for side in sides {
            either.push(format!("{side} COLLATE NOCASE IN ({marks})"));
            filter.names.iter().for_each(|name| text(name.clone()));
        }
        own_names = format!("({})", either.join(" OR "));
        terms.push(&own_names);
    }
    if let Some(result) = filter.result {
        terms.push("result = ?");
        text(result.tag().to_owned());
    }
    let from = filter.date_from.trim();
    if !from.is_empty() {
        terms.push("date >= ?");
        text(from.to_owned());
    }
    let to = filter.date_to.trim();
    if !to.is_empty() {
        // Compare only as much of the date as was given, so "2024" keeps
        // every game of 2024.
        terms.push("substr(date, 1, ?) <= ?");
        values.push(Value::Integer(i64::try_from(to.len()).unwrap_or(i64::MAX)));
        values.push(Value::Text(to.to_owned()));
    }
    let eco = filter.eco.trim();
    if !eco.is_empty() {
        terms.push("eco LIKE ? ESCAPE '\\'");
        values.push(Value::Text(format!(
            "{}%",
            escape_like(&eco.to_uppercase())
        )));
    }
    if let Some(speed) = filter.speed {
        terms.push("speed = ?");
        values.push(Value::Text(speed.name().to_owned()));
    }
    if let Some(hash) = filter.position {
        terms.push("id IN (SELECT game_id FROM positions WHERE zobrist = ?)");
        values.push(Value::Integer(zobrist_key(hash)));
    }
    match filter.reviewed {
        Some(true) => terms.push("id IN (SELECT game_id FROM analyses)"),
        Some(false) => terms.push("id NOT IN (SELECT game_id FROM analyses)"),
        None => {}
    }
    if terms.is_empty() {
        (String::new(), values)
    } else {
        (format!(" WHERE {}", terms.join(" AND ")), values)
    }
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use super::*;

    fn game(white: &str, black: &str, result: &str, date: &str, eco: &str, tc: &str) -> String {
        format!(
            "[White \"{white}\"]\n[Black \"{black}\"]\n[Result \"{result}\"]\n[Date \"{date}\"]\n\
             [ECO \"{eco}\"]\n[TimeControl \"{tc}\"]\n[WhiteElo \"1500\"]\n\n1. e4 {result}\n\n"
        )
    }

    #[test]
    fn knows_the_site_a_game_was_played_on() {
        let of = GameSite::of;
        assert_eq!(of("lichess", ""), Some(GameSite::Lichess));
        assert_eq!(
            of("pgn", "https://lichess.org/abcd1234"),
            Some(GameSite::Lichess)
        );
        assert_eq!(of("chesscom", "Chess.com"), Some(GameSite::ChessCom));
        assert_eq!(of("pgn", "Chess.com"), Some(GameSite::ChessCom));
        assert_eq!(of("pgn", "Paris FRA"), None);
    }

    fn database() -> Database {
        let pgn = [
            game("Rashed", "Friend", "1-0", "2024.03.15", "C20", "300+3"),
            game("Friend", "Rashed", "0-1", "2024.11.02", "B90", "60+0"),
            game(
                "Carlsen",
                "Rashed",
                "1/2-1/2",
                "2025.01.10",
                "B12",
                "900+10",
            ),
            game("Carlsen", "Nakamura", "1-0", "2023.07.01", "D37", "5400+30"),
        ]
        .concat();
        let mut db = Database::open_in_memory().unwrap();
        db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        db
    }

    fn whites(db: &Database, filter: &GameFilter, sort: SortBy) -> (Vec<String>, u64) {
        let (rows, total) = db.find_games(filter, sort, 100).unwrap();
        (
            rows.into_iter()
                .map(|row| format!("{}-{}", row.white, row.black))
                .collect(),
            total,
        )
    }

    #[test]
    fn own_names_match_whole_and_in_any_case() {
        let db = database();
        let names = |names: &[&str], colour| {
            filter(|f| {
                f.names = names.iter().map(|&name| name.to_owned()).collect();
                f.colour = colour;
            })
        };
        let count = |filter: &GameFilter| whites(&db, filter, SortBy::NEWEST).1;
        assert_eq!(count(&names(&["rashed"], None)), 3);
        assert_eq!(count(&names(&["rash"], None)), 0);
        assert_eq!(count(&names(&["RASHED", "nakamura"], None)), 4);
        assert_eq!(count(&names(&["rashed"], Some(Color::White))), 1);
        // The player box wins.
        let mut other = names(&["rashed"], None);
        other.player = "carl".into();
        assert_eq!(count(&other), 2);
        assert!(other.is_player("Carlsen") && !other.is_player("Rashed"));
        assert!(names(&["rashed"], None).is_player("Rashed"));
        assert!(!GameFilter::default().has_player());
    }

    fn filter(edit: impl FnOnce(&mut GameFilter)) -> GameFilter {
        let mut filter = GameFilter::default();
        edit(&mut filter);
        filter
    }

    #[test]
    fn reads_speeds_like_lichess() {
        assert_eq!(Speed::from_time_control("60+0"), Some(Speed::Bullet));
        assert_eq!(Speed::from_time_control("180+2"), Some(Speed::Blitz));
        assert_eq!(Speed::from_time_control("600+0"), Some(Speed::Rapid));
        assert_eq!(Speed::from_time_control("1800"), Some(Speed::Classical));
        assert_eq!(
            Speed::from_time_control("1/86400"),
            Some(Speed::Correspondence)
        );
        assert_eq!(Speed::from_time_control("-"), None);
        assert_eq!(Speed::from_time_control(""), None);
    }

    #[test]
    fn lists_newest_first_by_default() {
        let db = database();
        let (rows, total) = whites(&db, &GameFilter::default(), SortBy::NEWEST);
        assert_eq!(total, 4);
        assert_eq!(
            rows,
            [
                "Carlsen-Rashed",
                "Friend-Rashed",
                "Rashed-Friend",
                "Carlsen-Nakamura"
            ]
        );
    }

    #[test]
    fn filters_by_player_and_colour() {
        let db = database();
        let any = filter(|f| f.player = "rashed".into());
        assert_eq!(whites(&db, &any, SortBy::up(SortColumn::Date)).1, 3);
        let black = filter(|f| {
            f.player = "rashed".into();
            f.colour = Some(Color::Black);
        });
        assert_eq!(
            whites(&db, &black, SortBy::up(SortColumn::Date)).0,
            ["Friend-Rashed", "Carlsen-Rashed"]
        );
    }

    #[test]
    fn filters_by_result_date_eco_and_speed() {
        let db = database();
        let draws = filter(|f| f.result = Some(GameResult::Draw));
        assert_eq!(whites(&db, &draws, SortBy::NEWEST).0, ["Carlsen-Rashed"]);
        let year = filter(|f| {
            f.date_from = "2024".into();
            f.date_to = "2024".into();
        });
        assert_eq!(
            whites(&db, &year, SortBy::up(SortColumn::Date)).0,
            ["Rashed-Friend", "Friend-Rashed"]
        );
        let sicilian = filter(|f| f.eco = "b".into());
        assert_eq!(
            whites(&db, &sicilian, SortBy::up(SortColumn::Eco)).0,
            ["Carlsen-Rashed", "Friend-Rashed"]
        );
        let bullet = filter(|f| f.speed = Some(Speed::Bullet));
        assert_eq!(whites(&db, &bullet, SortBy::NEWEST).0, ["Friend-Rashed"]);
    }

    #[test]
    fn finds_games_that_reach_a_position_by_any_move_order() {
        let db = database();
        let e4 = chal_core::Position::start().play_san("e4").unwrap().0;
        let all = filter(|f| f.position = Some(e4.zobrist()));
        assert_eq!(whites(&db, &all, SortBy::up(SortColumn::Date)).1, 4);
        let d4 = chal_core::Position::start().play_san("d4").unwrap().0;
        let none = filter(|f| f.position = Some(d4.zobrist()));
        assert_eq!(whites(&db, &none, SortBy::up(SortColumn::Date)).1, 0);
        let with_player = filter(|f| {
            f.position = Some(e4.zobrist());
            f.player = "nakamura".into();
        });
        assert_eq!(
            whites(&db, &with_player, SortBy::up(SortColumn::Date)).0,
            ["Carlsen-Nakamura"]
        );
    }

    #[test]
    fn searches_words_in_any_order_across_the_tags() {
        let db = database();
        let found = |text: &str| whites(&db, &filter(|f| f.text = text.into()), SortBy::NEWEST).0;
        assert_eq!(
            found("friend 2024"),
            ["Friend-Rashed", "Rashed-Friend"],
            "a name and a year"
        );
        assert_eq!(found("rashed CARLSEN"), ["Carlsen-Rashed"]);
        assert_eq!(found("d37"), ["Carlsen-Nakamura"]);
        assert_eq!(found("carlsen friend"), [""; 0]);
        assert_eq!(found("%"), [""; 0]);
        assert_eq!(found("  ").len(), 4);
    }

    #[test]
    fn sorts_by_any_column_both_ways() {
        let db = database();
        let all = GameFilter::default();
        let first = |column, descending| {
            let sort = SortBy { column, descending };
            whites(&db, &all, sort).0[0].clone()
        };
        assert_eq!(first(SortColumn::White, true), "Rashed-Friend");
        assert_eq!(first(SortColumn::Result, false), "Friend-Rashed");
        assert_eq!(first(SortColumn::Result, true), "Rashed-Friend");
        assert_eq!(first(SortColumn::Eco, true), "Carlsen-Nakamura");
        // Equal in length, so the newest comes first either way.
        assert_eq!(first(SortColumn::Moves, true), "Carlsen-Rashed");
        assert_eq!(first(SortColumn::Moves, false), "Carlsen-Rashed");
    }

    #[test]
    fn counts_players_the_most_frequent_first() {
        let players = database().players(2).unwrap();
        assert_eq!(players, [("Rashed".into(), 3), ("Carlsen".into(), 2)]);
    }

    #[test]
    fn like_wildcards_in_names_match_literally() {
        let db = database();
        let percent = filter(|f| f.player = "%".into());
        assert_eq!(whites(&db, &percent, SortBy::NEWEST).1, 0);
    }

    #[test]
    fn limits_rows_but_counts_all() {
        let db = database();
        let (rows, total) = db
            .find_games(&GameFilter::default(), SortBy::up(SortColumn::White), 2)
            .unwrap();
        assert_eq!((rows.len(), total), (2, 4));
        assert_eq!(rows[0].white, "Carlsen");
        assert_eq!(rows[0].white_elo, Some(1500));
    }

    #[test]
    fn returns_the_stored_pgn() {
        let db = database();
        assert!(
            db.game_pgn(1)
                .unwrap()
                .unwrap()
                .contains("[White \"Rashed\"]")
        );
        assert_eq!(db.game_pgn(99).unwrap(), None);
    }
}

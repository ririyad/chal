// SPDX-License-Identifier: GPL-3.0-or-later
//! Games synced from Lichess and Chess.com, and how far each sync got.

use chal_core::Game;
use rusqlite::{Connection, OptionalExtension, params};

use crate::import::{insert_game, unix_now};
use crate::{Database, Result, content_hash};

/// How far a stream of games (see `chal-sync`) has been downloaded for a
/// username.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncPoint<'a> {
    pub stream: &'a str,
    pub username: &'a str,
    /// Unix time in seconds.
    pub time: i64,
}

/// What became of a batch of synced games.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// The ids of the new games.
    pub added: Vec<i64>,
    /// Games that were already there, synced or imported as PGN.
    pub known: usize,
    /// Games the user removed earlier, left out again.
    pub removed: usize,
}

impl Database {
    /// Adds games from `source` (`lichess` or `chesscom`), each with its id
    /// there, and stores `point` with them: either all of it is saved or,
    /// on an error, nothing.
    pub fn add_synced<'g>(
        &mut self,
        source: &str,
        games: impl IntoIterator<Item = (&'g str, &'g Game)>,
        point: Option<SyncPoint<'_>>,
    ) -> Result<SyncReport> {
        let tx = self.conn.transaction()?;
        let mut report = SyncReport::default();
        for (source_id, game) in games {
            if was_removed(&tx, source, source_id)? {
                report.removed += 1;
            } else if insert_game(&tx, game, source, Some(source_id))? {
                report.added.push(tx.query_row(
                    "SELECT id FROM games WHERE source = ?1 AND source_id = ?2",
                    [source, source_id],
                    |row| row.get(0),
                )?);
            } else {
                claim_imported(&tx, game, source, source_id)?;
                report.known += 1;
            }
        }
        if let Some(point) = point {
            tx.execute(
                "INSERT INTO sync_state (source, username, last_game_time) VALUES (?1, ?2, ?3)
                 ON CONFLICT (source, username) DO UPDATE SET last_game_time = ?3",
                params![point.stream, point.username.to_lowercase(), point.time],
            )?;
        }
        tx.commit()?;
        Ok(report)
    }

    /// Where the last sync of `stream` for `username` got to.
    pub fn sync_time(&self, stream: &str, username: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT last_game_time FROM sync_state WHERE source = ?1 AND username = ?2",
                [stream, &username.to_lowercase()],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Notes that everything `username` has on `source` is here as of now.
    pub fn sync_finished(&self, source: &str, username: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO synced_accounts (source, username, synced_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (source, username) DO UPDATE SET synced_at = ?3",
            params![source, username.to_lowercase(), unix_now()],
        )?;
        Ok(())
    }

    /// How many games from `source` a sync leaves out, because the user
    /// removed them.
    pub fn removed_count(&self, source: &str) -> Result<u64> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM removed_games WHERE source = ?1",
            [source],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// Makes the next sync of `username` start from the beginning and bring
    /// back removed games: forgets which games from `source` were removed and
    /// how far its `streams` got. Games that are here are not added twice.
    pub fn sync_afresh(&mut self, source: &str, streams: &[&str], username: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM removed_games WHERE source = ?1", [source])?;
        for stream in streams {
            tx.execute(
                "DELETE FROM sync_state WHERE source = ?1 AND username = ?2",
                [stream, username.to_lowercase().as_str()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// When `username`'s games on `source` were last synced to the end, in
    /// Unix seconds.
    pub fn synced_at(&self, source: &str, username: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT synced_at FROM synced_accounts WHERE source = ?1 AND username = ?2",
                [source, &username.to_lowercase()],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// How many of `username`'s games from `source` are here.
    pub fn synced_count(&self, source: &str, username: &str) -> Result<u64> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM games WHERE source = ?1
             AND (white = ?2 COLLATE NOCASE OR black = ?2 COLLATE NOCASE)",
            [source, username],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(count).unwrap_or(0))
    }
}

fn was_removed(conn: &Connection, source: &str, source_id: &str) -> Result<bool> {
    Ok(conn
        .prepare_cached("SELECT 1 FROM removed_games WHERE source = ?1 AND source_id = ?2")?
        .exists([source, source_id])?)
}

/// The same game imported from a PGN file becomes the synced one, so that
/// removing it later is remembered. Its PGN, side lines and review stay.
fn claim_imported(conn: &Connection, game: &Game, source: &str, source_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE OR IGNORE games SET source = ?1, source_id = ?2
         WHERE content_hash = ?3 AND source_id IS NULL",
        [source, source_id, &content_hash(game)],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use super::*;
    use crate::Removed;

    const PGN: &str = "[White \"Me\"]\n[Black \"A\"]\n[Date \"2026.12.01\"]\n\n1. e4 { [%clk 0:05:00] } e5 *\n\n\
                       [White \"B\"]\n[Black \"Me\"]\n[Date \"2026.12.02\"]\n\n1. d4 d5 *\n\n";

    fn games() -> Vec<(&'static str, Game)> {
        chal_pgn::read_games(PGN.as_bytes())
            .map(|game| game.unwrap().unwrap())
            .zip(["one", "two"])
            .map(|(game, id)| (id, game))
            .collect()
    }

    fn sync(db: &mut Database, time: i64) -> SyncReport {
        let games = games();
        let point = SyncPoint {
            stream: "lichess",
            username: "Me",
            time,
        };
        db.add_synced(
            "lichess",
            games.iter().map(|(id, game)| (*id, game)),
            Some(point),
        )
        .unwrap()
    }

    fn report(added: &[i64], known: usize, removed: usize) -> SyncReport {
        SyncReport {
            added: added.to_vec(),
            known,
            removed,
        }
    }

    fn sources(db: &Database) -> Vec<(String, Option<String>)> {
        db.conn
            .prepare("SELECT source, source_id FROM games ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    #[test]
    fn syncing_again_adds_nothing_and_moves_the_point_on() {
        let mut db = Database::open_in_memory().unwrap();
        assert_eq!(db.sync_time("lichess", "me").unwrap(), None);
        assert_eq!(sync(&mut db, 10), report(&[1, 2], 0, 0));
        assert_eq!(sync(&mut db, 20), report(&[], 2, 0));
        assert_eq!(db.game_count().unwrap(), 2);
        assert_eq!(db.sync_time("lichess", "ME").unwrap(), Some(20));
        assert_eq!(db.sync_time("chesscom", "me").unwrap(), None);
        assert_eq!(db.sync_time("lichess", "someone").unwrap(), None);
    }

    #[test]
    fn knows_when_an_account_was_synced_and_its_games() {
        let mut db = Database::open_in_memory().unwrap();
        sync(&mut db, 10);
        assert_eq!(db.synced_at("lichess", "me").unwrap(), None);
        db.sync_finished("lichess", "Me").unwrap();
        db.sync_finished("lichess", "Me").unwrap();
        assert!(db.synced_at("lichess", "ME").unwrap() > Some(0));
        assert_eq!(db.synced_at("chesscom", "me").unwrap(), None);
        assert_eq!(db.synced_count("lichess", "me").unwrap(), 2);
        assert_eq!(db.synced_count("lichess", "a").unwrap(), 1);
        assert_eq!(db.synced_count("chesscom", "me").unwrap(), 0);
    }

    #[test]
    fn a_game_imported_as_pgn_is_recognised() {
        let mut db = Database::open_in_memory().unwrap();
        // Without the clocks, as an export may leave them out.
        let plain = PGN.replace("{ [%clk 0:05:00] } ", "");
        db.import_pgn(plain.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        assert_eq!(sync(&mut db, 10), report(&[], 2, 0));
        let lichess = |id: &str| ("lichess".to_owned(), Some(id.to_owned()));
        assert_eq!(sources(&db), [lichess("one"), lichess("two")]);
    }

    #[test]
    fn a_removed_game_stays_removed() {
        let mut db = Database::open_in_memory().unwrap();
        sync(&mut db, 10);
        let removed = Removed {
            games: 1,
            synced: 1,
        };
        assert_eq!(db.remove_games(&[1]).unwrap(), removed);
        assert_eq!(sync(&mut db, 20), report(&[], 1, 1));
        assert_eq!(db.game_count().unwrap(), 1);
        // Importing it from a file is the user's own wish.
        let import = db
            .import_pgn(PGN.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        assert_eq!(import.added, 1);
    }

    #[test]
    fn syncing_afresh_brings_removed_games_back() {
        let mut db = Database::open_in_memory().unwrap();
        sync(&mut db, 10);
        db.sync_finished("lichess", "me").unwrap();
        db.remove_games(&[1]).unwrap();
        assert_eq!(db.removed_count("lichess").unwrap(), 1);
        assert_eq!(db.removed_count("chesscom").unwrap(), 0);

        // Another site's account changes nothing here.
        db.sync_afresh("chesscom", &["chesscom"], "me").unwrap();
        assert_eq!(db.removed_count("lichess").unwrap(), 1);
        assert_eq!(db.sync_time("lichess", "me").unwrap(), Some(10));

        db.sync_afresh("lichess", &["lichess"], "ME").unwrap();
        assert_eq!(db.removed_count("lichess").unwrap(), 0);
        assert_eq!(db.sync_time("lichess", "me").unwrap(), None);
        assert!(db.synced_at("lichess", "me").unwrap().is_some());
        let again = sync(&mut db, 20);
        assert_eq!((again.added.len(), again.known, again.removed), (1, 1, 0));
        assert_eq!(db.game_count().unwrap(), 2);
    }

    #[test]
    fn the_same_id_on_another_site_is_another_game() {
        let mut db = Database::open_in_memory().unwrap();
        let games = games();
        db.add_synced("lichess", [("one", &games[0].1)], None)
            .unwrap();
        let other = db
            .add_synced("chesscom", [("one", &games[1].1)], None)
            .unwrap();
        assert_eq!(other, report(&[2], 0, 0));
        assert_eq!(db.sync_time("lichess", "me").unwrap(), None);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own side lines, kept beside the game as it was imported.

use std::time::Duration;

use chal_core::Game;
use rusqlite::{OptionalExtension, params};

use crate::import::insert_game;
use crate::{Database, Result, content_hash};

/// SQLite's usual wait for another connection's lock (rusqlite's default).
const USUAL_WAIT: Duration = Duration::from_secs(5);

/// A stored game for the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardGame {
    /// The PGN with the user's side lines, or as imported if there are none.
    pub pgn: String,
    /// Moves (half-moves) that were played. The main line goes on past them
    /// when the user has added moves after the end of the game.
    pub plies: usize,
}

impl Database {
    /// Game `id` as the user left it, for the board.
    pub fn board_game(&self, id: i64) -> Result<Option<BoardGame>> {
        Ok(self
            .conn
            .query_row(
                "SELECT COALESCE(edited_pgn, pgn), ply_count FROM games WHERE id = ?1",
                [id],
                |row| {
                    Ok(BoardGame {
                        pgn: row.get(0)?,
                        plies: usize::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    })
                },
            )
            .optional()?)
    }

    /// Saves game `id` with the user's side lines, given as PGN. The game as
    /// imported stays in `pgn`. Waits at most `wait` for a running import,
    /// so that the UI thread can call this.
    pub fn save_edits(&self, id: i64, pgn: &str, wait: Duration) -> Result<()> {
        self.conn.busy_timeout(wait)?;
        let saved = self.conn.execute(
            "UPDATE games SET edited_pgn = ?2 WHERE id = ?1",
            params![id, pgn],
        );
        self.conn.busy_timeout(USUAL_WAIT)?;
        saved?;
        Ok(())
    }

    /// True if the user has added side lines to game `id`.
    pub fn has_edits(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT edited_pgn IS NOT NULL FROM games WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Adds one game from the board. Returns its id, and false if the same
    /// game was already there.
    pub fn add_game(&mut self, game: &Game) -> Result<(i64, bool)> {
        let tx = self.conn.transaction()?;
        let added = insert_game(&tx, game, "pgn", None)?;
        let id = tx.query_row(
            "SELECT id FROM games WHERE content_hash = ?1",
            [content_hash(game)],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok((id, added))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = "[White \"A\"]\n\n1. e4 e5 *\n";
    const EDITED: &str = "[White \"A\"]\n\n1. e4 e5 (1... c5) 2. Nf3 *\n";

    fn add(db: &mut Database, pgn: &str) -> (i64, bool) {
        let game = chal_pgn::read_games(pgn.as_bytes()).next();
        db.add_game(&game.unwrap().unwrap().unwrap()).unwrap()
    }

    #[test]
    fn edits_show_on_the_board_and_leave_the_imported_game_alone() {
        let mut db = Database::open_in_memory().unwrap();
        let (id, added) = add(&mut db, PLAIN);
        assert!(added);
        assert!(!db.has_edits(id).unwrap());
        let imported = db.game_pgn(id).unwrap().unwrap();
        assert_eq!(db.board_game(id).unwrap().unwrap().pgn, imported);

        db.save_edits(id, EDITED, USUAL_WAIT).unwrap();
        assert!(db.has_edits(id).unwrap());
        let board = db.board_game(id).unwrap().unwrap();
        assert_eq!((board.pgn.as_str(), board.plies), (EDITED, 2));
        assert_eq!(db.game_pgn(id).unwrap().unwrap(), imported);
        assert_eq!(db.board_game(99).unwrap(), None);
    }

    #[test]
    fn the_same_game_is_added_once() {
        let mut db = Database::open_in_memory().unwrap();
        let (id, _) = add(&mut db, PLAIN);
        assert_eq!(add(&mut db, PLAIN), (id, false));
        assert_eq!(db.game_count().unwrap(), 1);
    }

    #[test]
    fn a_locked_database_answers_quickly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.chal.sqlite");
        let mut db = Database::open(&path).unwrap();
        let (id, _) = add(&mut db, PLAIN);
        let other = Database::open_another(&path).unwrap();
        other.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        assert!(
            db.save_edits(id, EDITED, Duration::from_millis(50))
                .is_err()
        );
        assert!(started.elapsed() < Duration::from_secs(3));
        other.conn.execute_batch("COMMIT").unwrap();
        db.save_edits(id, EDITED, Duration::from_millis(50))
            .unwrap();
    }
}

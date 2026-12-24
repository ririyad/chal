// SPDX-License-Identifier: GPL-3.0-or-later
//! Chal's game databases: one SQLite file per database, like ChessBase's
//! separate databases.
//!
//! Opening a file creates it when it is missing and brings its schema up to
//! date by applying the numbered migrations in `migrations/` that it has not
//! seen yet. SQLite's `user_version` records how many have been applied.

mod analyses;
mod edits;
mod import;
mod opening;
mod query;
mod remove;
mod review_queue;
mod sync;

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;

pub use analyses::StoredAnalysis;
pub use chal_pgn::GameError;
pub use edits::BoardGame;
pub use import::{INDEXED_PLIES, ImportProgress, ImportReport, content_hash};
pub use opening::MoveStats;
pub use query::{GameFilter, GameListing, GameResult, GameSite, SortBy, SortColumn, Speed};
pub use remove::Removed;
pub use review_queue::{QueueState, QueuedGame, ReviewQueue};
pub use sync::{SyncPoint, SyncReport};

/// The schema, one SQL file per step. Never edit a released step: add a new
/// file instead, so existing databases can be brought forward.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_initial.sql"),
    include_str!("../migrations/0002_speed.sql"),
    include_str!("../migrations/0003_second_line.sql"),
    include_str!("../migrations/0004_edited_pgn.sql"),
    include_str!("../migrations/0005_sync.sql"),
    include_str!("../migrations/0006_review_queue.sql"),
];

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("could not create the database folder: {0}")]
    Io(#[from] std::io::Error),
    #[error(
        "this database was made by a newer Chal (schema {found}, this version knows up to {known})"
    )]
    TooNew { found: u32, known: u32 },
}

impl DbError {
    /// True if another connection was writing for longer than this one
    /// waits, so the same call can work later.
    pub fn is_busy(&self) -> bool {
        let DbError::Sqlite(error) = self else {
            return false;
        };
        matches!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    }
}

pub type Result<T> = std::result::Result<T, DbError>;

/// An open database file.
#[derive(Debug)]
pub struct Database {
    conn: Connection,
    path: Option<PathBuf>,
}

impl Database {
    /// Opens the database at `path`, creating the file and its folder if
    /// needed, and applies any pending migrations.
    ///
    /// This also restores a position index left out by an interrupted bulk
    /// import, so call it only when no import can be running. Use
    /// [`Database::open_another`] for more connections.
    pub fn open(path: &Path) -> Result<Self> {
        let db = Self::open_another(path)?;
        ensure_indexes(&db.conn)?;
        Ok(db)
    }

    /// Another connection to a database that [`Database::open`] has already
    /// opened. It leaves the position index alone: a bulk import drops the
    /// index while it runs, and rebuilding it from here would lock the
    /// importer out. Until the index is back, position searches are slower.
    pub fn open_another(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        // WAL lets the game list read while an import writes.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // In WAL mode NORMAL never corrupts the file; a power cut can only
        // lose the last commits, which an import can redo.
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // 64 MB of page cache (negative means KiB): the position index is
        // written in hash order, and a small cache makes large imports crawl.
        conn.pragma_update(None, "cache_size", -65536)?;
        Self::prepare(conn, Some(path.to_path_buf()))
    }

    /// A database that lives only in memory, for tests and scratch work.
    pub fn open_in_memory() -> Result<Self> {
        let db = Self::prepare(Connection::open_in_memory()?, None)?;
        ensure_indexes(&db.conn)?;
        Ok(db)
    }

    fn prepare(mut conn: Connection, path: Option<PathBuf>) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        migrate(&mut conn)?;
        Ok(Self { conn, path })
    }

    /// The file this database lives in, or `None` for an in-memory one.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// How long this connection waits while another one writes before it
    /// gives up with an error that [`DbError::is_busy`] tells apart.
    pub fn set_busy_wait(&self, wait: Duration) -> Result<()> {
        Ok(self.conn.busy_timeout(wait)?)
    }

    /// How many migrations have been applied.
    pub fn schema_version(&self) -> Result<u32> {
        user_version(&self.conn)
    }

    pub fn game_count(&self) -> Result<u64> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM games", [], |row| row.get(0))?;
        Ok(u64::try_from(count).unwrap_or(0))
    }
}

/// Restores the position index if a bulk import was cut short. Costs
/// nothing when the index is there.
fn ensure_indexes(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE INDEX IF NOT EXISTS positions_zobrist ON positions (zobrist)")?;
    Ok(())
}

/// The newest schema this build knows.
pub fn latest_schema_version() -> u32 {
    u32::try_from(MIGRATIONS.len()).unwrap_or(u32::MAX)
}

fn user_version(conn: &Connection) -> Result<u32> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

fn migrate(conn: &mut Connection) -> Result<()> {
    migrate_to(conn, latest_schema_version())
}

fn migrate_to(conn: &mut Connection, target: u32) -> Result<()> {
    let found = user_version(conn)?;
    let known = latest_schema_version();
    if found > known {
        return Err(DbError::TooNew { found, known });
    }
    let pending = MIGRATIONS
        .iter()
        .enumerate()
        .take(target as usize)
        .skip(found as usize);
    for (step, sql) in pending {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(
            None,
            "user_version",
            i64::try_from(step + 1).unwrap_or(i64::MAX),
        )?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables(db: &Database) -> Vec<String> {
        let mut statement = db
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(|name| name.unwrap())
            .collect()
    }

    fn insert_game(db: &Database, hash: &str) -> rusqlite::Result<usize> {
        db.conn.execute(
            "INSERT INTO games (source, pgn, imported_at, content_hash) VALUES ('pgn', '*', 0, ?1)",
            [hash],
        )
    }

    #[test]
    fn creates_a_new_file_with_the_full_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("my-games.chal.sqlite");
        let db = Database::open(&path).unwrap();
        assert!(path.exists());
        assert_eq!(db.path(), Some(path.as_path()));
        assert_eq!(db.schema_version().unwrap(), latest_schema_version());
        assert_eq!(
            tables(&db),
            [
                "analyses",
                "games",
                "positions",
                "removed_games",
                "review_queue",
                "sqlite_sequence",
                "sync_state",
                "synced_accounts"
            ]
        );
        assert_eq!(db.game_count().unwrap(), 0);
    }

    #[test]
    fn reopening_keeps_the_games() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.chal.sqlite");
        insert_game(&Database::open(&path).unwrap(), "a").unwrap();
        let db = Database::open(&path).unwrap();
        assert_eq!(db.game_count().unwrap(), 1);
        assert_eq!(db.schema_version().unwrap(), latest_schema_version());
    }

    #[test]
    fn a_search_during_a_bulk_import_leaves_the_index_to_the_import() {
        let indexes = |db: &Database| -> i64 {
            db.conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'positions_zobrist'",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.chal.sqlite");
        let mut db = Database::open(&path).unwrap();
        let pgn = "[White \"A\"]\n\n1. e4 e5 *\n";
        db.import_pgn_bulk(pgn.as_bytes(), |progress| {
            let other = Database::open_another(&path).unwrap();
            assert_eq!(indexes(&other), 0);
            let start = chal_core::Position::start().zobrist();
            let moves = other.opening_moves(start, &GameFilter::default()).unwrap();
            assert_eq!(moves.len(), 1, "{progress:?}");
            std::ops::ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(indexes(&db), 1);

        // An import cut short: the next proper open brings the index back.
        db.conn
            .execute_batch("DROP INDEX positions_zobrist")
            .unwrap();
        assert_eq!(indexes(&Database::open(&path).unwrap()), 1);
    }

    #[test]
    fn refuses_a_database_from_a_newer_chal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.chal.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        drop(conn);
        let error = Database::open(&path).unwrap_err();
        assert!(
            matches!(error, DbError::TooNew { found: 99, .. }),
            "{error}"
        );
    }

    #[test]
    fn the_speed_migration_fills_existing_games_like_new_ones() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate_to(&mut conn, 1).unwrap();
        let controls = [
            "60+0",
            "180+2",
            "300+3",
            "600+5",
            "900+10",
            "1800+0",
            "1/259200",
            "-",
            "",
            "?",
            "1 day per move",
            "3 days per move",
        ];
        for (n, tc) in controls.iter().enumerate() {
            conn.execute(
                "INSERT INTO games (source, pgn, imported_at, content_hash, time_control) VALUES ('pgn', '*', 0, ?1, ?2)",
                rusqlite::params![n.to_string(), tc],
            )
            .unwrap();
        }
        migrate(&mut conn).unwrap();
        for tc in controls {
            let stored: String = conn
                .query_row(
                    "SELECT speed FROM games WHERE time_control = ?1",
                    [tc],
                    |row| row.get(0),
                )
                .unwrap();
            let expected = Speed::from_time_control(tc).map_or("", Speed::name);
            assert_eq!(stored, expected, "time control {tc:?}");
        }
    }

    #[test]
    fn content_hash_keeps_games_unique() {
        let db = Database::open_in_memory().unwrap();
        insert_game(&db, "same").unwrap();
        assert!(insert_game(&db, "same").is_err());
        assert_eq!(db.game_count().unwrap(), 1);
    }

    #[test]
    fn deleting_a_game_removes_its_positions() {
        let db = Database::open_in_memory().unwrap();
        insert_game(&db, "a").unwrap();
        db.conn
            .execute(
                "INSERT INTO positions (zobrist, game_id, ply) VALUES (42, 1, 0)",
                [],
            )
            .unwrap();
        db.conn.execute("DELETE FROM games", []).unwrap();
        let left: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM positions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
}

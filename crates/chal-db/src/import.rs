// SPDX-License-Identifier: GPL-3.0-or-later
//! Streaming PGN import: games are read one at a time, written in batched
//! transactions, de-duplicated by content hash, and broken games are
//! reported and skipped.

use std::cell::Cell;
use std::io::{self, Read};
use std::ops::ControlFlow;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use chal_core::Game;
use chal_pgn::{GameError, read_games, write_game};
use rusqlite::{Connection, params};

use crate::{Database, Result, Speed};

/// Games written per transaction. Large enough that SQLite's per-commit
/// cost disappears, small enough that progress shows often.
const BATCH: usize = 500;

/// Plies of each game's main line whose positions are indexed for "find
/// this position" and opening stats. Later positions are rarely shared
/// between games, and indexing them would multiply the database's size.
pub const INDEXED_PLIES: usize = 30;

/// How far an import has got, reported after every batch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportProgress {
    /// Games read so far, broken ones included.
    pub games: usize,
    /// Bytes of the source read so far, for a percentage of the file size.
    pub bytes: u64,
    /// True once every game is in and a bulk import is rebuilding the
    /// position index, which takes a while for a large database.
    pub indexing: bool,
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    /// Games already in the database, by content hash.
    pub duplicates: usize,
    /// Games that could not be read, with their number and reason.
    pub skipped: Vec<GameError>,
    /// True when the progress callback asked to stop. Games already added
    /// stay in the database.
    pub cancelled: bool,
}

impl Database {
    /// Like [`Database::import_pgn`], for large files such as a master
    /// collection: the position index is dropped while games go in and
    /// rebuilt in one pass at the end, which is several times faster than
    /// keeping it up to date game by game. If the import is interrupted,
    /// the index is rebuilt the next time the database is opened.
    pub fn import_pgn_bulk<R: Read>(
        &mut self,
        source: R,
        mut progress: impl FnMut(ImportProgress) -> ControlFlow<()>,
    ) -> Result<ImportReport> {
        self.conn
            .execute_batch("DROP INDEX IF EXISTS positions_zobrist")?;
        let mut last = ImportProgress::default();
        let imported = self.import_pgn(source, |now| {
            last = now;
            progress(now)
        });
        // The index must come back, so this phase cannot be stopped.
        let _ = progress(ImportProgress {
            indexing: true,
            ..last
        });
        // Rebuild even after a failed import, so searches keep working.
        crate::ensure_indexes(&self.conn)?;
        imported
    }

    /// Imports every game in `source` as source `pgn`. `progress` runs after
    /// each batch and can stop the import by returning `Break`.
    pub fn import_pgn<R: Read>(
        &mut self,
        source: R,
        mut progress: impl FnMut(ImportProgress) -> ControlFlow<()>,
    ) -> Result<ImportReport> {
        let bytes = Rc::new(Cell::new(0));
        let mut games = read_games(CountingReader {
            inner: source,
            count: Rc::clone(&bytes),
        })
        .peekable();
        let mut report = ImportReport::default();
        let mut read = 0;
        while games.peek().is_some() {
            let tx = self.conn.transaction()?;
            for item in games.by_ref().take(BATCH) {
                read += 1;
                match item? {
                    Ok(game) => {
                        if insert_game(&tx, &game, "pgn", None)? {
                            report.added += 1;
                        } else {
                            report.duplicates += 1;
                        }
                    }
                    Err(error) => report.skipped.push(error),
                }
            }
            tx.commit()?;
            let now = ImportProgress {
                games: read,
                bytes: bytes.get(),
                indexing: false,
            };
            if progress(now).is_break() {
                report.cancelled = true;
                break;
            }
        }
        Ok(report)
    }
}

/// Adds `game` unless a game with the same content hash (or the same source
/// id) is already there. Returns whether it was added.
pub(crate) fn insert_game(
    conn: &Connection,
    game: &Game,
    source: &str,
    source_id: Option<&str>,
) -> Result<bool> {
    let tag = |name| game.tag(name).unwrap_or_default();
    let elo = |name| game.tag(name).and_then(|value| value.parse::<i64>().ok());
    let changed = conn.execute(
        "INSERT OR IGNORE INTO games (source, source_id, white, black, white_elo, black_elo,
             result, date, event, site, round, eco, opening, time_control, termination,
             ply_count, pgn, imported_at, content_hash, speed)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
        params![
            source,
            source_id,
            tag("White"),
            tag("Black"),
            elo("WhiteElo"),
            elo("BlackElo"),
            game.tag("Result").unwrap_or("*"),
            tag("Date"),
            tag("Event"),
            tag("Site"),
            tag("Round"),
            tag("ECO"),
            tag("Opening"),
            tag("TimeControl"),
            tag("Termination"),
            i64::try_from(main_line(game).count()).unwrap_or(i64::MAX),
            write_game(game),
            unix_now(),
            content_hash(game),
            Speed::from_time_control(tag("TimeControl")).map_or("", Speed::name),
        ],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    index_positions(conn, conn.last_insert_rowid(), game)?;
    Ok(true)
}

/// Records the start position and the positions after each of the first
/// [`INDEXED_PLIES`] main-line moves, each with the move played next.
fn index_positions(conn: &Connection, game_id: i64, game: &Game) -> Result<()> {
    let mut insert = conn.prepare_cached(
        "INSERT INTO positions (zobrist, game_id, ply, next_move) VALUES (?1, ?2, ?3, ?4)",
    )?;
    let nodes = std::iter::successors(Some(Game::ROOT), |&id| game.next(id));
    for (ply, id) in nodes.take(INDEXED_PLIES + 1).enumerate() {
        let next_move = game
            .next(id)
            .and_then(|next| game.node(next).played.as_ref())
            .map(|played| played.san.as_str());
        insert.execute(params![
            zobrist_key(game.node(id).position.zobrist()),
            game_id,
            i64::try_from(ply).unwrap_or(i64::MAX),
            next_move,
        ])?;
    }
    Ok(())
}

/// SQLite integers are signed, so the hash is stored with the same bits.
pub(crate) fn zobrist_key(hash: u64) -> i64 {
    i64::from_ne_bytes(hash.to_ne_bytes())
}

fn main_line(game: &Game) -> impl Iterator<Item = &str> {
    std::iter::successors(game.next(Game::ROOT), |&id| game.next(id)).filter_map(|id| {
        game.node(id)
            .played
            .as_ref()
            .map(|played| played.san.as_str())
    })
}

/// Identifies a game by who played it, when, from where and its main-line
/// moves, so the same game from a file and from a sync matches even when
/// comments, clocks or other tags differ. FNV-1a, because the hash is stored
/// and must not change between Rust versions.
pub fn content_hash(game: &Game) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |text: &str| {
        for byte in text.bytes().chain([0x1f]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for name in ["White", "Black", "Date"] {
        feed(game.tag(name).unwrap_or_default());
    }
    feed(&game.start().fen());
    for san in main_line(game) {
        feed(san);
    }
    format!("{hash:016x}")
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

struct CountingReader<R> {
    inner: R,
    count: Rc<Cell<u64>>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.count.set(self.count.get() + read as u64);
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THREE: &str = include_str!("../tests/fixtures/three_games.pgn");

    fn import(db: &mut Database, pgn: &str) -> ImportReport {
        db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap()
    }

    #[test]
    fn imports_good_games_and_reports_broken_ones() {
        let mut db = Database::open_in_memory().unwrap();
        let report = import(&mut db, THREE);
        assert_eq!(report.added, 2);
        assert_eq!(report.duplicates, 0);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].number, 2);
        assert!(!report.cancelled);
        assert_eq!(db.game_count().unwrap(), 2);
    }

    #[test]
    fn stores_tags_length_and_the_full_pgn() {
        let mut db = Database::open_in_memory().unwrap();
        import(&mut db, THREE);
        let (white, elo, result, eco, plies, pgn): (String, i64, String, String, i64, String) = db
            .conn
            .query_row(
                "SELECT white, white_elo, result, eco, ply_count, pgn FROM games WHERE id = 1",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            (white.as_str(), elo, result.as_str(), eco.as_str(), plies),
            ("Rashed", 1650, "1-0", "C20", 7)
        );
        assert!(pgn.contains("Nf6 $4"), "{pgn}");
        assert!(pgn.contains("{ Scholar's mate. }"), "{pgn}");
    }

    #[test]
    fn indexes_the_opening_positions_with_the_next_move() {
        let mut db = Database::open_in_memory().unwrap();
        import(&mut db, THREE);
        let rows: Vec<(i64, i64, Option<String>)> = {
            let mut statement = db
                .conn
                .prepare("SELECT game_id, ply, next_move FROM positions ORDER BY game_id, ply")
                .unwrap();
            statement
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|row| row.unwrap())
                .collect()
        };
        // Scholar's mate: 7 plies, so 8 positions; the study: 3 plies.
        assert_eq!(rows.iter().filter(|r| r.0 == 1).count(), 8);
        assert_eq!(rows.iter().filter(|r| r.0 == 2).count(), 4);
        assert_eq!(rows[0], (1, 0, Some("e4".to_owned())));
        assert_eq!(rows[7], (1, 7, None));
    }

    #[test]
    fn indexes_at_most_the_first_plies() {
        let moves = "1. Nf3 Nf6 2. Ng1 Ng8 ".repeat(10);
        let mut db = Database::open_in_memory().unwrap();
        import(&mut db, &format!("[White \"A\"]\n\n{moves}*"));
        let count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM positions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, INDEXED_PLIES as i64 + 1);
    }

    #[test]
    fn a_bulk_import_ends_with_the_position_index_back() {
        let mut db = Database::open_in_memory().unwrap();
        let mut phases = Vec::new();
        let report = db
            .import_pgn_bulk(THREE.as_bytes(), |progress| {
                phases.push(progress.indexing);
                ControlFlow::Continue(())
            })
            .unwrap();
        assert_eq!(report.added, 2);
        assert_eq!(phases, [false, true]);
        let indexes: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'positions_zobrist'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexes, 1);
    }

    #[test]
    fn importing_twice_adds_nothing_new() {
        let mut db = Database::open_in_memory().unwrap();
        import(&mut db, THREE);
        let again = import(&mut db, THREE);
        assert_eq!((again.added, again.duplicates), (0, 2));
        assert_eq!(db.game_count().unwrap(), 2);
    }

    #[test]
    fn the_hash_ignores_comments_but_not_moves() {
        let read = |pgn: &str| read_games(pgn.as_bytes()).next().unwrap().unwrap().unwrap();
        let plain = read("[White \"A\"]\n\n1. e4 e5 *");
        let commented = read("[White \"A\"]\n[Event \"x\"]\n\n1. e4 { hi } e5 $1 *");
        let other = read("[White \"A\"]\n\n1. e4 c5 *");
        assert_eq!(content_hash(&plain), content_hash(&commented));
        assert_ne!(content_hash(&plain), content_hash(&other));
    }

    #[test]
    fn reports_progress_in_batches_and_can_stop() {
        let game = |n: usize| format!("[White \"P{n}\"]\n\n1. e4 *\n\n");
        let pgn: String = (0..BATCH + 10).map(game).collect();
        let mut db = Database::open_in_memory().unwrap();
        let mut seen = Vec::new();
        let report = db
            .import_pgn(pgn.as_bytes(), |progress| {
                seen.push(progress);
                ControlFlow::Break(())
            })
            .unwrap();
        assert!(report.cancelled);
        assert_eq!(report.added, BATCH);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].games, BATCH);
        assert!(seen[0].bytes > 0);
        assert_eq!(db.game_count().unwrap(), BATCH as u64);
    }
}

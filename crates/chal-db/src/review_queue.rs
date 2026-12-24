// SPDX-License-Identifier: GPL-3.0-or-later
//! The games waiting for a review. The queue is part of the database file,
//! so it is still there after Chal was closed, and a removed game leaves it.

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params_from_iter};

use crate::analyses::replace_analyses;
use crate::query::where_clause;
use crate::{Database, GameFilter, Result, SortBy, StoredAnalysis};

/// A game's turn in the review queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueuedGame {
    /// Grows with every game queued and is never used twice.
    pub place: i64,
    pub game_id: i64,
}

/// A game's state in the review queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueState {
    Waiting,
    /// It could not be reviewed.
    Failed,
}

/// What is in the review queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReviewQueue {
    /// Games still to review.
    pub waiting: u64,
    /// The positions in those games, for estimating the time left.
    pub positions: u64,
    /// Games that could not be reviewed.
    pub failed: u64,
}

impl Database {
    /// Queues the games with these ids, in this order, and returns how many
    /// were added. Leaves out games that have a review, are waiting already
    /// or have no moves. A game that failed before gets another chance.
    pub fn queue_reviews(&mut self, ids: &[i64]) -> Result<usize> {
        let tx = self.write_transaction()?;
        let mut added = 0;
        for &id in ids {
            added += enqueue(
                &tx,
                "SELECT id FROM games WHERE id = ? AND ply_count > 0
                 AND NOT EXISTS (SELECT 1 FROM analyses WHERE analyses.game_id = games.id)",
                &[Value::Integer(id)],
            )?;
        }
        tx.commit()?;
        Ok(added)
    }

    /// Like [`Database::queue_reviews`], for every game that matches
    /// `filter`, in `sort` order.
    pub fn queue_matching_reviews(&mut self, filter: &GameFilter, sort: SortBy) -> Result<usize> {
        let Some((clause, values)) = to_review(filter) else {
            return Ok(0);
        };
        let select = format!("SELECT id FROM games{clause} ORDER BY {}", sort.order());
        let tx = self.write_transaction()?;
        let added = enqueue(&tx, &select, &values)?;
        tx.commit()?;
        Ok(added)
    }

    /// How many games [`Database::queue_matching_reviews`] would add, and
    /// how many positions they have.
    pub fn count_matching_reviews(&self, filter: &GameFilter) -> Result<(u64, u64)> {
        let Some((clause, values)) = to_review(filter) else {
            return Ok((0, 0));
        };
        let count = |n: i64| u64::try_from(n).unwrap_or(0);
        Ok(self.conn.query_row(
            &format!(
                "SELECT COUNT(*), COALESCE(SUM(ply_count + 1), 0) FROM games{clause}
                 AND id NOT IN (SELECT game_id FROM review_queue WHERE problem IS NULL)"
            ),
            params_from_iter(values),
            |row| Ok((count(row.get(0)?), count(row.get(1)?))),
        )?)
    }

    /// Queues the games that could not be reviewed once more.
    pub fn retry_failed_reviews(&mut self) -> Result<usize> {
        let failed = {
            let mut statement = self.conn.prepare(
                "SELECT game_id FROM review_queue WHERE problem IS NOT NULL ORDER BY place",
            )?;
            let ids = statement.query_map([], |row| row.get(0))?;
            ids.collect::<rusqlite::Result<Vec<i64>>>()?
        };
        self.queue_reviews(&failed)
    }

    pub fn review_queue(&self) -> Result<ReviewQueue> {
        let count = |n: i64| u64::try_from(n).unwrap_or(0);
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FILTER (WHERE problem IS NULL),
                    COALESCE(SUM(ply_count + 1) FILTER (WHERE problem IS NULL), 0),
                    COUNT(problem)
             FROM review_queue JOIN games ON games.id = game_id",
            [],
            |row| {
                Ok(ReviewQueue {
                    waiting: count(row.get(0)?),
                    positions: count(row.get(1)?),
                    failed: count(row.get(2)?),
                })
            },
        )?)
    }

    /// The first game waiting after `place`; 0 for the first of all.
    pub fn next_queued_review(&self, place: i64) -> Result<Option<QueuedGame>> {
        Ok(self
            .conn
            .query_row(
                "SELECT place, game_id FROM review_queue
                 WHERE place > ?1 AND problem IS NULL ORDER BY place LIMIT 1",
                [place],
                |row| {
                    Ok(QueuedGame {
                        place: row.get(0)?,
                        game_id: row.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// Saves the review of a queued game and takes the game off the queue.
    /// Saves nothing and returns false if the game has left the queue in
    /// the meantime: it was removed, or reviewed on its own.
    pub fn finish_queued_review(
        &mut self,
        queued: QueuedGame,
        rows: &[StoredAnalysis],
    ) -> Result<bool> {
        let tx = self.write_transaction()?;
        let left = tx.execute("DELETE FROM review_queue WHERE place = ?1", [queued.place])?;
        if left == 0 {
            return Ok(false);
        }
        replace_analyses(&tx, queued.game_id, rows)?;
        tx.commit()?;
        Ok(true)
    }

    /// Notes why a queued game could not be reviewed, so that it is passed
    /// over from now on. Returns false if it has left the queue.
    pub fn fail_queued_review(&self, queued: QueuedGame, problem: &str) -> Result<bool> {
        let noted = self.conn.execute(
            "UPDATE review_queue SET problem = ?2 WHERE place = ?1",
            rusqlite::params![queued.place, problem],
        )?;
        Ok(noted > 0)
    }

    /// Empties the queue. Reviews already saved stay.
    pub fn clear_review_queue(&self) -> Result<()> {
        self.conn.execute("DELETE FROM review_queue", [])?;
        Ok(())
    }

    /// Takes the write lock at the start, so that a busy database is waited
    /// for rather than refused halfway.
    fn write_transaction(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }
}

/// The games matching `filter` that can be reviewed and are not yet, as a
/// `WHERE` clause; `None` if the filter wants only reviewed games.
fn to_review(filter: &GameFilter) -> Option<(String, Vec<Value>)> {
    if filter.reviewed == Some(true) {
        return None;
    }
    let filter = GameFilter {
        reviewed: Some(false),
        ..filter.clone()
    };
    let (clause, values) = where_clause(&filter);
    Some((format!("{clause} AND ply_count > 0"), values))
}

/// Queues the games whose ids `select` lists. Those that failed before go to
/// the end of the queue like new ones.
fn enqueue(conn: &Connection, select: &str, values: &[Value]) -> Result<usize> {
    conn.prepare_cached(&format!(
        "DELETE FROM review_queue WHERE problem IS NOT NULL
         AND game_id IN (SELECT id FROM ({select}))"
    ))?
    .execute(params_from_iter(values))?;
    let added = conn
        .prepare_cached(&format!(
            "INSERT INTO review_queue (game_id) SELECT id FROM ({select})
             WHERE true ON CONFLICT (game_id) DO NOTHING"
        ))?
        .execute(params_from_iter(values))?;
    Ok(added)
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use super::*;

    const PGN: &str = "[White \"A\"]\n[Date \"2024.01.01\"]\n\n1. e4 e5 *\n\n\
                       [White \"B\"]\n[Date \"2024.01.02\"]\n\n1. d4 d5 2. c4 *\n\n\
                       [White \"C\"]\n[Date \"2024.01.03\"]\n\n1. c4 *\n\n\
                       [White \"Empty\"]\n[Date \"2024.01.04\"]\n\n*\n\n";

    fn add_games(db: &mut Database) {
        db.import_pgn(PGN.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
    }

    fn database() -> Database {
        let mut db = Database::open_in_memory().unwrap();
        add_games(&mut db);
        db
    }

    fn id_of(db: &Database, white: &str) -> i64 {
        db.conn
            .query_row("SELECT id FROM games WHERE white = ?1", [white], |row| {
                row.get(0)
            })
            .unwrap()
    }

    fn rows() -> Vec<StoredAnalysis> {
        vec![StoredAnalysis {
            ply: 0,
            engine_id: "Stockfish 17".to_owned(),
            depth: 18,
            eval: None,
            best_line: Vec::new(),
            classification: None,
            explanation: None,
            second_eval: None,
        }]
    }

    fn waiting(db: &Database) -> Vec<i64> {
        std::iter::successors(db.next_queued_review(0).unwrap(), |queued| {
            db.next_queued_review(queued.place).unwrap()
        })
        .map(|queued| queued.game_id)
        .collect()
    }

    #[test]
    fn games_wait_in_the_order_given_and_only_once() {
        let mut db = database();
        let (a, b, c) = (id_of(&db, "A"), id_of(&db, "B"), id_of(&db, "C"));
        let empty = id_of(&db, "Empty");
        db.save_analyses(c, &rows()).unwrap();
        assert_eq!(db.queue_reviews(&[b, a, b, c, empty, 999]).unwrap(), 2);
        assert_eq!(db.queue_reviews(&[a]).unwrap(), 0);
        assert_eq!(waiting(&db), [b, a]);
        let queue = db.review_queue().unwrap();
        assert_eq!((queue.waiting, queue.positions, queue.failed), (2, 7, 0));
        db.clear_review_queue().unwrap();
        assert_eq!(db.review_queue().unwrap(), ReviewQueue::default());
    }

    #[test]
    fn every_matching_game_without_a_review_is_queued() {
        let mut db = database();
        let (a, b, c) = (id_of(&db, "A"), id_of(&db, "B"), id_of(&db, "C"));
        let mut filter = GameFilter {
            reviewed: Some(true),
            ..GameFilter::default()
        };
        let newest = SortBy::NEWEST;
        assert_eq!(db.queue_matching_reviews(&filter, newest).unwrap(), 0);
        assert_eq!(db.count_matching_reviews(&filter).unwrap(), (0, 0));
        filter.reviewed = None;
        filter.date_to = "2024.01.02".to_owned();
        assert_eq!(db.queue_matching_reviews(&filter, newest).unwrap(), 2);
        assert_eq!(waiting(&db), [b, a]);
        let all = GameFilter::default();
        assert_eq!(db.count_matching_reviews(&all).unwrap(), (1, 2));
        assert_eq!(db.queue_matching_reviews(&all, newest).unwrap(), 1);
        assert_eq!(waiting(&db), [b, a, c]);
    }

    #[test]
    fn a_finished_review_is_saved_and_leaves_the_queue() {
        let mut db = database();
        let (a, b) = (id_of(&db, "A"), id_of(&db, "B"));
        db.queue_reviews(&[a, b]).unwrap();
        let first = db.next_queued_review(0).unwrap().unwrap();
        assert!(db.finish_queued_review(first, &rows()).unwrap());
        assert!(db.is_reviewed(a).unwrap());
        assert_eq!(waiting(&db), [b]);
    }

    #[test]
    fn a_game_reviewed_on_its_own_leaves_the_queue() {
        let mut db = database();
        let a = id_of(&db, "A");
        db.queue_reviews(&[a]).unwrap();
        let queued = db.next_queued_review(0).unwrap().unwrap();
        db.save_analyses(a, &rows()).unwrap();
        assert_eq!(waiting(&db), []);
        assert!(!db.finish_queued_review(queued, &[]).unwrap());
        assert!(db.is_reviewed(a).unwrap(), "the other review stays");
    }

    #[test]
    fn a_review_is_not_saved_for_another_game_under_the_same_id() {
        let mut db = database();
        let ids = ["A", "B", "C", "Empty"].map(|white| id_of(&db, white));
        db.queue_reviews(&ids).unwrap();
        let queued = db.next_queued_review(0).unwrap().unwrap();
        db.remove_games(&ids).unwrap();
        assert_eq!(waiting(&db), []);
        add_games(&mut db);
        assert_eq!(id_of(&db, "A"), queued.game_id, "the id is used again");
        db.queue_reviews(&ids).unwrap();
        assert!(!db.finish_queued_review(queued, &rows()).unwrap());
        assert!(!db.fail_queued_review(queued, "no").unwrap());
        assert!(!db.is_reviewed(queued.game_id).unwrap());
    }

    #[test]
    fn a_failed_game_is_passed_over_until_it_is_queued_again() {
        let mut db = database();
        let (a, b) = (id_of(&db, "A"), id_of(&db, "B"));
        db.queue_reviews(&[a, b]).unwrap();
        let first = db.next_queued_review(0).unwrap().unwrap();
        assert!(db.fail_queued_review(first, "the engine stopped").unwrap());
        assert_eq!(waiting(&db), [b]);
        let queue = db.review_queue().unwrap();
        assert_eq!((queue.waiting, queue.positions, queue.failed), (1, 4, 1));
        let (listed, _) = db
            .find_games(&GameFilter::default(), SortBy::NEWEST, 10)
            .unwrap();
        let states: Vec<_> = listed.iter().rev().map(|game| game.queued).collect();
        let (failed, waits) = (Some(QueueState::Failed), Some(QueueState::Waiting));
        assert_eq!(states, [failed, waits, None, None]);
        assert_eq!(db.retry_failed_reviews().unwrap(), 1);
        assert_eq!(waiting(&db), [b, a]);
        assert_eq!(db.review_queue().unwrap().failed, 0);
    }

    #[test]
    fn the_queue_is_still_there_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.chal.sqlite");
        let mut db = Database::open(&path).unwrap();
        add_games(&mut db);
        let (a, c) = (id_of(&db, "A"), id_of(&db, "C"));
        db.queue_reviews(&[c, a]).unwrap();
        drop(db);
        assert_eq!(waiting(&Database::open(&path).unwrap()), [c, a]);
    }
}

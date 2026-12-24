// SPDX-License-Identifier: GPL-3.0-or-later
//! Stored game reviews: the engine's verdict on each main-line position of
//! a game, so a review is done once and reports can read it later.

use chal_core::Eval;
use rusqlite::{Connection, Row, params};

use crate::{Database, Result};

/// One reviewed position of a game's main line, as stored in `analyses`.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredAnalysis {
    /// 0 is the start position, 1 the position after the first move.
    pub ply: u32,
    /// The engine's `id name`, such as "Stockfish 17".
    pub engine_id: String,
    /// 0 when no engine was needed (checkmate or stalemate).
    pub depth: u32,
    /// From White's side; `None` for checkmate and stalemate.
    pub eval: Option<Eval>,
    /// The engine's best line from this position, in SAN.
    pub best_line: Vec<String>,
    /// How the move that led here was judged (`brilliant`, `great`, `best`,
    /// `good`, `inaccuracy`, `mistake`, `blunder`); `None` for the start
    /// position.
    pub classification: Option<String>,
    /// The review's explanation of the move that led here.
    pub explanation: Option<String>,
    /// The second-best move's evaluation from White's side, when the
    /// engine searched two lines.
    pub second_eval: Option<Eval>,
}

impl Database {
    /// Replaces the stored review of game `game_id` with `rows`. The game
    /// need not wait in the review queue any longer.
    pub fn save_analyses(&self, game_id: i64, rows: &[StoredAnalysis]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM review_queue WHERE game_id = ?1", [game_id])?;
        replace_analyses(&tx, game_id, rows)?;
        tx.commit()?;
        Ok(())
    }

    /// The stored review of game `game_id` in ply order; empty if it has
    /// not been reviewed.
    pub fn load_analyses(&self, game_id: i64) -> Result<Vec<StoredAnalysis>> {
        let mut statement = self.conn.prepare(
            "SELECT ply, engine_id, depth, score_cp, score_mate, pv, classification, explanation, \
             second_cp, second_mate FROM analyses WHERE game_id = ?1 ORDER BY ply",
        )?;
        let rows = statement.query_map([game_id], stored_analysis)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether game `game_id` has a stored review.
    pub fn is_reviewed(&self, game_id: i64) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM analyses WHERE game_id = ?1)",
            [game_id],
            |row| row.get(0),
        )?)
    }
}

/// Writes `rows` as the review of game `game_id`, inside a transaction.
pub(crate) fn replace_analyses(
    conn: &Connection,
    game_id: i64,
    rows: &[StoredAnalysis],
) -> Result<()> {
    conn.execute("DELETE FROM analyses WHERE game_id = ?1", [game_id])?;
    let mut insert = conn.prepare(
        "INSERT INTO analyses (game_id, ply, engine_id, depth, score_cp, score_mate, \
         best_move, pv, classification, explanation, second_cp, second_mate) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for row in rows {
        let (cp, mate) = split_eval(row.eval);
        let (second_cp, second_mate) = split_eval(row.second_eval);
        insert.execute(params![
            game_id,
            row.ply,
            row.engine_id,
            row.depth,
            cp,
            mate,
            row.best_line.first(),
            row.best_line.join(" "),
            row.classification,
            row.explanation,
            second_cp,
            second_mate,
        ])?;
    }
    Ok(())
}

/// An evaluation as the (centipawns, mate) column pair.
fn split_eval(eval: Option<Eval>) -> (Option<i32>, Option<i32>) {
    match eval {
        Some(Eval::Centipawns(cp)) => (Some(cp), None),
        Some(Eval::Mate(moves)) => (None, Some(moves)),
        None => (None, None),
    }
}

fn join_eval(cp: Option<i32>, mate: Option<i32>) -> Option<Eval> {
    match (cp, mate) {
        (_, Some(moves)) => Some(Eval::Mate(moves)),
        (Some(cp), None) => Some(Eval::Centipawns(cp)),
        (None, None) => None,
    }
}

fn stored_analysis(row: &Row) -> rusqlite::Result<StoredAnalysis> {
    let pv: Option<String> = row.get(5)?;
    Ok(StoredAnalysis {
        ply: row.get(0)?,
        engine_id: row.get(1)?,
        depth: row.get(2)?,
        eval: join_eval(row.get(3)?, row.get(4)?),
        best_line: pv
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
        classification: row.get(6)?,
        explanation: row.get(7)?,
        second_eval: join_eval(row.get(8)?, row.get(9)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database_with_game() -> (Database, i64) {
        let mut db = Database::open_in_memory().unwrap();
        let pgn = "[White \"A\"]\n[Black \"B\"]\n\n1. e4 e5 *\n";
        db.import_pgn(pgn.as_bytes(), |_| std::ops::ControlFlow::Continue(()))
            .unwrap();
        let id = db
            .conn
            .query_row("SELECT id FROM games", [], |row| row.get(0));
        (db, id.unwrap())
    }

    fn row(ply: u32, eval: Option<Eval>, line: &[&str]) -> StoredAnalysis {
        StoredAnalysis {
            ply,
            engine_id: "Stockfish 17".to_owned(),
            depth: 18,
            eval,
            best_line: line.iter().map(|m| (*m).to_owned()).collect(),
            classification: (ply > 0).then(|| "best".to_owned()),
            explanation: (ply > 0).then(|| "Opens lines.".to_owned()),
            second_eval: (ply == 1).then_some(Eval::Mate(-4)),
        }
    }

    #[test]
    fn saves_and_loads_a_review() {
        let (db, id) = database_with_game();
        assert!(!db.is_reviewed(id).unwrap());
        let rows = vec![
            row(0, Some(Eval::Centipawns(30)), &["e4", "e5"]),
            row(1, Some(Eval::Centipawns(25)), &["e5"]),
            row(2, Some(Eval::Mate(-3)), &[]),
        ];
        db.save_analyses(id, &rows).unwrap();
        assert!(db.is_reviewed(id).unwrap());
        assert_eq!(db.load_analyses(id).unwrap(), rows);
        let (listed, _) = db
            .find_games(&crate::GameFilter::default(), crate::SortBy::NEWEST, 10)
            .unwrap();
        assert!(listed[0].reviewed, "the game list marks reviewed games");
    }

    #[test]
    fn saving_again_replaces_the_old_review() {
        let (db, id) = database_with_game();
        db.save_analyses(id, &[row(0, None, &[]), row(1, None, &[])])
            .unwrap();
        db.save_analyses(id, &[row(0, Some(Eval::Centipawns(5)), &["d4"])])
            .unwrap();
        let loaded = db.load_analyses(id).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].best_line, ["d4"]);
    }

    #[test]
    fn a_game_without_a_review_loads_nothing() {
        let (db, id) = database_with_game();
        assert!(db.load_analyses(id).unwrap().is_empty());
    }
}

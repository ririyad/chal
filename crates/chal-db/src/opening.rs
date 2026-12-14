// SPDX-License-Identifier: GPL-3.0-or-later
//! Opening statistics from the position index: which moves were played
//! from a position, how often, and how they scored.

use chal_core::Color;
use rusqlite::params_from_iter;
use rusqlite::types::Value;

use crate::import::zobrist_key;
use crate::query::where_clause;
use crate::{Database, GameFilter, Result};

/// How one move from a position fared.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MoveStats {
    pub san: String,
    pub games: u64,
    pub white_wins: u64,
    pub draws: u64,
    pub black_wins: u64,
    /// Mean rating of each side, over the games that record one.
    pub white_elo: Option<f64>,
    pub black_elo: Option<f64>,
}

impl MoveStats {
    /// `side`'s score from 0 to 100, a draw counting half; `None` when no
    /// game has a result.
    pub fn score(&self, side: Color) -> Option<f64> {
        let decided = self.white_wins + self.draws + self.black_wins;
        if decided == 0 {
            return None;
        }
        let wins = match side {
            Color::White => self.white_wins,
            Color::Black => self.black_wins,
        };
        Some(100.0 * (wins as f64 + self.draws as f64 / 2.0) / decided as f64)
    }

    /// The mean rating of `side`'s players.
    pub fn elo(&self, side: Color) -> Option<f64> {
        match side {
            Color::White => self.white_elo,
            Color::Black => self.black_elo,
        }
    }
}

impl Database {
    /// The moves played from the position with Zobrist hash `zobrist` in
    /// games matching `filter` (its own position is ignored), most played
    /// first. Only positions within the indexed plies are found.
    pub fn opening_moves(&self, zobrist: u64, filter: &GameFilter) -> Result<Vec<MoveStats>> {
        let filter = GameFilter {
            position: None,
            ..filter.clone()
        };
        let (clause, filter_values) = where_clause(&filter);
        // A game that comes back to the position counts once per move.
        let sql = format!(
            "SELECT p.next_move, COUNT(*),
                    SUM(g.result = '1-0'), SUM(g.result = '1/2-1/2'), SUM(g.result = '0-1'),
                    AVG(g.white_elo), AVG(g.black_elo)
             FROM (SELECT DISTINCT game_id, next_move FROM positions
                   WHERE zobrist = ? AND next_move IS NOT NULL) AS p
             JOIN (SELECT id, result, white_elo, black_elo FROM games{clause}) AS g
               ON g.id = p.game_id
             GROUP BY p.next_move
             ORDER BY COUNT(*) DESC, p.next_move"
        );
        let mut values = vec![Value::Integer(zobrist_key(zobrist))];
        values.extend(filter_values);
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params_from_iter(values.iter()), |row| {
            let count = |i| row.get::<_, i64>(i).map(|n| u64::try_from(n).unwrap_or(0));
            Ok(MoveStats {
                san: row.get(0)?,
                games: count(1)?,
                white_wins: count(2)?,
                draws: count(3)?,
                black_wins: count(4)?,
                white_elo: row.get(5)?,
                black_elo: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use chal_core::Position;

    use super::*;

    fn game(white: &str, result: &str, elo: u32, moves: &str) -> String {
        format!(
            "[White \"{white}\"]\n[Black \"Opponent\"]\n[Result \"{result}\"]\n\
             [WhiteElo \"{elo}\"]\n[BlackElo \"2000\"]\n\n{moves} {result}\n\n"
        )
    }

    fn database() -> Database {
        let pgn = [
            game("A", "1-0", 2100, "1. e4 e5 2. Nf3"),
            game("B", "0-1", 2300, "1. e4 c5"),
            game("C", "1/2-1/2", 2200, "1. d4 d5"),
            game("D", "1-0", 2000, "1. e4 e5 2. Bc4"),
            game("E", "1-0", 2400, "1. Nf3 d5 2. d4"),
            game("F", "0-1", 1900, "1. d4 d5 2. Nf3 Nf6"),
        ]
        .concat();
        let mut db = Database::open_in_memory().unwrap();
        db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        db
    }

    #[test]
    fn counts_moves_from_the_start() {
        let db = database();
        let start = Position::start().zobrist();
        let moves = db.opening_moves(start, &GameFilter::default()).unwrap();
        let sans: Vec<&str> = moves.iter().map(|m| m.san.as_str()).collect();
        assert_eq!(sans, ["e4", "d4", "Nf3"]);
        let e4 = &moves[0];
        assert_eq!(
            (e4.games, e4.white_wins, e4.draws, e4.black_wins),
            (3, 2, 0, 1)
        );
        assert!((e4.score(Color::White).unwrap() - 200.0 / 3.0).abs() < 1e-9);
        assert!((e4.white_elo.unwrap() - 6400.0 / 3.0).abs() < 1e-9);
        assert_eq!(e4.elo(Color::Black), Some(2000.0));
    }

    fn after(moves: &[&str]) -> u64 {
        moves
            .iter()
            .fold(Position::start(), |position, san| {
                position.play_san(san).unwrap().0
            })
            .zobrist()
    }

    #[test]
    fn transpositions_meet_in_one_position() {
        let db = database();
        // Game E reaches this by 1. Nf3 d5 2. d4 and ends; game F by
        // 1. d4 d5 2. Nf3 and goes on with Nf6.
        let moves = db
            .opening_moves(after(&["d4", "d5", "Nf3"]), &GameFilter::default())
            .unwrap();
        assert_eq!(moves.len(), 1);
        assert_eq!((moves[0].san.as_str(), moves[0].games), ("Nf6", 1));
        let moves = db
            .opening_moves(after(&["Nf3", "d5", "d4"]), &GameFilter::default())
            .unwrap();
        assert_eq!(moves[0].san, "Nf6");
    }

    #[test]
    fn follows_the_filter() {
        let db = database();
        let filter = GameFilter {
            player: "B".to_owned(),
            colour: Some(Color::White),
            position: Some(12345),
            ..GameFilter::default()
        };
        let moves = db
            .opening_moves(Position::start().zobrist(), &filter)
            .unwrap();
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].black_wins, 1);
        assert_eq!(moves[0].score(Color::White), Some(0.0));
    }
}

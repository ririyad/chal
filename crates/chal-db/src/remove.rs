// SPDX-License-Identifier: GPL-3.0-or-later
//! Removing games.

use crate::{Database, Result};

/// How many games were removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub games: usize,
    /// Those of them that came from a sync, which now leaves them out.
    pub synced: usize,
}

impl Database {
    /// Removes the games with these ids, with their indexed positions and
    /// saved reviews, and returns how many there were. Ids that are not in
    /// the database are ignored. Either every game goes or, on an error,
    /// none does. Synced games are remembered, so that a sync does not
    /// bring them back until [`Database::sync_afresh`].
    pub fn remove_games(&mut self, ids: &[i64]) -> Result<Removed> {
        let tx = self.conn.transaction()?;
        let mut removed = Removed::default();
        {
            let mut remember = tx.prepare(
                "INSERT OR IGNORE INTO removed_games (source, source_id)
                 SELECT source, source_id FROM games WHERE id = ?1 AND source_id IS NOT NULL",
            )?;
            // Positions and analyses follow through ON DELETE CASCADE.
            let mut statement = tx.prepare("DELETE FROM games WHERE id = ?1")?;
            for id in ids {
                removed.synced += remember.execute([id])?;
                removed.games += statement.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use crate::{Database, GameFilter, Removed, SortBy, StoredAnalysis};

    const PGN: &str = "[White \"A\"]\n[Black \"B\"]\n\n1. e4 e5 *\n\n\
                       [White \"C\"]\n[Black \"D\"]\n\n1. d4 d5 *\n\n\
                       [White \"E\"]\n[Black \"F\"]\n\n1. c4 c5 *\n\n";

    fn import(db: &mut Database) -> usize {
        db.import_pgn(PGN.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap()
            .added
    }

    fn rows(db: &Database, table: &str) -> i64 {
        db.conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn id_of(db: &Database, white: &str) -> i64 {
        let filter = GameFilter {
            player: white.to_owned(),
            ..GameFilter::default()
        };
        db.find_games(&filter, SortBy::NEWEST, 1).unwrap().0[0].id
    }

    fn analysis() -> StoredAnalysis {
        StoredAnalysis {
            ply: 0,
            engine_id: "Stockfish 17".to_owned(),
            depth: 18,
            eval: None,
            best_line: Vec::new(),
            classification: None,
            explanation: None,
            second_eval: None,
        }
    }

    #[test]
    fn removes_only_the_chosen_games_with_everything_about_them() {
        let mut db = Database::open_in_memory().unwrap();
        import(&mut db);
        let (a, c, e) = (id_of(&db, "A"), id_of(&db, "C"), id_of(&db, "E"));
        for id in [a, e] {
            db.save_analyses(id, &[analysis()]).unwrap();
        }

        let removed = Removed {
            games: 2,
            synced: 0,
        };
        assert_eq!(db.remove_games(&[a, c]).unwrap(), removed);

        assert_eq!(db.game_count().unwrap(), 1);
        assert!(db.game_pgn(a).unwrap().is_none());
        assert!(db.game_pgn(e).unwrap().is_some());
        // The start position and two moves of the game that stayed.
        assert_eq!(rows(&db, "positions"), 3);
        assert!(db.is_reviewed(e).unwrap());
        assert_eq!(rows(&db, "analyses"), 1);
    }

    #[test]
    fn unknown_ids_are_ignored() {
        let mut db = Database::open_in_memory().unwrap();
        import(&mut db);
        assert_eq!(db.remove_games(&[999]).unwrap(), Removed::default());
        assert_eq!(db.remove_games(&[]).unwrap(), Removed::default());
        assert_eq!(db.game_count().unwrap(), 3);
    }

    #[test]
    fn a_removed_game_can_be_imported_again() {
        let mut db = Database::open_in_memory().unwrap();
        import(&mut db);
        let a = id_of(&db, "A");
        db.remove_games(&[a]).unwrap();
        assert_eq!(import(&mut db), 1);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Games as PGN for other chess programs, with as much of the user's work
//! as they ask for.

use std::io::{self, Write};

use chal_core::{Eval, Game, NodeId};
use chal_db::{Database, DbError, StoredAnalysis};
use chal_pgn::{read_games, write_game};
use thiserror::Error;

/// What goes into the file besides the game's tags and moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportOptions {
    pub side_lines: bool,
    /// Comments, the symbols and clock times that came with the game.
    pub comments: bool,
    /// Evaluations, and `?!`, `?`, `??`, `!` and `!!` from Chal's review.
    pub review: bool,
}

/// What a review said about one main-line move.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewMark {
    /// 1 is the first move.
    pub ply: usize,
    /// As stored: `brilliant`, `great`, `mistake` and so on.
    pub classification: Option<String>,
    pub eval: Option<Eval>,
}

impl From<StoredAnalysis> for ReviewMark {
    fn from(row: StoredAnalysis) -> Self {
        Self {
            ply: usize::try_from(row.ply).unwrap_or(usize::MAX),
            classification: row.classification,
            eval: row.eval,
        }
    }
}

#[derive(Debug, Error)]
pub enum ExportError {
    #[error(transparent)]
    Database(#[from] DbError),
    #[error("could not write the file: {0}")]
    Io(#[from] io::Error),
}

/// `game` as PGN. Its first `plies` main-line moves were played; the user
/// added any after them, so those are written as a side line.
pub fn export_game(
    game: &Game,
    plies: usize,
    marks: &[ReviewMark],
    options: ExportOptions,
) -> String {
    let line: Vec<NodeId> = std::iter::successors(Some(Game::ROOT), |&id| game.next(id))
        .take(plies + 1)
        .collect();
    let end = line.last().copied().unwrap_or(Game::ROOT);
    let mut out = if options.side_lines {
        let mut out = game.clone();
        out.move_rest_to_side_line(end);
        out
    } else {
        let mut out = game.ending_at(end);
        for &id in &line {
            out.node_mut(id).children.truncate(1);
        }
        out
    };
    for index in 0..out.len() {
        let node = out.node_mut(NodeId(index));
        if !options.comments {
            node.comment.clear();
            node.nags.clear();
            node.clock = None;
        }
        if !options.review {
            node.eval = None;
        }
    }
    if options.review {
        for mark in marks.iter().filter(|mark| mark.ply > 0) {
            if let Some(&id) = line.get(mark.ply) {
                add_mark(&mut out, id, mark);
            }
        }
    }
    write_game(&out)
}

fn add_mark(game: &mut Game, id: NodeId, mark: &ReviewMark) {
    let node = game.node_mut(id);
    if mark.eval.is_some() {
        node.eval = mark.eval;
    }
    // 1 to 6 are the move symbols; one that came with the game stays.
    let marked = node.nags.iter().any(|nag| (1..=6).contains(nag));
    if let (false, Some(nag)) = (marked, mark.classification.as_deref().and_then(nag)) {
        node.nags.insert(0, nag);
    }
}

/// PGN's code for a judgement's symbol.
fn nag(classification: &str) -> Option<u8> {
    match classification {
        "great" => Some(1),
        "mistake" => Some(2),
        "brilliant" => Some(3),
        "blunder" => Some(4),
        "inaccuracy" => Some(6),
        _ => None,
    }
}

/// Writes games `ids` from `db` to `out` one after another, and returns how
/// many there were. Ids that are no longer in the database are passed over.
pub fn export_games(
    db: &Database,
    ids: &[i64],
    options: ExportOptions,
    out: &mut impl Write,
) -> Result<usize, ExportError> {
    let mut written = 0;
    for &id in ids {
        let Some(stored) = db.board_game(id)? else {
            continue;
        };
        let Some(Ok(Ok(game))) = read_games(stored.pgn.as_bytes()).next() else {
            continue;
        };
        let marks: Vec<ReviewMark> = db.load_analyses(id)?.into_iter().map(Into::into).collect();
        if written > 0 {
            writeln!(out)?;
        }
        out.write_all(export_game(&game, stored.plies, &marks, options).as_bytes())?;
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: ExportOptions = ExportOptions {
        side_lines: true,
        comments: true,
        review: true,
    };
    const NONE: ExportOptions = ExportOptions {
        side_lines: false,
        comments: false,
        review: false,
    };
    const PGN: &str = "[White \"A\"]\n[Result \"0-1\"]\n\n\
        1. f3 $6 { Odd. [%clk 0:01:00] } 1... e5 (1... d5 2. e4) 2. g4 Qh4# 0-1\n";

    fn read(pgn: &str) -> Game {
        read_games(pgn.as_bytes()).next().unwrap().unwrap().unwrap()
    }

    fn marks() -> Vec<ReviewMark> {
        let mark = |ply, class: &str, cp| ReviewMark {
            ply,
            classification: Some(class.to_owned()),
            eval: Some(Eval::Centipawns(cp)),
        };
        vec![
            mark(0, "best", 20),
            mark(1, "mistake", -40),
            mark(3, "blunder", -900),
        ]
    }

    #[test]
    fn everything_or_only_the_moves() {
        let game = read(PGN);
        // The writer wraps long lines.
        let all = export_game(&game, 4, &marks(), ALL).replace('\n', " ");
        assert!(all.contains("1. f3 $6 {"), "{all}");
        assert!(all.contains("(1... d5 2. e4)"), "{all}");
        assert!(all.contains("2. g4 $4 { [%eval -9.00] }"), "{all}");
        assert_eq!(
            export_game(&game, 4, &marks(), NONE),
            "[White \"A\"]\n[Result \"0-1\"]\n\n1. f3 e5 2. g4 Qh4# 0-1\n"
        );
    }

    #[test]
    fn moves_added_after_the_end_become_a_side_line() {
        let game = read("1. e4 e5 2. Nf3 Nc6 *");
        assert_eq!(
            export_game(&game, 2, &[], ALL),
            "1. e4 e5 (1... e5 2. Nf3 Nc6) *\n"
        );
        assert_eq!(export_game(&game, 2, &[], NONE), "1. e4 e5 *\n");
    }

    #[test]
    fn several_games_read_back_as_they_were() {
        let mut db = Database::open_in_memory().unwrap();
        let (first, _) = db.add_game(&read(PGN)).unwrap();
        let (second, _) = db.add_game(&read("1. d4 d5 *")).unwrap();
        db.save_edits(second, "1. d4 d5 (1... Nf6) *", std::time::Duration::ZERO)
            .unwrap();
        let mut out = Vec::new();
        let count = export_games(&db, &[first, 99, second], ALL, &mut out).unwrap();
        assert_eq!(count, 2);
        let games: Vec<Game> = read_games(&out[..]).map(|g| g.unwrap().unwrap()).collect();
        assert_eq!(
            games,
            [read(PGN), read("[Result \"*\"]\n\n1. d4 d5 (1... Nf6) *")].map(|mut g| {
                g.tags
                    .retain(|(name, value)| name != "Result" || value != "*");
                g
            })
        );
    }
}

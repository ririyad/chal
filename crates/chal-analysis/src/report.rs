// SPDX-License-Identifier: GPL-3.0-or-later
//! The error report: inaccuracies, mistakes and blunders across many
//! reviewed games, counted by game phase, colour, what went wrong and the
//! time left on the clock.

use std::time::Duration;

use chal_core::{Color, Game, Position};
use chal_db::{Database, DbError, GameFilter, GameListing, SortBy};
use shakmaty::{Position as _, Role};

use crate::{Classification, MoveJudgement, judge_moves, mistake_facts, review_from_stored};

/// The default selection: the last 50 reviewed games (CLAUDE.md).
pub const DEFAULT_GAMES: usize = 50;

/// Pieces (not pawns or kings) worth at most this much in all, counting
/// both sides with knight and bishop 3, rook 5 and queen 9, mean an
/// endgame. The start position has 62.
const ENDGAME_MATERIAL: i32 = 26;

/// Moves up to this number are the opening, unless it is already an endgame.
const OPENING_MOVES: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Phase {
    Opening,
    Middlegame,
    Endgame,
}

impl Phase {
    pub const ALL: [Phase; 3] = [Phase::Opening, Phase::Middlegame, Phase::Endgame];

    /// The phase a move is played in, from the position before it.
    pub fn of(position: &Position) -> Phase {
        let board = position.as_chess().board();
        let pieces: i32 = board
            .occupied()
            .into_iter()
            .filter_map(|square| board.role_at(square))
            .map(|role| match role {
                Role::Knight | Role::Bishop => 3,
                Role::Rook => 5,
                Role::Queen => 9,
                Role::Pawn | Role::King => 0,
            })
            .sum();
        if pieces <= ENDGAME_MATERIAL {
            Phase::Endgame
        } else if position.fullmove_number() <= OPENING_MOVES {
            Phase::Opening
        } else {
            Phase::Middlegame
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Phase::Opening => "Opening",
            Phase::Middlegame => "Middlegame",
            Phase::Endgame => "Endgame",
        }
    }
}

/// Time left on the mover's clock after an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClockBand {
    Under30s,
    Under1m,
    Under3m,
    Plenty,
}

impl ClockBand {
    pub const ALL: [ClockBand; 4] = [
        ClockBand::Under30s,
        ClockBand::Under1m,
        ClockBand::Under3m,
        ClockBand::Plenty,
    ];

    pub fn of(left: Duration) -> ClockBand {
        match left.as_secs() {
            0..30 => ClockBand::Under30s,
            30..60 => ClockBand::Under1m,
            60..180 => ClockBand::Under3m,
            _ => ClockBand::Plenty,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ClockBand::Under30s => "Under 30 s left",
            ClockBand::Under1m => "30 s to 1 min left",
            ClockBand::Under3m => "1 to 3 min left",
            ClockBand::Plenty => "3 min or more left",
        }
    }
}

/// Inaccuracies, mistakes and blunders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub inaccuracies: usize,
    pub mistakes: usize,
    pub blunders: usize,
}

impl Counts {
    fn add(&mut self, classification: Classification) {
        match classification {
            Classification::Inaccuracy => self.inaccuracies += 1,
            Classification::Mistake => self.mistakes += 1,
            Classification::Blunder => self.blunders += 1,
            Classification::Brilliant
            | Classification::Great
            | Classification::Best
            | Classification::Good => {}
        }
    }

    pub fn total(&self) -> usize {
        self.inaccuracies + self.mistakes + self.blunders
    }
}

/// One weak move, with what is needed to find it again.
#[derive(Clone, Debug, PartialEq)]
pub struct ErrorEntry {
    pub game_id: i64,
    /// "White – Black".
    pub players: String,
    pub date: String,
    /// Ply of the move in the main line: 1 is White's first move.
    pub ply: u32,
    /// "12... Nf6".
    pub move_text: String,
    pub mover: Color,
    pub classification: Classification,
    pub phase: Phase,
    /// What went wrong, such as "left a piece hanging" or "allowed a fork".
    pub tags: Vec<String>,
    pub clock: Option<Duration>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ErrorReport {
    /// Reviewed games read.
    pub games: usize,
    /// Moves counted (by the chosen player, or by both sides).
    pub moves: usize,
    /// Newest game first, then in move order.
    pub entries: Vec<ErrorEntry>,
}

impl ErrorReport {
    pub fn totals(&self) -> Counts {
        let mut counts = Counts::default();
        for entry in &self.entries {
            counts.add(entry.classification);
        }
        counts
    }

    pub fn by_phase(&self) -> Vec<(Phase, Counts)> {
        Phase::ALL
            .iter()
            .map(|&phase| (phase, self.count(|e| e.phase == phase)))
            .collect()
    }

    pub fn by_colour(&self) -> Vec<(Color, Counts)> {
        [Color::White, Color::Black]
            .iter()
            .map(|&colour| (colour, self.count(|e| e.mover == colour)))
            .collect()
    }

    /// Only the bands that have errors; empty when no game has clocks.
    pub fn by_clock(&self) -> Vec<(ClockBand, Counts)> {
        ClockBand::ALL
            .iter()
            .map(|&band| {
                let counts = self.count(|e| e.clock.map(ClockBand::of) == Some(band));
                (band, counts)
            })
            .filter(|(_, counts)| counts.total() > 0)
            .collect()
    }

    /// Each tag with its counts, most frequent first.
    pub fn by_tag(&self) -> Vec<(String, Counts)> {
        let mut tags: Vec<String> = self
            .entries
            .iter()
            .flat_map(|e| e.tags.iter().cloned())
            .collect();
        tags.sort();
        tags.dedup();
        let mut counted: Vec<(String, Counts)> = tags
            .into_iter()
            .map(|tag| {
                let counts = self.count(|e| e.tags.contains(&tag));
                (tag, counts)
            })
            .collect();
        counted.sort_by(|a, b| b.1.total().cmp(&a.1.total()).then(a.0.cmp(&b.0)));
        counted
    }

    fn count(&self, keep: impl Fn(&ErrorEntry) -> bool) -> Counts {
        let mut counts = Counts::default();
        for entry in self.entries.iter().filter(|e| keep(e)) {
            counts.add(entry.classification);
        }
        counts
    }
}

/// The error report over the newest `limit` reviewed games matching
/// `filter`. With a player in the filter, only that player's moves count;
/// otherwise both sides' do. Games whose stored review no longer fits are
/// skipped.
pub fn error_report(
    db: &Database,
    filter: &GameFilter,
    limit: usize,
) -> Result<ErrorReport, DbError> {
    let filter = GameFilter {
        reviewed: true,
        ..filter.clone()
    };
    let (games, _) = db.find_games(&filter, SortBy::Newest, limit)?;
    let mut report = ErrorReport::default();
    for listing in &games {
        let Some(game) = db.game(listing.id)? else {
            continue;
        };
        let rows = db.load_analyses(listing.id)?;
        let Some(review) = review_from_stored(&game, &rows) else {
            continue;
        };
        let sides = counted_sides(listing, &filter);
        report.games += 1;
        for judgement in judge_moves(&game, &review) {
            if !sides.contains(&judgement.mover) {
                continue;
            }
            report.moves += 1;
            if let Some(entry) = entry(listing, &game, &review, &judgement) {
                report.entries.push(entry);
            }
        }
    }
    Ok(report)
}

/// Whose moves count in `game`: the filter's player's side(s), or both.
fn counted_sides(game: &GameListing, filter: &GameFilter) -> Vec<Color> {
    let player = filter.player.trim().to_lowercase();
    if player.is_empty() {
        return vec![Color::White, Color::Black];
    }
    let plays = |name: &str| name.to_lowercase().contains(&player);
    [(Color::White, &game.white), (Color::Black, &game.black)]
        .into_iter()
        .filter(|&(colour, name)| plays(name) && filter.colour.is_none_or(|c| c == colour))
        .map(|(colour, _)| colour)
        .collect()
}

fn entry(
    listing: &GameListing,
    game: &Game,
    review: &crate::GameReview,
    judgement: &MoveJudgement,
) -> Option<ErrorEntry> {
    let facts = mistake_facts(game, review, judgement)?;
    let node = game.node(judgement.node);
    let before = &game.node(node.parent?).position;
    let played = node.played.as_ref()?;
    let number = before.fullmove_number();
    let dots = if judgement.mover == Color::White {
        "."
    } else {
        "..."
    };
    let ply = 2 * (number - 1) + u32::from(judgement.mover == Color::Black) + 1;
    Some(ErrorEntry {
        game_id: listing.id,
        players: format!("{} – {}", listing.white, listing.black),
        date: listing.date.clone(),
        ply,
        move_text: format!("{number}{dots} {}", played.san),
        mover: judgement.mover,
        classification: judgement.classification,
        phase: Phase::of(before),
        tags: tags(&facts),
        clock: node.clock,
    })
}

/// What went wrong, in a few words each.
fn tags(facts: &crate::MistakeFacts) -> Vec<String> {
    let mut tags = Vec::new();
    if facts.opponent_mate.is_some() {
        tags.push("allowed a mate".to_owned());
    }
    if facts.missed_mate.is_some() {
        tags.push("missed a mate".to_owned());
    }
    if facts.played_hangs {
        tags.push("left a piece hanging".to_owned());
    }
    if let Some((_, refutation)) = &facts.refutation {
        for tactic in &refutation.tactics {
            tags.push(format!("allowed a {}", tactic.name()));
        }
    }
    if let Some((_, best)) = &facts.best {
        for tactic in &best.tactics {
            tags.push(format!("missed a {}", tactic.name()));
        }
    }
    tags.dedup();
    if tags.is_empty() {
        tags.push("no simple tactic".to_owned());
    }
    tags
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use chal_core::{Eval, NodeId};

    use super::*;
    use crate::{GameReview, PositionReview, stored_review};

    fn position_after(moves: &[&str]) -> Position {
        moves.iter().fold(Position::start(), |position, san| {
            position.play_san(san).unwrap().0
        })
    }

    #[test]
    fn phases_follow_move_number_and_material() {
        assert_eq!(Phase::of(&Position::start()), Phase::Opening);
        let endgame = Position::from_fen("4k3/8/8/8/8/8/4P3/R3K3 w - - 0 5").unwrap();
        assert_eq!(Phase::of(&endgame), Phase::Endgame);
        let middlegame =
            Position::from_fen("r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 0 15")
                .unwrap();
        assert_eq!(Phase::of(&middlegame), Phase::Middlegame);
        assert_eq!(Phase::of(&position_after(&["e4", "e5"])), Phase::Opening);
    }

    #[test]
    fn clock_bands() {
        assert_eq!(ClockBand::of(Duration::from_secs(5)), ClockBand::Under30s);
        assert_eq!(ClockBand::of(Duration::from_secs(45)), ClockBand::Under1m);
        assert_eq!(ClockBand::of(Duration::from_secs(120)), ClockBand::Under3m);
        assert_eq!(ClockBand::of(Duration::from_secs(600)), ClockBand::Plenty);
    }

    /// Scholar's mate, with Black's 3... Nf6?? judged a blunder and clocks.
    fn reviewed_database() -> Database {
        let pgn = "[White \"Rashed\"]\n[Black \"Friend\"]\n[Result \"1-0\"]\n\
                   [Date \"2026.12.01\"]\n\n\
                   1. e4 { [%clk 0:05:00] } e5 { [%clk 0:05:00] } 2. Qh5 { [%clk 0:04:50] } \
                   Nc6 { [%clk 0:04:40] } 3. Bc4 { [%clk 0:04:30] } Nf6 { [%clk 0:00:20] } \
                   4. Qxf7# 1-0\n\n\
                   [White \"Friend\"]\n[Black \"Rashed\"]\n[Result \"*\"]\n\n1. d4 *\n";
        let mut db = Database::open_in_memory().unwrap();
        db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        let (games, _) = db
            .find_games(
                &GameFilter {
                    player: "Rashed".into(),
                    colour: Some(Color::White),
                    ..GameFilter::default()
                },
                SortBy::Newest,
                10,
            )
            .unwrap();
        let id = games[0].id;
        let game = db.game(id).unwrap().unwrap();
        let cp = |cp| Some(Eval::Centipawns(cp));
        let evals = [
            (cp(30), vec!["e4"]),
            (cp(25), vec!["e5"]),
            (cp(30), vec!["Nf3"]),
            (cp(-20), vec!["Nc6"]),
            (cp(0), vec!["Bc4"]),
            (cp(-10), vec!["g6"]),
            (Some(Eval::Mate(1)), vec!["Qxf7#"]),
            (None, vec![]),
        ];
        let review = GameReview {
            positions: evals
                .into_iter()
                .enumerate()
                .map(|(i, (eval, line))| PositionReview {
                    node: NodeId(i),
                    white_win: eval.map_or(100.0, Eval::white_win_percent),
                    eval,
                    best_line: line.into_iter().map(str::to_owned).collect(),
                    depth: Some(18),
                    second_eval: None,
                })
                .collect(),
        };
        db.save_analyses(id, &stored_review(&game, &review, "test"))
            .unwrap();
        db
    }

    #[test]
    fn counts_the_reviewed_games_errors() {
        let db = reviewed_database();
        let report = error_report(&db, &GameFilter::default(), DEFAULT_GAMES).unwrap();
        assert_eq!(report.games, 1, "the unreviewed game is left out");
        assert_eq!(report.moves, 7);
        let blunder = report
            .entries
            .iter()
            .find(|e| e.classification == Classification::Blunder)
            .unwrap();
        assert_eq!(blunder.move_text, "3... Nf6");
        assert_eq!(blunder.ply, 6);
        assert_eq!(blunder.mover, Color::Black);
        assert_eq!(blunder.phase, Phase::Opening);
        assert_eq!(blunder.clock, Some(Duration::from_secs(20)));
        assert!(blunder.tags.contains(&"allowed a mate".to_owned()));
        assert_eq!(report.by_clock()[0].0, ClockBand::Under30s);
        let black = report.by_colour()[1].1;
        assert_eq!(black.blunders, 1);
        assert!(
            report
                .by_tag()
                .iter()
                .any(|(tag, _)| tag == "allowed a mate")
        );
    }

    #[test]
    fn a_player_in_the_filter_counts_only_their_moves() {
        let db = reviewed_database();
        let filter = GameFilter {
            player: "rashed".into(),
            ..GameFilter::default()
        };
        let report = error_report(&db, &filter, DEFAULT_GAMES).unwrap();
        assert_eq!(report.moves, 4, "only White's four moves");
        assert!(report.entries.iter().all(|e| e.mover == Color::White));
        assert_eq!(report.totals().blunders, 0);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The style profile: how a player tends to play, read from their games.
//! Most measures need only the moves; sacrifices and accuracy by phase use
//! the saved reviews.

use std::collections::HashSet;

use chal_core::{Color, Game, NodeId};
use chal_db::{Database, DbError, GameFilter, GameListing, SortBy};

use crate::facts::{Castle, MoveFacts, move_facts};
use crate::{Classification, Phase, judge_moves, review_from_stored};

/// A sacrifice gives up at least this much material (pawn 1, knight and
/// bishop 3, rook 5, queen 9), counted after the player's next move so an
/// exchange that is simply taken back does not count.
const SACRIFICE: i32 = 2;

/// Plies of the opening that name a "line" for repertoire breadth.
const LINE_PLIES: usize = 4;

/// What the measures are counted from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleStats {
    pub games: usize,
    pub wins: usize,
    /// Won games that ended in an endgame position.
    pub endgame_wins: usize,
    /// Won games that ended in checkmate.
    pub mate_wins: usize,
    /// The player's moves, checks and captures.
    pub moves: usize,
    pub checks: usize,
    pub captures: usize,
    pub castled_kingside: usize,
    pub castled_queenside: usize,
    /// Plies of all games together.
    pub plies: usize,
    /// The player's first moves (with the replies), one entry per line.
    pub lines: HashSet<String>,
    pub reviewed: usize,
    /// Sound sacrifices: material given up by a move judged best or good.
    pub sacrifices: usize,
    /// Sum and count of move accuracy by phase, from reviewed games.
    pub accuracy: [(f64, usize); 3],
}

/// One line of the profile: what it measures, the number, and a reading.
#[derive(Clone, Debug, PartialEq)]
pub struct StyleMeasure {
    pub name: String,
    pub value: String,
    pub reading: String,
}

/// The profile of the player named in `filter` over their newest `limit`
/// games matching it; `None` without a player name.
pub fn style_profile(
    db: &Database,
    filter: &GameFilter,
    limit: usize,
) -> Result<Option<StyleStats>, DbError> {
    let player = filter.player.trim().to_lowercase();
    if player.is_empty() {
        return Ok(None);
    }
    let (games, _) = db.find_games(filter, SortBy::Newest, limit)?;
    let mut stats = StyleStats::default();
    for listing in &games {
        let Some(side) = side_of(listing, &player, filter.colour) else {
            continue;
        };
        let Some(game) = db.game(listing.id)? else {
            continue;
        };
        add_game(&mut stats, &game, listing, side);
        let rows = db.load_analyses(listing.id)?;
        if let Some(review) = review_from_stored(&game, &rows) {
            add_review(&mut stats, &game, &review, side);
        }
    }
    Ok(Some(stats))
}

fn side_of(game: &GameListing, player: &str, colour: Option<Color>) -> Option<Color> {
    let plays = |name: &str| name.to_lowercase().contains(player);
    [(Color::White, &game.white), (Color::Black, &game.black)]
        .into_iter()
        .find(|&(c, name)| plays(name) && colour.is_none_or(|wanted| wanted == c))
        .map(|(c, _)| c)
}

/// Main-line nodes after the start, with each move's facts.
fn main_line(game: &Game) -> Vec<(NodeId, MoveFacts)> {
    std::iter::successors(game.next(Game::ROOT), |&id| game.next(id))
        .filter_map(|id| {
            let node = game.node(id);
            let before = &game.node(node.parent?).position;
            Some((id, move_facts(before, &node.played.as_ref()?.san)?))
        })
        .collect()
}

fn add_game(stats: &mut StyleStats, game: &Game, listing: &GameListing, side: Color) {
    let moves = main_line(game);
    stats.games += 1;
    stats.plies += moves.len();
    let won = matches!(
        (listing.result.as_str(), side),
        ("1-0", Color::White) | ("0-1", Color::Black)
    );
    if won {
        stats.wins += 1;
        let last = moves.last().map_or(Game::ROOT, |(id, _)| *id);
        let end = &game.node(last).position;
        if end.is_checkmate() {
            stats.mate_wins += 1;
        }
        if Phase::of(end) == Phase::Endgame {
            stats.endgame_wins += 1;
        }
    }
    let line: Vec<&str> = moves
        .iter()
        .take(LINE_PLIES)
        .filter_map(|(id, _)| game.node(*id).played.as_ref().map(|p| p.san.as_str()))
        .collect();
    if !line.is_empty() {
        stats.lines.insert(format!("{side:?} {}", line.join(" ")));
    }
    for (_, facts) in moves.iter().filter(|(_, f)| f.mover == side) {
        stats.moves += 1;
        stats.checks += usize::from(facts.check);
        stats.captures += usize::from(facts.captured.is_some());
        match facts.castled {
            Some(Castle::Kingside) => stats.castled_kingside += 1,
            Some(Castle::Queenside) => stats.castled_queenside += 1,
            None => {}
        }
    }
}

fn add_review(stats: &mut StyleStats, game: &Game, review: &crate::GameReview, side: Color) {
    stats.reviewed += 1;
    let moves = main_line(game);
    // Material from the player's side before each ply and after the last.
    let sign = if side == Color::White { 1 } else { -1 };
    let mut material: Vec<i32> = moves
        .iter()
        .map(|(_, f)| sign * f.material_before)
        .collect();
    if let Some((_, last)) = moves.last() {
        material.push(sign * last.material_after);
    }
    for judgement in judge_moves(game, review).iter().filter(|j| j.mover == side) {
        let Some(ply) = moves.iter().position(|(id, _)| *id == judgement.node) else {
            continue;
        };
        if let Some(before) = game.node(judgement.node).parent {
            let phase = Phase::of(&game.node(before).position) as usize;
            stats.accuracy[phase].0 += judgement.accuracy;
            stats.accuracy[phase].1 += 1;
        }
        let sound = matches!(
            judgement.classification,
            Classification::Brilliant
                | Classification::Great
                | Classification::Best
                | Classification::Good
        );
        let later = material.get(ply + 3).or(material.last());
        if let (true, Some(&start), Some(&later)) = (sound, material.get(ply), later)
            && start - later >= SACRIFICE
        {
            stats.sacrifices += 1;
        }
    }
}

impl StyleStats {
    /// The measures with plain-English readings, in display order.
    pub fn measures(&self) -> Vec<StyleMeasure> {
        let games = self.games.max(1) as f64;
        let per_game = |n: usize| n as f64 / games;
        let mut measures = vec![
            self.wins_measure(),
            measure(
                "Checks per game",
                format!("{:.1}", per_game(self.checks)),
                reading(
                    per_game(self.checks),
                    (2.0, "You rarely give check; you prefer quiet pressure."),
                    (5.0, "You give check about as often as most players."),
                    "You check a lot: you like forcing play against the king.",
                ),
            ),
            measure(
                "Captures per game",
                format!("{:.1}", per_game(self.captures)),
                reading(
                    per_game(self.captures),
                    (8.0, "You keep pieces on the board and the tension high."),
                    (14.0, "You trade at a normal rate."),
                    "You trade a lot and like to simplify.",
                ),
            ),
            self.castling_measure(),
            measure(
                "Average game length",
                format!("{:.0} moves", self.plies as f64 / games / 2.0),
                reading(
                    self.plies as f64 / games / 2.0,
                    (25.0, "Your games are short: they are decided early."),
                    (45.0, "Your games run to a normal length."),
                    "Your games are long: you play on into the endgame.",
                ),
            ),
            self.repertoire_measure(),
        ];
        if self.reviewed > 0 {
            measures.push(self.sacrifice_measure());
            measures.push(self.accuracy_measure());
        }
        measures
    }

    fn wins_measure(&self) -> StyleMeasure {
        if self.wins == 0 {
            return measure(
                "Wins",
                "0".to_owned(),
                "No wins in these games yet.".to_owned(),
            );
        }
        let endgame = 100.0 * self.endgame_wins as f64 / self.wins as f64;
        let value = format!(
            "{} wins: {:.0}% in the endgame, {:.0}% earlier ({} by mate)",
            self.wins,
            endgame,
            100.0 - endgame,
            self.mate_wins
        );
        let text = if endgame >= 50.0 {
            "You win more often by grinding out endgames than by attacking."
        } else {
            "You win more often in the middlegame, by attack or tactics, than in the endgame."
        };
        measure("How you win", value, text.to_owned())
    }

    fn castling_measure(&self) -> StyleMeasure {
        let games = self.games.max(1) as f64;
        let castled = self.castled_kingside + self.castled_queenside;
        let value = format!(
            "{:.0}% of games: {} kingside, {} queenside",
            100.0 * castled as f64 / games,
            self.castled_kingside,
            self.castled_queenside
        );
        let text = if (castled as f64) < games * 0.6 {
            "You often leave your king in the centre. Castling earlier would keep it safer."
        } else if self.castled_queenside * 3 >= castled.max(1) {
            "You castle queenside quite often, which points to sharp, opposite-side games."
        } else {
            "You castle regularly, mostly kingside."
        };
        measure("Castling", value, text.to_owned())
    }

    fn repertoire_measure(&self) -> StyleMeasure {
        let lines = self.lines.len();
        let share = lines as f64 / self.games.max(1) as f64;
        measure(
            "Opening variety",
            format!(
                "{lines} different first-two-move lines in {} games",
                self.games
            ),
            reading(
                share,
                (0.3, "You stick to a narrow repertoire and know it well."),
                (0.6, "Your repertoire is fairly broad."),
                "You vary your openings a lot.",
            ),
        )
    }

    fn sacrifice_measure(&self) -> StyleMeasure {
        let per_game = self.sacrifices as f64 / self.reviewed as f64;
        measure(
            "Sound sacrifices",
            format!("{} in {} reviewed games", self.sacrifices, self.reviewed),
            reading(
                per_game,
                (0.1, "You rarely give up material: a solid, careful player."),
                (0.3, "You sacrifice now and then when it works."),
                "You often give up material for the initiative, and the engine agrees.",
            ),
        )
    }

    fn accuracy_measure(&self) -> StyleMeasure {
        let mean = |(sum, count): (f64, usize)| (count > 0).then(|| sum / count as f64);
        let parts: Vec<String> = Phase::ALL
            .iter()
            .zip(self.accuracy)
            .filter_map(|(phase, a)| mean(a).map(|m| format!("{} {m:.0}", phase.name())))
            .collect();
        let phases: Vec<(Phase, f64)> = Phase::ALL
            .iter()
            .zip(self.accuracy)
            .filter_map(|(phase, a)| mean(a).map(|m| (*phase, m)))
            .collect();
        // A weakest phase needs at least two to compare.
        let weakest = phases
            .iter()
            .copied()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|_| phases.len() > 1);
        let text = weakest.map_or_else(String::new, |(phase, _)| {
            format!(
                "Your {} is your weakest phase; that is where study pays most.",
                phase.name().to_lowercase()
            )
        });
        measure("Accuracy by phase", parts.join(", "), text)
    }
}

fn measure(name: &str, value: String, reading: String) -> StyleMeasure {
    StyleMeasure {
        name: name.to_owned(),
        value,
        reading,
    }
}

/// The first text whose bound `value` is under, or `high`.
fn reading(value: f64, low: (f64, &str), mid: (f64, &str), high: &str) -> String {
    if value < low.0 {
        low.1
    } else if value < mid.0 {
        mid.1
    } else {
        high
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use super::*;

    fn database() -> Database {
        let pgn = "[White \"Rashed\"]\n[Black \"A\"]\n[Result \"1-0\"]\n[Date \"2026.12.01\"]\n\n\
                   1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6 4. Qxf7# 1-0\n\n\
                   [White \"B\"]\n[Black \"Rashed\"]\n[Result \"1-0\"]\n[Date \"2026.12.02\"]\n\n\
                   1. e4 e5 2. Nf3 Nf6 3. Bc4 Bc5 4. O-O O-O 5. d3 d6 1-0\n\n\
                   [White \"C\"]\n[Black \"D\"]\n[Result \"0-1\"]\n\n1. d4 d5 0-1\n";
        let mut db = Database::open_in_memory().unwrap();
        db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        db
    }

    fn rashed() -> GameFilter {
        GameFilter {
            player: "rashed".to_owned(),
            ..GameFilter::default()
        }
    }

    #[test]
    fn needs_a_player() {
        let db = database();
        assert_eq!(
            style_profile(&db, &GameFilter::default(), 50).unwrap(),
            None
        );
    }

    #[test]
    fn counts_the_players_own_moves() {
        let db = database();
        let stats = style_profile(&db, &rashed(), 50).unwrap().unwrap();
        assert_eq!(stats.games, 2);
        assert_eq!((stats.wins, stats.mate_wins, stats.endgame_wins), (1, 1, 0));
        // Rashed: Qh5, Bc4, Qxf7# as White (4 moves) and 5 moves as Black.
        assert_eq!(stats.moves, 9);
        assert_eq!(stats.checks, 1);
        assert_eq!(stats.captures, 1);
        assert_eq!((stats.castled_kingside, stats.castled_queenside), (1, 0));
        assert_eq!(stats.lines.len(), 2);
        assert_eq!(stats.reviewed, 0);
        let names: Vec<String> = stats.measures().into_iter().map(|m| m.name).collect();
        assert_eq!(names.len(), 6, "no review measures without reviews");
        assert_eq!(names[0], "How you win");
    }

    #[test]
    fn a_sound_sacrifice_counts() {
        use crate::{GameReview, PositionReview, stored_review};
        use chal_core::Eval;

        let pgn = "[White \"Rashed\"]\n[Black \"A\"]\n[Result \"*\"]\n\n\
                   1. e4 e5 2. Bc4 Nf6 3. Bxf7+ Kxf7 4. Nf3 d6 *\n";
        let mut db = Database::open_in_memory().unwrap();
        db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        let (games, _) = db.find_games(&rashed(), SortBy::Newest, 1).unwrap();
        let game = db.game(games[0].id).unwrap().unwrap();
        let sans = ["e4", "e5", "Bc4", "Nf6", "Bxf7+", "Kxf7", "Nf3", "d6", ""];
        // The engine likes every move played, so each is "best".
        let review = GameReview {
            positions: (0..sans.len())
                .map(|i| PositionReview {
                    node: NodeId(i),
                    white_win: 50.0,
                    eval: Some(Eval::Centipawns(0)),
                    best_line: vec![sans[i].to_owned()],
                    depth: Some(18),
                    second_eval: None,
                })
                .collect(),
        };
        db.save_analyses(games[0].id, &stored_review(&game, &review, "test"))
            .unwrap();
        let stats = style_profile(&db, &rashed(), 50).unwrap().unwrap();
        assert_eq!(stats.reviewed, 1);
        assert_eq!(stats.sacrifices, 1);
        assert_eq!(stats.accuracy[0].1, 4, "four White moves in the opening");
        assert_eq!(stats.measures().len(), 8);
    }

    #[test]
    fn readings_pick_by_bounds() {
        assert_eq!(reading(1.0, (2.0, "low"), (5.0, "mid"), "high"), "low");
        assert_eq!(reading(3.0, (2.0, "low"), (5.0, "mid"), "high"), "mid");
        assert_eq!(reading(9.0, (2.0, "low"), (5.0, "mid"), "high"), "high");
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! A game as a tree of moves: a main line with variations at any move.
//!
//! Nodes live in one vector and refer to each other by [`NodeId`], which
//! keeps stepping back and forth cheap. Node 0 is the starting position and
//! has no move. A node's first child continues its line; the other children
//! are variations, alternatives to that first child.

use std::time::Duration;

use crate::{MoveError, MoveInput, PlayedMove, Position};

/// An engine evaluation from White's point of view, as stored in PGN
/// `[%eval ...]` commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eval {
    /// Centipawns: +100 is a pawn up for White.
    Centipawns(i32),
    /// Mate in this many moves; negative when Black mates.
    Mate(i32),
}

impl Eval {
    /// White's winning chances from 0 to 100, using Lichess's model:
    /// `50 + 50 * (2 / (1 + exp(-0.00368208 * cp)) - 1)`. A mate is 0 or 100.
    pub fn white_win_percent(self) -> f64 {
        match self {
            Eval::Mate(moves) if moves > 0 => 100.0,
            Eval::Mate(0) => 50.0,
            Eval::Mate(_) => 0.0,
            Eval::Centipawns(cp) => {
                50.0 + 50.0 * (2.0 / (1.0 + (-0.003_682_08 * f64::from(cp)).exp()) - 1.0)
            }
        }
    }
}

/// A line taken out by [`Game::remove`], for putting it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemovedLine {
    /// The line's first move.
    pub id: NodeId,
    pub parent: NodeId,
    index: usize,
}

/// Index of a node in a [`Game`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub usize);

/// One move of a game, or the start (node 0, where `played` is `None`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveNode {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub played: Option<PlayedMove>,
    /// The position after the move.
    pub position: Position,
    /// Comment after the move. For node 0, the comment before the first move.
    pub comment: String,
    /// Numeric annotation glyphs such as 1 (`!`) or 4 (`??`).
    pub nags: Vec<u8>,
    /// Evaluation after the move, from a `[%eval ...]` command.
    pub eval: Option<Eval>,
    /// Time left on the mover's clock, from a `[%clk ...]` command.
    pub clock: Option<Duration>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    /// PGN tags in file order.
    pub tags: Vec<(String, String)>,
    nodes: Vec<MoveNode>,
}

impl Default for Game {
    fn default() -> Self {
        Self::new(Position::start())
    }
}

impl Game {
    pub const ROOT: NodeId = NodeId(0);

    pub fn new(start: Position) -> Self {
        let root = MoveNode {
            parent: None,
            children: Vec::new(),
            played: None,
            position: start,
            comment: String::new(),
            nags: Vec::new(),
            eval: None,
            clock: None,
        };
        Self {
            tags: Vec::new(),
            nodes: vec![root],
        }
    }

    /// The value of a tag such as `White`, if present.
    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|(tag, _)| tag == name)
            .map(|(_, value)| value.as_str())
    }

    /// Number of nodes, the start included.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Always false: a game has at least its start node.
    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn node(&self, id: NodeId) -> &MoveNode {
        // Ids are only handed out by this game, so they are always in range.
        &self.nodes[id.0]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut MoveNode {
        &mut self.nodes[id.0]
    }

    pub fn start(&self) -> &Position {
        &self.node(Self::ROOT).position
    }

    /// The next move in the same line.
    pub fn next(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).children.first().copied()
    }

    pub fn previous(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// The last move of the line that `id` is on.
    pub fn line_end(&self, mut id: NodeId) -> NodeId {
        while let Some(next) = self.next(id) {
            id = next;
        }
        id
    }

    /// True for node 0 and every move of the main line.
    pub fn is_mainline(&self, id: NodeId) -> bool {
        let mut node = id;
        while let Some(parent) = self.previous(node) {
            if self.next(parent) != Some(node) {
                return false;
            }
            node = parent;
        }
        true
    }

    /// Plies from the start position to `id` (0 for the start).
    pub fn ply(&self, id: NodeId) -> usize {
        std::iter::successors(self.previous(id), |&n| self.previous(n)).count()
    }

    /// The moves from the start position to `id`.
    pub fn line_to(&self, id: NodeId) -> Vec<&PlayedMove> {
        let mut moves: Vec<&PlayedMove> =
            std::iter::successors(Some(id), |&node| self.previous(node))
                .filter_map(|node| self.node(node).played.as_ref())
                .collect();
        moves.reverse();
        moves
    }

    /// Full-move number of the move at `id`, as PGN numbers it, taking the
    /// start position's move counter into account.
    pub fn move_number(&self, id: NodeId) -> u32 {
        let first = self.start().fullmove_number();
        let black_starts = self.start().side_to_move() == crate::Color::Black;
        let plies = self.ply(id) + usize::from(black_starts);
        let full = u32::try_from(plies.saturating_sub(1) / 2).unwrap_or(u32::MAX);
        first.saturating_add(full)
    }

    /// Adds a move after `parent` given in SAN, as a new last child.
    pub fn add_san(&mut self, parent: NodeId, san: &str) -> Result<NodeId, MoveError> {
        let (position, played) = self.node(parent).position.play_san(san)?;
        Ok(self.push(parent, position, played))
    }

    /// Plays `input` after `parent`. If that move already follows `parent`,
    /// returns the existing node; otherwise adds it as a new variation.
    pub fn play(&mut self, parent: NodeId, input: MoveInput) -> Result<NodeId, MoveError> {
        let (position, played) = self.node(parent).position.play_move(input)?;
        let existing =
            self.node(parent).children.iter().copied().find(|&child| {
                self.node(child).played.as_ref().map(|p| &p.san) == Some(&played.san)
            });
        Ok(existing.unwrap_or_else(|| self.push(parent, position, played)))
    }

    /// A copy whose line stops at `end`: the moves after it and their side
    /// lines are left out. Ids of the moves that stay are unchanged.
    pub fn ending_at(&self, end: NodeId) -> Game {
        let mut game = self.clone();
        game.node_mut(end).children.clear();
        game
    }

    /// Moves everything after `end` into a side line that starts by
    /// repeating the move at `end`, so that the line stops there. PGN has
    /// no other way to show moves that go on after the game.
    pub fn move_rest_to_side_line(&mut self, end: NodeId) {
        let node = self.node(end);
        let (Some(parent), Some(played)) = (node.parent, node.played.clone()) else {
            return;
        };
        if node.children.is_empty() {
            return;
        }
        let position = node.position.clone();
        let rest = std::mem::take(&mut self.node_mut(end).children);
        let copy = self.push(parent, position, played);
        for &id in &rest {
            self.node_mut(id).parent = Some(copy);
        }
        self.node_mut(copy).children = rest;
    }

    /// Takes `id` and every move after it out of the game. Other ids stay
    /// valid. `None` for the start, which has no move.
    pub fn remove(&mut self, id: NodeId) -> Option<RemovedLine> {
        let parent = self.previous(id)?;
        let siblings = &mut self.node_mut(parent).children;
        let index = siblings.iter().position(|&child| child == id)?;
        siblings.remove(index);
        Some(RemovedLine { id, parent, index })
    }

    /// Puts back a line that [`Game::remove`] took out of this game.
    pub fn restore(&mut self, line: RemovedLine) {
        let siblings = &mut self.node_mut(line.parent).children;
        siblings.insert(line.index.min(siblings.len()), line.id);
    }

    fn push(&mut self, parent: NodeId, position: Position, played: PlayedMove) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(MoveNode {
            parent: Some(parent),
            children: Vec::new(),
            played: Some(played),
            position,
            comment: String::new(),
            nags: Vec::new(),
            eval: None,
            clock: None,
        });
        self.node_mut(parent).children.push(id);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Square;

    #[test]
    fn lines_can_be_removed_and_put_back() {
        let (mut game, [e4, e5, c5, nf3_side, nf3]) = sample();
        let whole = game.clone();
        let line = game.remove(c5).unwrap();
        assert_eq!((line.id, line.parent), (c5, e4));
        assert_eq!(game.node(e4).children, [e5]);
        assert_eq!(game.line_end(Game::ROOT), nf3);
        game.restore(line);
        assert_eq!(game, whole);
        assert_eq!(game.line_end(c5), nf3_side);
        assert_eq!(game.remove(Game::ROOT), None);
    }

    #[test]
    fn ending_at_leaves_out_later_moves() {
        let (game, [e4, e5, c5, ..]) = sample();
        let short = game.ending_at(e5);
        assert_eq!(short.line_end(Game::ROOT), e5);
        assert_eq!(short.node(e4).children, [e5, c5]);
    }

    /// 1. e4 e5 (1... c5 2. Nf3) 2. Nf3
    fn sample() -> (Game, [NodeId; 5]) {
        let mut game = Game::default();
        let e4 = game.add_san(Game::ROOT, "e4").unwrap();
        let e5 = game.add_san(e4, "e5").unwrap();
        let c5 = game.add_san(e4, "c5").unwrap();
        let nf3_side = game.add_san(c5, "Nf3").unwrap();
        let nf3 = game.add_san(e5, "Nf3").unwrap();
        (game, [e4, e5, c5, nf3_side, nf3])
    }

    #[test]
    fn steps_along_the_main_line() {
        let (game, [e4, e5, _, _, nf3]) = sample();
        assert_eq!(game.next(Game::ROOT), Some(e4));
        assert_eq!(game.next(e4), Some(e5));
        assert_eq!(game.previous(e5), Some(e4));
        assert_eq!(game.previous(Game::ROOT), None);
        assert_eq!(game.line_end(Game::ROOT), nf3);
    }

    #[test]
    fn knows_mainline_and_variations() {
        let (game, [e4, e5, c5, nf3_side, nf3]) = sample();
        assert!(game.is_mainline(Game::ROOT));
        assert!(game.is_mainline(e4) && game.is_mainline(e5) && game.is_mainline(nf3));
        assert!(!game.is_mainline(c5) && !game.is_mainline(nf3_side));
        assert_eq!(game.line_end(c5), nf3_side);
    }

    #[test]
    fn line_to_follows_the_side_line() {
        let (game, [_, _, _, nf3_side, _]) = sample();
        let sans: Vec<&str> = game
            .line_to(nf3_side)
            .iter()
            .map(|played| played.san.as_str())
            .collect();
        assert_eq!(sans, ["e4", "c5", "Nf3"]);
        assert!(game.line_to(Game::ROOT).is_empty());
    }

    #[test]
    fn numbers_moves() {
        let (game, [e4, e5, c5, nf3_side, nf3]) = sample();
        assert_eq!(game.ply(e4), 1);
        assert_eq!(game.ply(nf3), 3);
        assert_eq!(game.move_number(e4), 1);
        assert_eq!(game.move_number(e5), 1);
        assert_eq!(game.move_number(c5), 1);
        assert_eq!(game.move_number(nf3_side), 2);
        assert_eq!(game.move_number(nf3), 2);
    }

    #[test]
    fn numbers_moves_from_a_black_start() {
        let start = Position::from_fen("4k3/8/8/8/8/8/4P3/4K3 b - - 0 10").unwrap();
        let mut game = Game::new(start);
        let kd7 = game.add_san(Game::ROOT, "Kd7").unwrap();
        let e4 = game.add_san(kd7, "e4").unwrap();
        assert_eq!(game.move_number(kd7), 10);
        assert_eq!(game.move_number(e4), 11);
    }

    #[test]
    fn playing_an_existing_move_follows_it() {
        let (mut game, [e4, e5, ..]) = sample();
        let input = MoveInput {
            from: Square::E7,
            to: Square::E5,
            promotion: None,
        };
        assert_eq!(game.play(e4, input), Ok(e5));
        let d5 = MoveInput {
            from: Square::D7,
            to: Square::D5,
            promotion: None,
        };
        let new = game.play(e4, d5).unwrap();
        assert_eq!(game.node(e4).children.len(), 3);
        assert_eq!(game.node(new).played.as_ref().unwrap().san, "d5");
    }

    #[test]
    fn win_percent_follows_the_lichess_curve() {
        assert!((Eval::Centipawns(0).white_win_percent() - 50.0).abs() < 1e-9);
        let pawn_up = Eval::Centipawns(100).white_win_percent();
        assert!((pawn_up - 59.1).abs() < 0.1, "{pawn_up}");
        let pawn_down = Eval::Centipawns(-100).white_win_percent();
        assert!((pawn_up + pawn_down - 100.0).abs() < 1e-9);
        assert_eq!(Eval::Mate(3).white_win_percent(), 100.0);
        assert_eq!(Eval::Mate(-1).white_win_percent(), 0.0);
    }

    #[test]
    fn reads_tags() {
        let mut game = Game::default();
        game.tags.push(("White".into(), "Rashed".into()));
        assert_eq!(game.tag("White"), Some("Rashed"));
        assert_eq!(game.tag("Black"), None);
    }
}

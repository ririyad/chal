// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads whole games, with variations, comments and NAGs, into
//! [`chal_core::Game`] trees.

use std::io::{self, Read};
use std::ops::ControlFlow;

use chal_core::{Game, NodeId, Position};
use pgn_reader::{Nag, RawComment, RawTag, Reader, SanPlus, Skip, Visitor};

use crate::GameError;
use crate::commands::parse_comment;

/// Reads every game in `source`, in order, like [`crate::read_summaries`]
/// but keeping the moves.
pub fn read_games<R: Read>(source: R) -> impl Iterator<Item = io::Result<Result<Game, GameError>>> {
    let mut reader = Reader::new(source);
    let mut visitor = GameVisitor { games_seen: 0 };
    std::iter::from_fn(move || reader.read_game(&mut visitor).transpose())
}

/// Reads only game `number` (1-based) of `source`, skipping the games
/// before it quickly. `None` if the file has fewer games.
pub fn read_game_at<R: Read>(
    source: R,
    number: usize,
) -> io::Result<Option<Result<Game, GameError>>> {
    let mut reader = Reader::new(source);
    for _ in 1..number {
        if !reader.skip_game()? {
            return Ok(None);
        }
    }
    let mut visitor = GameVisitor {
        games_seen: number.saturating_sub(1),
    };
    reader.read_game(&mut visitor)
}

struct GameVisitor {
    games_seen: usize,
}

struct Tags {
    number: usize,
    tags: Vec<(String, String)>,
}

struct Movetext {
    number: usize,
    game: Game,
    /// The node the next move follows.
    current: NodeId,
    /// Where to continue after each open variation.
    resume: Vec<NodeId>,
}

impl Visitor for GameVisitor {
    type Tags = Tags;
    type Movetext = Movetext;
    type Output = Result<Game, GameError>;

    fn begin_tags(&mut self) -> ControlFlow<Self::Output, Self::Tags> {
        self.games_seen += 1;
        ControlFlow::Continue(Tags {
            number: self.games_seen,
            tags: Vec::new(),
        })
    }

    fn tag(
        &mut self,
        tags: &mut Tags,
        name: &[u8],
        value: RawTag<'_>,
    ) -> ControlFlow<Self::Output> {
        tags.tags.push((
            String::from_utf8_lossy(name).into_owned(),
            value.decode_utf8_lossy().into_owned(),
        ));
        ControlFlow::Continue(())
    }

    fn begin_movetext(&mut self, tags: Tags) -> ControlFlow<Self::Output, Self::Movetext> {
        let start = match start_position(&tags.tags) {
            Ok(start) => start,
            Err(reason) => {
                return ControlFlow::Break(Err(GameError {
                    number: tags.number,
                    reason,
                }));
            }
        };
        let mut game = Game::new(start);
        game.tags = tags.tags;
        ControlFlow::Continue(Movetext {
            number: tags.number,
            game,
            current: Game::ROOT,
            resume: Vec::new(),
        })
    }

    fn san(&mut self, movetext: &mut Movetext, san_plus: SanPlus) -> ControlFlow<Self::Output> {
        let san = san_plus.san.to_string();
        match movetext.game.add_san(movetext.current, &san) {
            Ok(id) => movetext.current = id,
            Err(_) => {
                let number = movetext.game.move_number(movetext.current)
                    + u32::from(movetext.current == Game::ROOT);
                let reason = format!("illegal move {san_plus} near move {number}");
                return ControlFlow::Break(Err(GameError {
                    number: movetext.number,
                    reason,
                }));
            }
        }
        ControlFlow::Continue(())
    }

    fn nag(&mut self, movetext: &mut Movetext, nag: Nag) -> ControlFlow<Self::Output> {
        movetext.game.node_mut(movetext.current).nags.push(nag.0);
        ControlFlow::Continue(())
    }

    fn comment(
        &mut self,
        movetext: &mut Movetext,
        comment: RawComment<'_>,
    ) -> ControlFlow<Self::Output> {
        let parsed = parse_comment(&String::from_utf8_lossy(comment.as_bytes()));
        let node = movetext.game.node_mut(movetext.current);
        if parsed.eval.is_some() {
            node.eval = parsed.eval;
        }
        if parsed.clock.is_some() {
            node.clock = parsed.clock;
        }
        if !parsed.text.is_empty() {
            if !node.comment.is_empty() {
                node.comment.push(' ');
            }
            node.comment.push_str(&parsed.text);
        }
        ControlFlow::Continue(())
    }

    fn begin_variation(&mut self, movetext: &mut Movetext) -> ControlFlow<Self::Output, Skip> {
        // A variation replaces the move just played, so it starts from that
        // move's parent. A "(" before any move has nothing to replace.
        match movetext.game.previous(movetext.current) {
            Some(parent) => {
                movetext.resume.push(movetext.current);
                movetext.current = parent;
                ControlFlow::Continue(Skip(false))
            }
            None => ControlFlow::Continue(Skip(true)),
        }
    }

    fn end_variation(&mut self, movetext: &mut Movetext) -> ControlFlow<Self::Output> {
        if let Some(resume) = movetext.resume.pop() {
            movetext.current = resume;
        }
        ControlFlow::Continue(())
    }

    fn end_game(&mut self, movetext: Movetext) -> Self::Output {
        Ok(movetext.game)
    }
}

pub(crate) fn start_position(tags: &[(String, String)]) -> Result<Position, String> {
    match tags.iter().find(|(name, _)| name == "FEN") {
        None => Ok(Position::start()),
        Some((_, fen)) => Position::from_fen(fen).map_err(|err| format!("bad FEN tag: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/three_games.pgn");

    fn sans(game: &Game, from: NodeId) -> Vec<String> {
        std::iter::successors(game.next(from), |&id| game.next(id))
            .map(|id| game.node(id).played.as_ref().unwrap().san.clone())
            .collect()
    }

    #[test]
    fn reads_moves_comments_and_nags() {
        let games: Vec<_> = read_games(FIXTURE.as_bytes())
            .collect::<io::Result<_>>()
            .unwrap();
        let game = games[0].as_ref().unwrap();
        assert_eq!(game.tag("White"), Some("Rashed"));
        assert_eq!(
            sans(game, Game::ROOT),
            ["e4", "e5", "Qh5", "Nc6", "Bc4", "Nf6", "Qxf7#"]
        );
        let nf6 = game.line_end(Game::ROOT);
        let nf6 = game.previous(nf6).unwrap();
        assert_eq!(game.node(nf6).nags, vec![4]);
        assert_eq!(game.node(nf6).comment, "Scholar's mate.");
        assert!(games[1].is_err());
    }

    #[test]
    fn reads_variations_from_a_fen_start() {
        let game = read_game_at(FIXTURE.as_bytes(), 3)
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(sans(&game, Game::ROOT), ["e4", "Kd7", "Kd2"]);
        let children = &game.node(Game::ROOT).children;
        assert_eq!(children.len(), 2);
        assert_eq!(sans(&game, children[1]), ["Kd7"]);
        assert_eq!(game.node(children[1]).played.as_ref().unwrap().san, "e3");
    }

    #[test]
    fn read_game_at_past_the_end_is_none() {
        assert!(read_game_at(FIXTURE.as_bytes(), 4).unwrap().is_none());
    }

    #[test]
    fn nested_variations_and_start_comment() {
        let pgn = "{ Intro } 1. e4 e5 (1... c5 2. Nf3 (2. c3 d5) 2... d6) 2. Nf3 *";
        let game = read_game_at(pgn.as_bytes(), 1).unwrap().unwrap().unwrap();
        assert_eq!(game.node(Game::ROOT).comment, "Intro");
        assert_eq!(sans(&game, Game::ROOT), ["e4", "e5", "Nf3"]);
        let e4 = game.next(Game::ROOT).unwrap();
        let c5 = game.node(e4).children[1];
        assert_eq!(sans(&game, c5), ["Nf3", "d6"]);
        let c5_nf3 = game.next(c5).unwrap();
        let c3 = game.node(c5).children[1];
        assert_eq!(game.node(c3).played.as_ref().unwrap().san, "c3");
        assert_eq!(sans(&game, c3), ["d5"]);
        assert_eq!(game.node(c5_nf3).children.len(), 1);
    }

    #[test]
    fn illegal_move_in_a_variation_rejects_the_game() {
        let pgn = "1. e4 (1. Ke2) e5 *";
        let err = read_game_at(pgn.as_bytes(), 1)
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(err.reason.contains("Ke2"), "{}", err.reason);
    }
}

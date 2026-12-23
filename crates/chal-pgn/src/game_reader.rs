// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads whole games, with variations, comments and NAGs, into
//! [`chal_core::Game`] trees.

use std::io::{self, Read};
use std::ops::ControlFlow;

use chal_core::{Game, NodeId, Position};
use pgn_reader::{Nag, RawComment, RawTag, Reader, SanPlus, Skip, Visitor};

use crate::GameError;
use crate::commands::parse_comment;
use crate::text::decode;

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
    /// The open variations, outermost first.
    open: Vec<OpenVariation>,
    /// Set once the current variation has a move Chal can't play.
    unplayable: Option<Unplayable>,
}

/// What to go back to when a variation ends.
struct OpenVariation {
    resume: NodeId,
    unplayable: Option<Unplayable>,
}

/// The rest of a variation from a null move (`--`, "what if you could move
/// again") or an illegal one. The board can't follow it, so it is kept as
/// text in the comment of the move it hangs on.
struct Unplayable {
    /// The variation's last good move, or the move it replaces.
    node: NodeId,
    words: Vec<String>,
}

impl Movetext {
    fn add_comment(&mut self, node: NodeId, text: &str) {
        let comment = &mut self.game.node_mut(node).comment;
        if !comment.is_empty() {
            comment.push(' ');
        }
        comment.push_str(text);
    }

    fn keep_unplayable_as_text(&mut self) {
        if let Some(unplayable) = self.unplayable.take() {
            let text = format!("({})", unplayable.words.join(" "));
            self.add_comment(unplayable.node, &text);
        }
    }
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
        tags.tags.push((decode(name), decode(&value.decode())));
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
            open: Vec::new(),
            unplayable: None,
        })
    }

    fn san(&mut self, movetext: &mut Movetext, san_plus: SanPlus) -> ControlFlow<Self::Output> {
        if let Some(unplayable) = &mut movetext.unplayable {
            unplayable.words.push(san_plus.to_string());
            return ControlFlow::Continue(());
        }
        let san = san_plus.san.to_string();
        match movetext.game.add_san(movetext.current, &san) {
            Ok(id) => movetext.current = id,
            Err(_) if let Some(variation) = movetext.open.last() => {
                let starts_it = movetext.game.previous(variation.resume) == Some(movetext.current);
                movetext.unplayable = Some(Unplayable {
                    node: if starts_it {
                        variation.resume
                    } else {
                        movetext.current
                    },
                    words: vec![san_plus.to_string()],
                });
            }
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
        if movetext.unplayable.is_none() {
            movetext.game.node_mut(movetext.current).nags.push(nag.0);
        }
        ControlFlow::Continue(())
    }

    fn comment(
        &mut self,
        movetext: &mut Movetext,
        comment: RawComment<'_>,
    ) -> ControlFlow<Self::Output> {
        let parsed = parse_comment(&decode(comment.as_bytes()));
        if let Some(unplayable) = &mut movetext.unplayable {
            if !parsed.text.is_empty() {
                unplayable.words.push(parsed.text);
            }
            return ControlFlow::Continue(());
        }
        let node = movetext.game.node_mut(movetext.current);
        if parsed.eval.is_some() {
            node.eval = parsed.eval;
        }
        if parsed.clock.is_some() {
            node.clock = parsed.clock;
        }
        if !parsed.text.is_empty() {
            movetext.add_comment(movetext.current, &parsed.text);
        }
        ControlFlow::Continue(())
    }

    fn begin_variation(&mut self, movetext: &mut Movetext) -> ControlFlow<Self::Output, Skip> {
        // A variation replaces the move just played, so it starts from that
        // move's parent. A "(" before any move has nothing to replace.
        let unplayable = movetext.unplayable.take();
        // Nor can one inside an unplayable line be followed. Its end is
        // reported even when it is skipped.
        let skip = unplayable.is_some();
        movetext.open.push(OpenVariation {
            resume: movetext.current,
            unplayable,
        });
        match movetext.game.previous(movetext.current) {
            Some(parent) if !skip => {
                movetext.current = parent;
                ControlFlow::Continue(Skip(false))
            }
            _ => ControlFlow::Continue(Skip(true)),
        }
    }

    fn end_variation(&mut self, movetext: &mut Movetext) -> ControlFlow<Self::Output> {
        if let Some(variation) = movetext.open.pop() {
            movetext.keep_unplayable_as_text();
            movetext.current = variation.resume;
            movetext.unplayable = variation.unplayable;
        }
        ControlFlow::Continue(())
    }

    fn end_game(&mut self, mut movetext: Movetext) -> Self::Output {
        // A variation without its ")" ends with the game.
        movetext.keep_unplayable_as_text();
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
    fn an_unplayable_variation_is_kept_as_a_comment() {
        let read = |pgn: &str| read_game_at(pgn.as_bytes(), 1).unwrap().unwrap().unwrap();

        // From its first move: it goes with the move it replaces.
        let game = read("1. e4 e5 (1... -- 2. d4 { threatens e5 } (2. c4 c5) 2... d5) 2. Nf3 *");
        assert_eq!(sans(&game, Game::ROOT), ["e4", "e5", "Nf3"]);
        let e4 = game.next(Game::ROOT).unwrap();
        let e5 = game.next(e4).unwrap();
        assert_eq!(game.node(e4).children.len(), 1);
        assert_eq!(game.node(e5).comment, "(-- d4 threatens e5 d5)");

        // Later on: the moves before it stay, and so does the line around it.
        let game = read("1. e4 e5 (1... c5 2. Nf3 (2. c3 Ke5 $1) 2... d6) 2. Nf3 Nc6 *");
        assert_eq!(sans(&game, Game::ROOT), ["e4", "e5", "Nf3", "Nc6"]);
        let c5 = game.node(game.next(Game::ROOT).unwrap()).children[1];
        assert_eq!(sans(&game, c5), ["Nf3", "d6"]);
        let c3 = game.node(c5).children[1];
        assert_eq!(game.node(c3).comment, "(Ke5)");
        assert!(game.node(c3).nags.is_empty());

        // Writing and reading it again changes nothing.
        let written = crate::write_game(&game);
        assert_eq!(crate::write_game(&read(&written)), written);
    }

    #[test]
    fn older_windows_text_is_read() {
        let pgn = b"[White \"M\xfcller\"]\n\n1. e4 { sch\xf6n } *";
        let game = read_game_at(&pgn[..], 1).unwrap().unwrap().unwrap();
        assert_eq!(game.tag("White"), Some("Müller"));
        let e4 = game.next(Game::ROOT).unwrap();
        assert_eq!(game.node(e4).comment, "schön");
    }

    #[test]
    fn illegal_move_in_the_main_line_rejects_the_game() {
        let pgn = "1. e4 e5 2. Ke3 *";
        let err = read_game_at(pgn.as_bytes(), 1)
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(err.reason.contains("Ke3"), "{}", err.reason);
    }
}

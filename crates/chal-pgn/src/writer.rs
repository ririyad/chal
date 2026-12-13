// SPDX-License-Identifier: GPL-3.0-or-later
//! Writes [`chal_core::Game`] trees back to PGN: tags, moves, variations,
//! comments, NAGs and `[%eval]`/`[%clk]` commands.

use chal_core::{Color, Game, MoveNode, NodeId};

use crate::commands::{format_clock, format_eval};

/// Movetext lines are wrapped to at most this many characters, as the PGN
/// standard asks (a single longer token gets a line of its own).
const LINE_WIDTH: usize = 80;

/// A piece of movetext. Variation brackets are kept apart from words so the
/// wrapper can tell them from a ")" inside a comment.
enum Token {
    Word(String),
    Open,
    Close,
}

/// The game as PGN text, ending with a newline.
pub fn write_game(game: &Game) -> String {
    let mut out = String::new();
    for (name, value) in &game.tags {
        out.push_str(&format!("[{name} \"{}\"]\n", escape_tag(value)));
    }
    if !game.tags.is_empty() {
        out.push('\n');
    }

    let mut tokens = Vec::new();
    push_comment(&mut tokens, game.node(Game::ROOT));
    write_line(game, Game::ROOT, None, &mut tokens);
    tokens.push(Token::Word(game.tag("Result").unwrap_or("*").to_owned()));
    out.push_str(&wrap(&tokens));
    out.push('\n');
    out
}

/// Writes the line after `parent`: starting with `first` for a variation,
/// otherwise with `parent`'s own continuation.
fn write_line(game: &Game, mut parent: NodeId, first: Option<NodeId>, tokens: &mut Vec<Token>) {
    let mut need_number = true;
    let mut node = first.or_else(|| game.next(parent));
    while let Some(id) = node {
        let white_moved = game.node(parent).position.side_to_move() == Color::White;
        let number = game.move_number(id);
        // The number stays on the same line as its move.
        let prefix = if white_moved {
            format!("{number}. ")
        } else if need_number {
            format!("{number}... ")
        } else {
            String::new()
        };
        need_number = false;

        let move_node = game.node(id);
        let san = move_node
            .played
            .as_ref()
            .map_or("", |played| played.san.as_str());
        tokens.push(Token::Word(format!("{prefix}{san}")));
        tokens.extend(
            move_node
                .nags
                .iter()
                .map(|nag| Token::Word(format!("${nag}"))),
        );
        need_number |= push_comment(tokens, move_node);

        if game.next(parent) == Some(id) {
            for &alt in &game.node(parent).children[1..] {
                tokens.push(Token::Open);
                write_line(game, parent, Some(alt), tokens);
                tokens.push(Token::Close);
                need_number = true;
            }
        }
        parent = id;
        node = game.next(id);
    }
}

/// Adds the node's comment with its commands; returns true if it wrote one.
fn push_comment(tokens: &mut Vec<Token>, node: &MoveNode) -> bool {
    let mut words: Vec<String> = Vec::new();
    if let Some(eval) = node.eval {
        words.push(format_eval(eval));
    }
    if let Some(clock) = node.clock {
        words.push(format_clock(clock));
    }
    // A "}" would end the comment early, and PGN has no escape for it.
    let text = node.comment.replace('}', ")");
    words.extend(text.split_whitespace().map(str::to_owned));
    if words.is_empty() {
        return false;
    }
    tokens.push(Token::Word("{".to_owned()));
    tokens.extend(words.into_iter().map(Token::Word));
    tokens.push(Token::Word("}".to_owned()));
    true
}

/// Joins tokens with spaces (none just inside brackets) and wraps lines.
fn wrap(tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut line = String::new();
    let mut after_open = false;
    for token in tokens {
        let (text, glue) = match token {
            Token::Word(word) => (word.as_str(), after_open),
            Token::Open => ("(", false),
            Token::Close => (")", true),
        };
        after_open = matches!(token, Token::Open);
        if line.is_empty() || glue {
            line.push_str(text);
        } else if line.len() + 1 + text.len() > LINE_WIDTH {
            out.push_str(&line);
            out.push('\n');
            line.clear();
            line.push_str(text);
        } else {
            line.push(' ');
            line.push_str(text);
        }
    }
    out.push_str(&line);
    out
}

fn escape_tag(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{read_game_at, read_games};
    use std::io;

    fn parse(pgn: &str) -> Game {
        read_game_at(pgn.as_bytes(), 1).unwrap().unwrap().unwrap()
    }

    #[test]
    fn writes_a_simple_game() {
        let pgn =
            "[White \"A\"]\n[Result \"1-0\"]\n\n1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6 $4 4. Qxf7# 1-0\n";
        assert_eq!(write_game(&parse(pgn)), pgn);
    }

    #[test]
    fn writes_variations_comments_and_commands() {
        let pgn = concat!(
            "{ Intro } 1. e4 { [%eval 0.30] [%clk 0:05:00] Best by test }",
            " 1... e5 ( 1... c5 2. Nf3 ( 2. c3 ) 2... d6 ) 2. Nf3 *"
        );
        let expected = concat!(
            "{ Intro } 1. e4 { [%eval 0.30] [%clk 0:05:00] Best by test } 1... e5 (1... c5\n",
            "2. Nf3 (2. c3) 2... d6) 2. Nf3 *\n"
        );
        assert_eq!(write_game(&parse(pgn)), expected);
    }

    #[test]
    fn escapes_tags_and_closing_braces() {
        let mut game = Game::default();
        game.tags.push(("Event".into(), "The \"Big\" one".into()));
        let e4 = game.add_san(Game::ROOT, "e4").unwrap();
        game.node_mut(e4).comment = "a } b".into();
        assert_eq!(
            write_game(&game),
            "[Event \"The \\\"Big\\\" one\"]\n\n1. e4 { a ) b } *\n"
        );
    }

    #[test]
    fn numbers_a_game_that_starts_with_black() {
        let pgn = "[FEN \"4k3/8/8/8/8/8/4P3/4K3 b - - 0 10\"]\n\n10... Kd7 11. e4 *\n";
        assert_eq!(write_game(&parse(pgn)), pgn);
    }

    /// Every fixture game survives read, write, read unchanged, and writing
    /// a second time gives the same text.
    #[test]
    fn fixtures_round_trip() {
        for fixture in [
            include_str!("../tests/fixtures/three_games.pgn"),
            include_str!("../tests/fixtures/annotated.pgn"),
        ] {
            let games: Vec<_> = read_games(fixture.as_bytes())
                .collect::<io::Result<_>>()
                .unwrap();
            for game in games.into_iter().flatten() {
                let written = write_game(&game);
                let reread = parse(&written);
                assert_eq!(reread, game, "changed after a round trip:\n{written}");
                assert_eq!(write_game(&reread), written);
            }
        }
    }

    #[test]
    fn long_movetext_wraps_at_80_columns() {
        let game = parse(include_str!("../tests/fixtures/annotated.pgn"));
        let written = write_game(&game);
        let movetext = written.split("\n\n").nth(1).unwrap();
        assert!(movetext.lines().count() > 1);
        assert!(
            movetext.lines().all(|line| line.len() <= LINE_WIDTH),
            "{movetext}"
        );
    }
}

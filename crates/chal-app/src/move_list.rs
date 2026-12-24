// SPDX-License-Identifier: GPL-3.0-or-later
//! Lays a game tree out as lines of text for the move list: the main line
//! two moves per row, each variation and comment on its own indented row.

use chal_core::{Color, Eval, Game, NodeId};

/// Variation rows wrap after a Black move once they hold this many tokens
/// (move numbers count too), so rows break between move pairs.
const WRAP_TOKENS: usize = 6;
const FINISH_HEADING: &str = "Stockfish's finish, not part of the game";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    /// 0 for the main line, 1 for a variation, 2 for one inside it, ...
    pub indent: usize,
    pub tokens: Vec<Token>,
    /// Set for comment rows, which have no tokens.
    pub comment: String,
    /// Set for a row that only says what the rows below it are.
    pub heading: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    /// The move to jump to on click; `None` for move numbers.
    pub node: Option<NodeId>,
    /// The evaluation after the move, from a review or the PGN.
    pub eval: Option<Eval>,
}

/// The rows for `game`. A comment before the first move is not among them:
/// the explanation card shows it at the start position. The engine's
/// `finish`, given by its first move, comes last under its own heading.
pub fn lines(game: &Game, finish: Option<NodeId>) -> Vec<Line> {
    let mut out = Vec::new();
    let tree = Tree { game, finish };
    emit_line(tree, Game::ROOT, None, 0, &mut out);
    if let Some(first) = finish
        && let Some(end) = game.previous(first)
    {
        out.push(Line {
            heading: FINISH_HEADING,
            ..Line::default()
        });
        emit_line(tree, end, Some(first), 0, &mut out);
    }
    out
}

/// A game whose engine finish is kept apart from the moves around it.
#[derive(Clone, Copy)]
struct Tree<'a> {
    game: &'a Game,
    finish: Option<NodeId>,
}

impl Tree<'_> {
    /// The moves after `id`, without the engine's finish.
    fn children(self, id: NodeId) -> impl Iterator<Item = NodeId> {
        let children = self.game.node(id).children.iter().copied();
        children.filter(move |&child| Some(child) != self.finish)
    }
}

/// Emits the line that starts after `parent`: with `first` if given (a
/// variation), otherwise with `parent`'s own continuation.
fn emit_line(
    tree: Tree,
    mut parent: NodeId,
    first: Option<NodeId>,
    indent: usize,
    out: &mut Vec<Line>,
) {
    let game = tree.game;
    let mut line = Line {
        indent,
        ..Line::default()
    };
    let mut need_number = true;
    let mut node = first.or_else(|| tree.children(parent).next());

    while let Some(id) = node {
        let white_moved = game.node(parent).position.side_to_move() == Color::White;
        let number = game.move_number(id);
        if white_moved {
            line.tokens.push(number_token(format!("{number}.")));
        } else if need_number {
            line.tokens.push(number_token(format!("{number}...")));
        }
        need_number = false;
        line.tokens.push(Token {
            text: move_text(game, id),
            node: Some(id),
            eval: game.node(id).eval,
        });

        let comment = clean_comment(&game.node(id).comment);
        let alternatives: Vec<NodeId> = if tree.children(parent).next() == Some(id) {
            tree.children(parent).skip(1).collect()
        } else {
            Vec::new()
        };
        if !comment.is_empty() || !alternatives.is_empty() {
            flush(&mut line, out);
            push_comment(out, indent, &comment);
            for alt in alternatives {
                emit_line(tree, parent, Some(alt), indent + 1, out);
            }
            need_number = true;
        } else if !white_moved && (indent == 0 || line.tokens.len() >= WRAP_TOKENS) {
            flush(&mut line, out);
        }

        parent = id;
        node = tree.children(id).next();
    }
    flush(&mut line, out);
}

fn flush(line: &mut Line, out: &mut Vec<Line>) {
    if !line.tokens.is_empty() {
        let indent = line.indent;
        out.push(std::mem::replace(
            line,
            Line {
                indent,
                ..Line::default()
            },
        ));
    }
}

fn push_comment(out: &mut Vec<Line>, indent: usize, comment: &str) {
    let comment = clean_comment(comment);
    if !comment.is_empty() {
        out.push(Line {
            indent,
            comment,
            ..Line::default()
        });
    }
}

fn number_token(text: String) -> Token {
    Token {
        text,
        node: None,
        eval: None,
    }
}

/// SAN followed by annotation symbols, like `Nf6??`.
fn move_text(game: &Game, id: NodeId) -> String {
    let node = game.node(id);
    let mut text = node
        .played
        .as_ref()
        .map(|played| played.san.clone())
        .unwrap_or_default();
    for &nag in &node.nags {
        match nag {
            1 => text.push('!'),
            2 => text.push('?'),
            3 => text.push_str("!!"),
            4 => text.push_str("??"),
            5 => text.push_str("!?"),
            6 => text.push_str("?!"),
            _ => {}
        }
    }
    text
}

/// Drops embedded commands like `[%eval 0.3]` and `[%clk 0:03:00]`, which
/// are data for Chal rather than text for the reader, and tidies spaces.
pub fn clean_comment(comment: &str) -> String {
    let mut text = String::with_capacity(comment.len());
    let mut rest = comment;
    while let Some(start) = rest.find("[%") {
        text.push_str(&rest[..start]);
        match rest[start..].find(']') {
            Some(end) => rest = &rest[start + end + 1..],
            None => {
                rest = "";
            }
        }
    }
    text.push_str(rest);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(line: &Line) -> String {
        if line.tokens.is_empty() {
            return format!("{{{}}}", line.comment);
        }
        let tokens: Vec<_> = line.tokens.iter().map(|t| t.text.as_str()).collect();
        format!("{}{}", "  ".repeat(line.indent), tokens.join(" "))
    }

    fn layout(game: &Game) -> Vec<String> {
        lines(game, None).iter().map(texts).collect()
    }

    fn game_from(moves: &[(usize, &str)]) -> (Game, Vec<NodeId>) {
        // Each entry is (index of parent in the returned ids, SAN); index 0
        // is the start position.
        let mut game = Game::default();
        let mut ids = vec![Game::ROOT];
        for &(parent, san) in moves {
            let id = game.add_san(ids[parent], san).unwrap();
            ids.push(id);
        }
        (game, ids)
    }

    #[test]
    fn main_line_two_moves_per_row() {
        let (game, _) = game_from(&[(0, "e4"), (1, "e5"), (2, "Nf3")]);
        assert_eq!(layout(&game), ["1. e4 e5", "2. Nf3"]);
    }

    #[test]
    fn variation_and_comment_rows() {
        // 1. e4 e5 (1... c5 2. Nf3) 2. Nf3 { Main line. } Nc6
        let (mut game, ids) = game_from(&[
            (0, "e4"),
            (1, "e5"),
            (1, "c5"),
            (3, "Nf3"),
            (2, "Nf3"),
            (5, "Nc6"),
        ]);
        game.node_mut(ids[5]).comment = "Main line. [%clk 0:03:00]".into();
        game.node_mut(ids[3]).nags.push(5);
        assert_eq!(
            layout(&game),
            [
                "1. e4 e5",
                "  1... c5!? 2. Nf3",
                "2. Nf3",
                "{Main line.}",
                "2... Nc6",
            ]
        );
    }

    #[test]
    fn white_variation_interrupts_the_row() {
        // 1. e4 (1. d4 d5) 1... e5
        let (game, _) = game_from(&[(0, "e4"), (0, "d4"), (2, "d5"), (1, "e5")]);
        assert_eq!(layout(&game), ["1. e4", "  1. d4 d5", "1... e5"]);
    }

    #[test]
    fn tokens_point_at_their_moves() {
        let (game, ids) = game_from(&[(0, "e4"), (1, "e5")]);
        let line = &lines(&game, None)[0];
        assert_eq!(line.tokens[0].node, None);
        assert_eq!(line.tokens[1].node, Some(ids[1]));
        assert_eq!(line.tokens[2].node, Some(ids[2]));
    }

    #[test]
    fn the_finish_has_its_own_rows() {
        // 1. e4 e5, the finish 2. Nf3 Nc6 with a try, and the user's 2. d4.
        let (game, ids) = game_from(&[
            (0, "e4"),
            (1, "e5"),
            (2, "Nf3"),
            (3, "Nc6"),
            (2, "d4"),
            (3, "d6"),
        ]);
        let rows = lines(&game, Some(ids[3]));
        assert_eq!(rows[2].heading, FINISH_HEADING);
        let rows: Vec<_> = rows.iter().map(texts).collect();
        assert_eq!(rows, ["1. e4 e5", "2. d4", "{}", "2. Nf3 Nc6", "  2... d6"]);
    }

    #[test]
    fn long_variations_wrap() {
        let mut game = Game::default();
        game.add_san(Game::ROOT, "e4").unwrap();
        let mut node = game.add_san(Game::ROOT, "d4").unwrap();
        for san in ["d5", "c4", "e6", "Nc3", "Nf6", "Bg5", "Be7"] {
            node = game.add_san(node, san).unwrap();
        }
        assert_eq!(
            layout(&game),
            ["1. e4", "  1. d4 d5 2. c4 e6", "  3. Nc3 Nf6 4. Bg5 Be7"]
        );
    }

    #[test]
    fn cleans_comments() {
        assert_eq!(clean_comment(" [%eval 0.17] [%clk 0:03:00] "), "");
        assert_eq!(clean_comment("Good [%eval 1.2] move"), "Good move");
        assert_eq!(clean_comment("broken [%eval"), "broken");
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The player bars above and below the board, and the heading over the
//! move list, from a game's tags.

use chal_core::{Color, Game};

use crate::game_list::known;
use crate::ui::{MainWindow, PlayerInfo};

/// Shows `game`'s players in the bars and its event in the heading.
pub fn show(window: &MainWindow, game: &Game) {
    window.set_white_player(player(game, Color::White));
    window.set_black_player(player(game, Color::Black));
    window.set_game_title(heading(game).into());
}

fn player(game: &Game, colour: Color) -> PlayerInfo {
    let (name_tag, elo_tag, fallback) = match colour {
        Color::White => ("White", "WhiteElo", "White"),
        Color::Black => ("Black", "BlackElo", "Black"),
    };
    let tag = |name| game.tag(name).filter(|value| known(value));
    PlayerInfo {
        name: tag(name_tag).unwrap_or(fallback).into(),
        rating: tag(elo_tag).unwrap_or_default().into(),
        score: score(game.tag("Result").unwrap_or("*"), colour).into(),
    }
}

/// The points `colour` got from `result`: "1", "0", "½", or empty while
/// the game is unfinished.
fn score(result: &str, colour: Color) -> &'static str {
    match (result, colour) {
        ("1-0", Color::White) | ("0-1", Color::Black) => "1",
        ("1-0", Color::Black) | ("0-1", Color::White) => "0",
        ("1/2-1/2", _) => "½",
        _ => "",
    }
}

/// "Casual game · Dhaka · 2026.12.01", from the tags that are known.
fn heading(game: &Game) -> String {
    ["Event", "Site", "Date"]
        .into_iter()
        .filter_map(|name| game.tag(name).filter(|value| known(value)))
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_follow_the_result() {
        assert_eq!(score("1-0", Color::White), "1");
        assert_eq!(score("1-0", Color::Black), "0");
        assert_eq!(score("0-1", Color::Black), "1");
        assert_eq!(score("1/2-1/2", Color::White), "½");
        assert_eq!(score("*", Color::White), "");
    }

    #[test]
    fn heading_skips_unknown_tags() {
        let mut game = Game::default();
        game.tags = vec![
            ("Event".into(), "Casual game".into()),
            ("Site".into(), "?".into()),
            ("Date".into(), "2026.12.01".into()),
        ];
        assert_eq!(heading(&game), "Casual game · 2026.12.01");
        assert_eq!(heading(&Game::default()), "");
    }
}

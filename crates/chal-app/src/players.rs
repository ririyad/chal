// SPDX-License-Identifier: GPL-3.0-or-later
//! The player bars above and below the board, and the game's chips in the
//! top bar, from a game's tags.

use chal_core::{Color, Game};

use crate::game_list::known;
use crate::ui::{GameInfo, MainWindow, PlayerInfo};

/// Shows `game`'s players in the bars and its event, date, opening and
/// result as chips.
pub fn show(window: &MainWindow, game: &Game) {
    window.set_white_player(player(game, Color::White));
    window.set_black_player(player(game, Color::Black));
    window.set_game_info(info(game));
    window.set_game_title("".into());
}

pub fn player(game: &Game, colour: Color) -> PlayerInfo {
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

/// The game's known tags for the top bar's chips.
pub fn info(game: &Game) -> GameInfo {
    let tag = |name| {
        game.tag(name)
            .filter(|value| known(value))
            .unwrap_or_default()
    };
    let event = tag("Event");
    let site = tag("Site");
    GameInfo {
        event: event.into(),
        // Lichess and Chess.com put a link here, which says little.
        site: if site.starts_with("http") || site == event {
            ""
        } else {
            site
        }
        .into(),
        date: date(tag("Date")).into(),
        eco: tag("ECO").into(),
        opening: tag("Opening").into(),
        result: result(game.tag("Result").unwrap_or("*")).into(),
    }
}

/// "2026.12.01" as it is, "1858.??.??" as "1858".
pub fn date(value: &str) -> &str {
    let known_part = value.find(".?").map_or(value, |end| &value[..end]);
    if known(known_part) { known_part } else { "" }
}

/// "1–0", "0–1", "½–½", or empty while the game is unfinished.
fn result(value: &str) -> &'static str {
    match value {
        "1-0" => "1–0",
        "0-1" => "0–1",
        "1/2-1/2" => "½–½",
        _ => "",
    }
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
    fn info_skips_unknown_tags() {
        let mut game = Game::default();
        game.tags = vec![
            ("Event".into(), "Casual game".into()),
            ("Site".into(), "https://lichess.org/abc".into()),
            ("Date".into(), "1858.??.??".into()),
            ("ECO".into(), "C41".into()),
            ("Result".into(), "1/2-1/2".into()),
        ];
        let info = info(&game);
        assert_eq!(info.event, "Casual game");
        assert_eq!(info.site, "");
        assert_eq!(info.date, "1858");
        assert_eq!(info.eco, "C41");
        assert_eq!(info.opening, "");
        assert_eq!(info.result, "½–½");
        assert_eq!(date("????.??.??"), "");
        assert_eq!(date("2026.12.01"), "2026.12.01");
    }
}

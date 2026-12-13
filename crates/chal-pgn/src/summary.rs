// SPDX-License-Identifier: GPL-3.0-or-later
//! A quick pass over a PGN file that lists its games without keeping their
//! moves in memory.

use std::io::{self, Read};
use std::ops::ControlFlow;

use pgn_reader::shakmaty::fen::Fen;
use pgn_reader::shakmaty::{CastlingMode, Chess, Position};
use pgn_reader::{RawTag, Reader, SanPlus, Skip, Visitor};
use thiserror::Error;

/// The tags and length of one game in a PGN file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameSummary {
    /// 1-based position of the game in the file.
    pub number: usize,
    pub white: String,
    pub black: String,
    pub result: String,
    pub date: String,
    pub event: String,
    pub site: String,
    pub round: String,
    pub white_elo: Option<u32>,
    pub black_elo: Option<u32>,
    pub eco: String,
    /// Moves (half-moves) in the main line.
    pub ply_count: usize,
    /// Every tag in file order, including the ones above.
    pub tags: Vec<(String, String)>,
}

/// A game that could not be read. Reading continues with the next game.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("game {number}: {reason}")]
pub struct GameError {
    pub number: usize,
    pub reason: String,
}

/// Reads every game in `source`, in order. Each item is a game's summary or
/// the reason it was skipped. Only an I/O failure ends reading early.
pub fn read_summaries<R: Read>(
    source: R,
) -> impl Iterator<Item = io::Result<Result<GameSummary, GameError>>> {
    let mut reader = Reader::new(source);
    let mut visitor = SummaryVisitor { games_seen: 0 };
    std::iter::from_fn(move || reader.read_game(&mut visitor).transpose())
}

struct SummaryVisitor {
    games_seen: usize,
}

struct Movetext {
    summary: GameSummary,
    position: Chess,
    error: Option<String>,
}

impl Visitor for SummaryVisitor {
    type Tags = GameSummary;
    type Movetext = Movetext;
    type Output = Result<GameSummary, GameError>;

    fn begin_tags(&mut self) -> ControlFlow<Self::Output, Self::Tags> {
        self.games_seen += 1;
        ControlFlow::Continue(GameSummary {
            number: self.games_seen,
            ..GameSummary::default()
        })
    }

    fn tag(
        &mut self,
        summary: &mut Self::Tags,
        name: &[u8],
        value: RawTag<'_>,
    ) -> ControlFlow<Self::Output> {
        let name = String::from_utf8_lossy(name).into_owned();
        let value = value.decode_utf8_lossy().into_owned();
        apply_tag(summary, &name, &value);
        summary.tags.push((name, value));
        ControlFlow::Continue(())
    }

    fn begin_movetext(&mut self, summary: Self::Tags) -> ControlFlow<Self::Output, Self::Movetext> {
        match start_position(&summary) {
            Ok(position) => ControlFlow::Continue(Movetext {
                summary,
                position,
                error: None,
            }),
            Err(reason) => ControlFlow::Break(Err(GameError {
                number: summary.number,
                reason,
            })),
        }
    }

    fn san(
        &mut self,
        movetext: &mut Self::Movetext,
        san_plus: SanPlus,
    ) -> ControlFlow<Self::Output> {
        if movetext.error.is_some() {
            return ControlFlow::Continue(());
        }
        match san_plus.san.to_move(&movetext.position) {
            Ok(m) => {
                movetext.position.play_unchecked(m);
                movetext.summary.ply_count += 1;
            }
            Err(_) => {
                let move_number = movetext.summary.ply_count / 2 + 1;
                movetext.error = Some(format!("illegal move {san_plus} at move {move_number}"));
            }
        }
        ControlFlow::Continue(())
    }

    fn begin_variation(
        &mut self,
        _movetext: &mut Self::Movetext,
    ) -> ControlFlow<Self::Output, Skip> {
        // A summary only needs the main line.
        ControlFlow::Continue(Skip(true))
    }

    fn end_game(&mut self, movetext: Self::Movetext) -> Self::Output {
        match movetext.error {
            Some(reason) => Err(GameError {
                number: movetext.summary.number,
                reason,
            }),
            None => Ok(movetext.summary),
        }
    }
}

fn apply_tag(summary: &mut GameSummary, name: &str, value: &str) {
    let field = match name {
        "White" => &mut summary.white,
        "Black" => &mut summary.black,
        "Result" => &mut summary.result,
        "Date" => &mut summary.date,
        "Event" => &mut summary.event,
        "Site" => &mut summary.site,
        "Round" => &mut summary.round,
        "ECO" => &mut summary.eco,
        "WhiteElo" => {
            summary.white_elo = value.parse().ok();
            return;
        }
        "BlackElo" => {
            summary.black_elo = value.parse().ok();
            return;
        }
        _ => return,
    };
    *field = value.to_owned();
}

fn start_position(summary: &GameSummary) -> Result<Chess, String> {
    let fen = summary
        .tags
        .iter()
        .find(|(name, _)| name == "FEN")
        .map(|(_, value)| value);
    let Some(fen) = fen else {
        return Ok(Chess::default());
    };
    let parsed: Fen = fen.parse().map_err(|err| format!("bad FEN tag: {err}"))?;
    parsed
        .into_position(CastlingMode::Standard)
        .map_err(|err| format!("illegal FEN position: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/three_games.pgn");

    fn read_all(pgn: &str) -> Vec<Result<GameSummary, GameError>> {
        read_summaries(pgn.as_bytes())
            .collect::<io::Result<Vec<_>>>()
            .unwrap()
    }

    #[test]
    fn lists_games_and_skips_the_broken_one() {
        let games = read_all(FIXTURE);
        assert_eq!(games.len(), 3);

        let first = games[0].as_ref().unwrap();
        assert_eq!(first.number, 1);
        assert_eq!(first.white, "Rashed");
        assert_eq!(first.black, "Friend");
        assert_eq!(first.result, "1-0");
        assert_eq!(first.date, "2026.12.01");
        assert_eq!(first.white_elo, Some(1650));
        assert_eq!(first.eco, "C20");
        assert_eq!(first.ply_count, 7);
        assert_eq!(first.tags.len(), 10);

        assert_eq!(
            games[1],
            Err(GameError {
                number: 2,
                reason: "illegal move Qxh8 at move 3".into()
            })
        );

        let third = games[2].as_ref().unwrap();
        assert_eq!(third.number, 3);
        assert_eq!(third.ply_count, 3); // variations are not counted
    }

    #[test]
    fn empty_input_has_no_games() {
        assert!(read_all("").is_empty());
        assert!(read_all("\n\n  \n").is_empty());
    }

    #[test]
    fn bad_fen_tag_is_reported() {
        let games = read_all("[FEN \"not a fen\"]\n\n1. e4 *\n");
        let err = games[0].as_ref().unwrap_err();
        assert_eq!(err.number, 1);
        assert!(err.reason.starts_with("bad FEN tag"), "{}", err.reason);
    }

    #[test]
    fn game_without_tags_still_reads() {
        let games = read_all("1. d4 d5 2. c4 *");
        assert_eq!(games[0].as_ref().unwrap().ply_count, 3);
    }
}

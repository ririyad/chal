// SPDX-License-Identifier: GPL-3.0-or-later
//! Parsing of the lines a UCI engine prints. Only what Chal uses is read;
//! anything else becomes [`EngineLine::Other`].

/// An evaluation from the point of view of the side to move, as UCI reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Score {
    Centipawns(i32),
    /// Mate in this many moves; negative when the side to move gets mated.
    Mate(i32),
}

impl Score {
    /// The same score from White's point of view, given who was to move.
    pub fn to_white_eval(self, side_to_move: chal_core::Color) -> chal_core::Eval {
        let sign = match side_to_move {
            chal_core::Color::White => 1,
            chal_core::Color::Black => -1,
        };
        match self {
            Score::Centipawns(cp) => chal_core::Eval::Centipawns(sign * cp),
            Score::Mate(moves) => chal_core::Eval::Mate(sign * moves),
        }
    }
}

/// Whether a score is exact or only a bound from an aborted search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bound {
    #[default]
    Exact,
    Lower,
    Upper,
}

/// One `info` line. Fields the engine left out are `None` or empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub depth: Option<u32>,
    pub seldepth: Option<u32>,
    /// 1 for the best line; higher numbers with the MultiPV option.
    pub multipv: Option<u32>,
    pub score: Option<Score>,
    pub bound: Bound,
    pub nodes: Option<u64>,
    pub nps: Option<u64>,
    pub time_ms: Option<u64>,
    /// The principal variation, in UCI notation such as `e2e4`.
    pub pv: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BestMove {
    /// `None` when the engine reports `(none)`, as in mate or stalemate.
    pub best: Option<String>,
    pub ponder: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineLine {
    IdName(String),
    IdAuthor(String),
    UciOk,
    ReadyOk,
    Info(Info),
    BestMove(BestMove),
    Other(String),
}

pub fn parse_line(line: &str) -> EngineLine {
    let line = line.trim();
    let mut words = line.split_whitespace();
    match words.next() {
        Some("uciok") => EngineLine::UciOk,
        Some("readyok") => EngineLine::ReadyOk,
        Some("id") => match words.next() {
            Some("name") => EngineLine::IdName(rest(words)),
            Some("author") => EngineLine::IdAuthor(rest(words)),
            _ => EngineLine::Other(line.to_owned()),
        },
        Some("info") => EngineLine::Info(parse_info(words)),
        Some("bestmove") => {
            let best = words.next().filter(|m| *m != "(none)").map(str::to_owned);
            let ponder = match words.next() {
                Some("ponder") => words.next().map(str::to_owned),
                _ => None,
            };
            EngineLine::BestMove(BestMove { best, ponder })
        }
        _ => EngineLine::Other(line.to_owned()),
    }
}

fn rest<'a>(words: impl Iterator<Item = &'a str>) -> String {
    words.collect::<Vec<_>>().join(" ")
}

fn parse_info<'a>(mut words: impl Iterator<Item = &'a str>) -> Info {
    let mut info = Info::default();
    while let Some(key) = words.next() {
        match key {
            "depth" => info.depth = number(words.next()),
            "seldepth" => info.seldepth = number(words.next()),
            "multipv" => info.multipv = number(words.next()),
            "nodes" => info.nodes = number(words.next()),
            "nps" => info.nps = number(words.next()),
            "time" => info.time_ms = number(words.next()),
            "score" => {
                info.score = match (words.next(), number::<i32>(words.next())) {
                    (Some("cp"), Some(cp)) => Some(Score::Centipawns(cp)),
                    (Some("mate"), Some(moves)) => Some(Score::Mate(moves)),
                    _ => None,
                };
            }
            "lowerbound" => info.bound = Bound::Lower,
            "upperbound" => info.bound = Bound::Upper,
            "pv" => {
                info.pv = words.by_ref().map(str::to_owned).collect();
            }
            // Free text runs to the end of the line.
            "string" => break,
            // Other keys (hashfull, tbhits, currmove, ...) take one value.
            _ => {
                words.next();
            }
        }
    }
    info
}

fn number<T: std::str::FromStr>(word: Option<&str>) -> Option<T> {
    word.and_then(|w| w.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_handshake_lines() {
        assert_eq!(
            parse_line("id name Stockfish 17.1"),
            EngineLine::IdName("Stockfish 17.1".into())
        );
        assert_eq!(
            parse_line("id author the Stockfish developers"),
            EngineLine::IdAuthor("the Stockfish developers".into())
        );
        assert_eq!(parse_line("uciok"), EngineLine::UciOk);
        assert_eq!(parse_line("readyok\r"), EngineLine::ReadyOk);
        assert!(matches!(
            parse_line("option name Hash type spin"),
            EngineLine::Other(_)
        ));
    }

    #[test]
    fn parses_a_full_info_line() {
        let line = "info depth 18 seldepth 25 multipv 2 score cp -35 upperbound nodes 123456 \
                    nps 987654 hashfull 12 tbhits 0 time 125 pv e7e5 g1f3 b8c6";
        let EngineLine::Info(info) = parse_line(line) else {
            panic!("not info");
        };
        assert_eq!(info.depth, Some(18));
        assert_eq!(info.seldepth, Some(25));
        assert_eq!(info.multipv, Some(2));
        assert_eq!(info.score, Some(Score::Centipawns(-35)));
        assert_eq!(info.bound, Bound::Upper);
        assert_eq!(info.nodes, Some(123_456));
        assert_eq!(info.nps, Some(987_654));
        assert_eq!(info.time_ms, Some(125));
        assert_eq!(info.pv, ["e7e5", "g1f3", "b8c6"]);
    }

    #[test]
    fn parses_mate_and_partial_info() {
        let EngineLine::Info(info) = parse_line("info depth 5 score mate -3 pv e1e2") else {
            panic!("not info");
        };
        assert_eq!(info.score, Some(Score::Mate(-3)));
        let EngineLine::Info(info) = parse_line("info string NNUE evaluation enabled") else {
            panic!("not info");
        };
        assert_eq!(info, Info::default());
        let EngineLine::Info(info) = parse_line("info currmove e2e4 currmovenumber 1 depth 3")
        else {
            panic!("not info");
        };
        assert_eq!(info.depth, Some(3));
    }

    #[test]
    fn scores_turn_to_whites_view() {
        use chal_core::{Color, Eval};
        assert_eq!(
            Score::Centipawns(35).to_white_eval(Color::Black),
            Eval::Centipawns(-35)
        );
        assert_eq!(Score::Mate(-2).to_white_eval(Color::Black), Eval::Mate(2));
        assert_eq!(Score::Mate(3).to_white_eval(Color::White), Eval::Mate(3));
    }

    #[test]
    fn parses_bestmove() {
        assert_eq!(
            parse_line("bestmove e2e4 ponder e7e5"),
            EngineLine::BestMove(BestMove {
                best: Some("e2e4".into()),
                ponder: Some("e7e5".into())
            })
        );
        assert_eq!(
            parse_line("bestmove (none)"),
            EngineLine::BestMove(BestMove {
                best: None,
                ponder: None
            })
        );
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The `[%eval ...]` and `[%clk ...]` commands that Lichess and other tools
//! embed in PGN comments.

use std::time::Duration;

use chal_core::Eval;

/// A comment split into its text and the commands Chal understands. Other
/// commands, such as `[%cal ...]` arrows, stay in the text untouched.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ParsedComment {
    pub text: String,
    pub eval: Option<Eval>,
    pub clock: Option<Duration>,
}

pub fn parse_comment(comment: &str) -> ParsedComment {
    let mut parsed = ParsedComment::default();
    let mut text = String::new();
    let mut rest = comment;
    while let Some(start) = rest.find("[%") {
        let Some(len) = rest[start..].find(']') else {
            break;
        };
        let command = &rest[start..start + len + 1];
        text.push_str(&rest[..start]);
        if !read_command(command, &mut parsed) {
            text.push_str(command);
        }
        rest = &rest[start + len + 1..];
    }
    text.push_str(rest);
    parsed.text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    parsed
}

/// Stores a known command and returns true; returns false for others.
fn read_command(command: &str, parsed: &mut ParsedComment) -> bool {
    let inner = command.trim_start_matches("[%").trim_end_matches(']');
    let mut words = inner.split_whitespace();
    let (Some(name), Some(value), None) = (words.next(), words.next(), words.next()) else {
        return false;
    };
    match name {
        "eval" => parse_eval(value)
            .map(|eval| parsed.eval = Some(eval))
            .is_some(),
        "clk" => parse_clock(value)
            .map(|clock| parsed.clock = Some(clock))
            .is_some(),
        _ => false,
    }
}

/// `0.17`, `-1.5` (pawns) or `#-3` (mate). A `,depth` suffix is ignored.
fn parse_eval(value: &str) -> Option<Eval> {
    let value = value.split(',').next()?;
    if let Some(mate) = value.strip_prefix('#') {
        return mate.parse().ok().map(Eval::Mate);
    }
    let pawns: f64 = value.parse().ok()?;
    let centipawns = (pawns * 100.0).round();
    if centipawns.abs() > f64::from(i32::MAX) {
        return None;
    }
    // In range and rounded, so the cast is exact.
    #[allow(clippy::cast_possible_truncation)]
    Some(Eval::Centipawns(centipawns as i32))
}

/// `H:MM:SS` with optional fractions of a second, like `0:00:05.2`.
fn parse_clock(value: &str) -> Option<Duration> {
    let mut parts = value.split(':');
    let (Some(h), Some(m), Some(s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let hours: u64 = h.parse().ok()?;
    let minutes: u64 = m.parse().ok()?;
    let seconds: f64 = s.parse().ok()?;
    if !(0.0..60.0).contains(&seconds) || minutes >= 60 {
        return None;
    }
    let whole = Duration::from_secs(hours * 3600 + minutes * 60);
    Some(whole + Duration::from_secs_f64(seconds))
}

pub fn format_eval(eval: Eval) -> String {
    match eval {
        Eval::Mate(moves) => format!("[%eval #{moves}]"),
        Eval::Centipawns(cp) => {
            let sign = if cp < 0 { "-" } else { "" };
            let cp = cp.unsigned_abs();
            format!("[%eval {sign}{}.{:02}]", cp / 100, cp % 100)
        }
    }
}

/// Whole seconds, plus tenths when present, as Lichess writes them.
pub fn format_clock(clock: Duration) -> String {
    let secs = clock.as_secs();
    let tenths = clock.subsec_millis() / 100;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if tenths == 0 {
        format!("[%clk {h}:{m:02}:{s:02}]")
    } else {
        format!("[%clk {h}:{m:02}:{s:02}.{tenths}]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_known_commands_from_text() {
        let parsed = parse_comment("Good. [%eval 0.17] [%clk 0:05:00] [%cal Ge2e4]");
        assert_eq!(parsed.text, "Good. [%cal Ge2e4]");
        assert_eq!(parsed.eval, Some(Eval::Centipawns(17)));
        assert_eq!(parsed.clock, Some(Duration::from_secs(300)));
    }

    #[test]
    fn reads_eval_forms() {
        assert_eq!(parse_eval("-1.5"), Some(Eval::Centipawns(-150)));
        assert_eq!(parse_eval("#-3"), Some(Eval::Mate(-3)));
        assert_eq!(parse_eval("0.25,30"), Some(Eval::Centipawns(25)));
        assert_eq!(parse_eval("x"), None);
    }

    #[test]
    fn keeps_unreadable_commands_as_text() {
        let parsed = parse_comment("[%eval nonsense] [%clk 1:99:00]");
        assert_eq!(parsed.text, "[%eval nonsense] [%clk 1:99:00]");
        assert_eq!(
            parsed,
            ParsedComment {
                text: parsed.text.clone(),
                ..Default::default()
            }
        );
    }

    #[test]
    fn formats_commands() {
        assert_eq!(format_eval(Eval::Centipawns(17)), "[%eval 0.17]");
        assert_eq!(format_eval(Eval::Centipawns(-150)), "[%eval -1.50]");
        assert_eq!(format_eval(Eval::Centipawns(-5)), "[%eval -0.05]");
        assert_eq!(format_eval(Eval::Mate(2)), "[%eval #2]");
        assert_eq!(format_clock(Duration::from_secs(3725)), "[%clk 1:02:05]");
        assert_eq!(
            format_clock(Duration::from_millis(5200)),
            "[%clk 0:00:05.2]"
        );
    }

    #[test]
    fn clock_round_trips_with_tenths() {
        let clock = parse_clock("0:00:05.2").unwrap();
        assert_eq!(format_clock(clock), "[%clk 0:00:05.2]");
    }
}

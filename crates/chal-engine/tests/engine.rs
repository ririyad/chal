// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs `Engine` against the scripted fake engine in `src/bin`.

use std::process::Command;
use std::time::Duration;

use chal_engine::{Engine, EngineError, EngineLine, Limit, Score};

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

fn fake(mode: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_chal-fake-engine"));
    command.arg(mode);
    command
}

#[test]
fn handshake_reads_the_name() {
    let mut engine = Engine::start_command(fake("")).unwrap();
    assert_eq!(engine.name(), "Stockfish 17 (fake)");
    engine.is_ready().unwrap();
    engine.new_game().unwrap();
}

#[test]
fn analyse_reports_scored_infos_and_bestmove() {
    let mut engine = Engine::start_command(fake("")).unwrap();
    let mut depths = Vec::new();
    let best = engine
        .analyse(
            START,
            Limit {
                depth: Some(2),
                movetime: Some(Duration::from_secs(1)),
            },
            |info| depths.push(info.depth),
        )
        .unwrap();
    assert_eq!(depths, [Some(1), Some(2)]);
    assert_eq!(best.best.as_deref(), Some("e2e4"));
    assert_eq!(best.ponder.as_deref(), Some("e7e5"));
}

#[test]
fn multipv_gives_one_line_per_rank() {
    let mut engine = Engine::start_command(fake("")).unwrap();
    engine.set_option("MultiPV", "3").unwrap();
    let mut lines = Vec::new();
    engine
        .analyse(
            START,
            Limit {
                depth: Some(2),
                movetime: None,
            },
            |info| {
                if info.depth == Some(2) {
                    lines.push((info.multipv, info.score));
                }
            },
        )
        .unwrap();
    assert_eq!(
        lines,
        [
            (Some(1), Some(Score::Centipawns(20))),
            (Some(2), Some(Score::Centipawns(10))),
            (Some(3), Some(Score::Centipawns(0))),
        ]
    );
}

#[test]
fn searches_the_position_after_moves() {
    let mut engine = Engine::start_command(fake("mate")).unwrap();
    let mut moves = Vec::new();
    for _ in 0..4 {
        let best = engine
            .analyse_after(START, &moves, Limit::default(), |_| {})
            .unwrap();
        moves.extend(best.best);
    }
    assert_eq!(moves, ["f2f3", "e7e5", "g2g4", "d8h4"]);
}

#[test]
fn infinite_search_ends_on_stop() {
    let mut engine = Engine::start_command(fake("")).unwrap();
    engine.go(START, Limit::default()).unwrap();
    let mut saw_info = false;
    while let Some(line) = engine.next_line(Duration::from_millis(500)).unwrap() {
        saw_info |= matches!(line, EngineLine::Info(_));
    }
    assert!(saw_info);
    engine.stop().unwrap();
    let mut best = None;
    while let Some(line) = engine.next_line(Duration::from_secs(5)).unwrap() {
        if let EngineLine::BestMove(b) = line {
            best = Some(b);
            break;
        }
    }
    assert_eq!(best.and_then(|b| b.best).as_deref(), Some("e2e4"));
}

#[test]
fn an_engine_that_never_answers_times_out() {
    let result = Engine::start_command(fake("silent"));
    assert!(matches!(result, Err(EngineError::Timeout("uci"))));
}

#[test]
fn a_crash_during_search_is_reported() {
    let mut engine = Engine::start_command(fake("crash")).unwrap();
    let result = engine.analyse(START, Limit::default(), |_| {});
    assert!(matches!(result, Err(EngineError::Exited)));
}

#[test]
fn a_missing_program_fails_to_spawn() {
    let result = Engine::start(std::path::Path::new("/no/such/engine"));
    assert!(matches!(result, Err(EngineError::Spawn(_))));
}

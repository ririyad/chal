// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs a UCI engine as a child process. A reader thread turns its output
//! into [`EngineLine`]s; the owner of [`Engine`] sends commands and waits for
//! answers, so an `Engine` belongs on a worker thread, never the UI thread.

use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::uci::{BestMove, EngineLine, Info, parse_line};

/// How long the engine may take to answer `uci` or `isready`.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// How much longer than its movetime a search may take before the engine
/// counts as hung.
const SEARCH_GRACE: Duration = Duration::from_secs(30);
/// How long `quit` may take before the process is killed.
const QUIT_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("could not start the engine: {0}")]
    Spawn(#[source] io::Error),
    #[error("could not talk to the engine: {0}")]
    Io(#[from] io::Error),
    #[error("the engine did not answer `{0}` in time")]
    Timeout(&'static str),
    #[error("the engine stopped running")]
    Exited,
}

/// When a search should stop. With neither set, it runs until
/// [`Engine::stop`]. With both, it stops at whichever comes first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limit {
    pub depth: Option<u32>,
    pub movetime: Option<Duration>,
}

pub struct Engine {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<EngineLine>,
    name: String,
}

impl Engine {
    /// Starts the engine at `path` and completes the UCI handshake.
    pub fn start(path: &Path) -> Result<Self, EngineError> {
        Self::start_command(Command::new(path))
    }

    /// Like [`Engine::start`], for a command with arguments (used by tests).
    pub fn start_command(mut command: Command) -> Result<Self, EngineError> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        hide_console_window(&mut command);
        let mut child = command.spawn().map_err(EngineError::Spawn)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(EngineError::Exited);
        };

        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(parse_line(&line)).is_err() {
                    break;
                }
            }
        });

        let mut engine = Self {
            child,
            stdin,
            lines,
            name: String::new(),
        };
        engine.handshake()?;
        Ok(engine)
    }

    /// The name from `id name`, such as `Stockfish 17.1`.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn send(&mut self, command: &str) -> Result<(), EngineError> {
        writeln!(self.stdin, "{command}")?;
        self.stdin.flush()?;
        Ok(())
    }

    pub fn set_option(&mut self, name: &str, value: &str) -> Result<(), EngineError> {
        self.send(&format!("setoption name {name} value {value}"))
    }

    /// Waits until the engine has processed everything sent so far.
    pub fn is_ready(&mut self) -> Result<(), EngineError> {
        self.send("isready")?;
        self.wait_for("isready", |line| matches!(line, EngineLine::ReadyOk))?;
        Ok(())
    }

    /// Tells the engine a new game starts, so it can clear its hash.
    pub fn new_game(&mut self) -> Result<(), EngineError> {
        self.send("ucinewgame")?;
        self.is_ready()
    }

    /// Starts searching the position given as FEN.
    pub fn go(&mut self, fen: &str, limit: Limit) -> Result<(), EngineError> {
        self.go_after(fen, &[], limit)
    }

    /// Starts searching the position after `moves` (in UCI notation) from
    /// `fen`. Knowing the moves, the engine sees repetitions coming.
    pub fn go_after(
        &mut self,
        fen: &str,
        moves: &[String],
        limit: Limit,
    ) -> Result<(), EngineError> {
        let mut position = format!("position fen {fen}");
        if !moves.is_empty() {
            position.push_str(" moves ");
            position.push_str(&moves.join(" "));
        }
        self.send(&position)?;
        let mut go = String::from("go");
        if let Some(depth) = limit.depth {
            go.push_str(&format!(" depth {depth}"));
        }
        if let Some(time) = limit.movetime {
            go.push_str(&format!(" movetime {}", time.as_millis()));
        }
        if limit == Limit::default() {
            go.push_str(" infinite");
        }
        self.send(&go)
    }

    /// Asks a running search to finish; its `bestmove` follows.
    pub fn stop(&mut self) -> Result<(), EngineError> {
        self.send("stop")
    }

    /// The next line from the engine, or `None` if none came within `timeout`.
    pub fn next_line(&self, timeout: Duration) -> Result<Option<EngineLine>, EngineError> {
        match self.lines.recv_timeout(timeout) {
            Ok(line) => Ok(Some(line)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(EngineError::Exited),
        }
    }

    /// Searches `fen` until `limit`, calling `on_info` for every `info` line
    /// with a score, and returns the best move. With a movetime in `limit`,
    /// an engine that never answers ends in [`EngineError::Timeout`].
    pub fn analyse(
        &mut self,
        fen: &str,
        limit: Limit,
        on_info: impl FnMut(&Info),
    ) -> Result<BestMove, EngineError> {
        self.analyse_after(fen, &[], limit, on_info)
    }

    /// Like [`Engine::analyse`], for the position after `moves` (in UCI
    /// notation) from `fen`.
    pub fn analyse_after(
        &mut self,
        fen: &str,
        moves: &[String],
        limit: Limit,
        mut on_info: impl FnMut(&Info),
    ) -> Result<BestMove, EngineError> {
        self.go_after(fen, moves, limit)?;
        let deadline = limit.movetime.map(|t| Instant::now() + t + SEARCH_GRACE);
        loop {
            let line = match deadline {
                Some(deadline) => self
                    .next_line(deadline.saturating_duration_since(Instant::now()))?
                    .ok_or(EngineError::Timeout("go"))?,
                None => self.lines.recv().map_err(|_| EngineError::Exited)?,
            };
            match line {
                EngineLine::Info(info) if info.score.is_some() => on_info(&info),
                EngineLine::BestMove(best) => return Ok(best),
                _ => {}
            }
        }
    }

    fn handshake(&mut self) -> Result<(), EngineError> {
        self.send("uci")?;
        let mut name = String::new();
        self.wait_for("uci", |line| match line {
            EngineLine::IdName(id) => {
                name = id.clone();
                false
            }
            line => matches!(line, EngineLine::UciOk),
        })?;
        self.name = name;
        Ok(())
    }

    /// Reads lines until `done` accepts one, or gives up after a timeout.
    fn wait_for(
        &self,
        command: &'static str,
        mut done: impl FnMut(&EngineLine) -> bool,
    ) -> Result<(), EngineError> {
        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next_line(left)? {
                Some(line) if done(&line) => return Ok(()),
                Some(_) => {}
                None => return Err(EngineError::Timeout(command)),
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.send("quit");
        let deadline = Instant::now() + QUIT_TIMEOUT;
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// On Windows a console program started from a GUI app would flash a console
/// window; this flag stops that.
#[cfg(windows)]
fn hide_console_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console_window(_command: &mut Command) {}

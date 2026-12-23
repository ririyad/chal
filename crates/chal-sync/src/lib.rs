// SPDX-License-Identifier: GPL-3.0-or-later
//! Downloads a user's own games from Lichess and Chess.com, only the new
//! ones after the first time.
//!
//! [`sync_account`] talks to one site for one username, one request at a
//! time, and hands the games over in batches. Each batch comes with a
//! [`Cursor`] to store beside it, so a sync that is stopped or cut off goes
//! on from there. Requests overlap a little on purpose; games are recognised
//! by [`SyncedGame::source_id`].

mod chesscom;
mod lichess;
mod net;
mod time;

use std::ops::ControlFlow;

use chal_core::Game;
use chal_pgn::GameError;

pub use net::{Net, Reply, Web};

/// A site Chal can sync from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Site {
    Lichess,
    ChessCom,
}

impl Site {
    pub const ALL: [Site; 2] = [Site::Lichess, Site::ChessCom];

    /// The name shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Site::Lichess => "Lichess",
            Site::ChessCom => "Chess.com",
        }
    }

    /// The name stored in a database's `source` column.
    pub fn source(self) -> &'static str {
        match self {
            Site::Lichess => "lichess",
            Site::ChessCom => "chesscom",
        }
    }

    /// The [`Cursor::stream`]s this site uses.
    pub fn streams(self) -> &'static [&'static str] {
        match self {
            Site::Lichess => &["lichess", "lichess-correspondence"],
            Site::ChessCom => &["chesscom"],
        }
    }
}

/// One downloaded game.
#[derive(Clone, Debug)]
pub struct SyncedGame {
    pub game: Game,
    /// The game's own id on its site, the same every time it is downloaded.
    pub source_id: String,
}

/// How far one stream of games has been downloaded. Lichess has two, since
/// correspondence games finish long after they start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// Which stream, such as `lichess`. Unique across sites.
    pub stream: &'static str,
    /// Unix time in seconds of the newest game so far.
    pub time: i64,
}

/// What a running sync has to say.
#[derive(Clone, Debug)]
pub enum Update {
    /// Games of a batch that is still arriving, so that a long download
    /// shows progress and can be stopped. A stopped batch is dropped.
    Receiving {
        games: usize,
    },
    Games(Batch),
    /// The site asked for a pause; repeated every second.
    Waiting {
        seconds: u64,
    },
}

#[derive(Clone, Debug)]
pub struct Batch {
    pub games: Vec<SyncedGame>,
    /// Games that could not be read.
    pub unreadable: Vec<GameError>,
    /// Store this together with the games. `None` when nothing new is known.
    pub cursor: Option<Cursor>,
    /// Months done and in all, for sites that download by month.
    pub months: Option<(usize, usize)>,
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("\"{0}\" is not a possible username")]
    BadUsername(String),
    #[error("{site} has no player called \"{username}\"", site = .site.label())]
    UnknownPlayer { site: Site, username: String },
    #[error("{} is asking for a longer pause; try again later", .0.label())]
    TooManyRequests(Site),
    #[error("{site} answered with an error ({status})", site = .site.label())]
    Status { site: Site, status: u16 },
    #[error("could not reach {site}: {reason}", site = .site.label())]
    Unreachable { site: Site, reason: String },
    #[error("{site} sent something Chal does not understand: {reason}", site = .site.label())]
    BadAnswer { site: Site, reason: String },
}

/// Whether a sync ran to its end or `on_update` stopped it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Finished,
    Stopped,
}

/// Downloads the games `username` has finished on `site` since `cursors`
/// (as handed out by earlier syncs; none the first time), oldest first.
/// Variants such as Chess960 are left out. `on_update` can stop the sync.
pub fn sync_account(
    net: &dyn Net,
    site: Site,
    username: &str,
    cursors: &[Cursor],
    on_update: &mut dyn FnMut(Update) -> ControlFlow<()>,
) -> Result<Outcome, SyncError> {
    let username = username.trim();
    if !is_username(username) {
        return Err(SyncError::BadUsername(username.to_owned()));
    }
    let mut job = Job {
        net,
        site,
        username,
        cursors,
        on_update,
    };
    let ended = match site {
        Site::Lichess => lichess::sync(&mut job),
        Site::ChessCom => chesscom::sync(&mut job),
    };
    match ended {
        Ok(()) => Ok(Outcome::Finished),
        Err(Halt::Stopped) => Ok(Outcome::Stopped),
        Err(Halt::Failed(error)) => Err(error),
    }
}

/// The username in what the user typed or pasted: the name itself, `@name`,
/// or the address of a profile such as `https://lichess.org/@/name`.
pub fn username_in(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches('/');
    let name = text.rsplit('/').next()?.trim_start_matches('@');
    is_username(name).then_some(name)
}

/// Both sites allow letters, digits, `-` and `_`, so a checked name is safe
/// to put in a URL.
fn is_username(name: &str) -> bool {
    (2..=30).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn has_moves(game: &Game) -> bool {
    game.next(Game::ROOT).is_some()
}

/// Why a sync ended early.
enum Halt {
    Stopped,
    Failed(SyncError),
}

impl From<SyncError> for Halt {
    fn from(error: SyncError) -> Self {
        Halt::Failed(error)
    }
}

struct Job<'a> {
    net: &'a dyn Net,
    site: Site,
    username: &'a str,
    cursors: &'a [Cursor],
    on_update: &'a mut dyn FnMut(Update) -> ControlFlow<()>,
}

impl Job<'_> {
    fn cursor(&self, stream: &str) -> Option<i64> {
        self.cursors
            .iter()
            .find(|cursor| cursor.stream == stream)
            .map(|cursor| cursor.time)
    }

    fn update(&mut self, update: Update) -> Result<(), Halt> {
        match (self.on_update)(update) {
            ControlFlow::Continue(()) => Ok(()),
            ControlFlow::Break(()) => Err(Halt::Stopped),
        }
    }

    fn unknown_player(&self) -> SyncError {
        SyncError::UnknownPlayer {
            site: self.site,
            username: self.username.to_owned(),
        }
    }

    fn bad_answer(&self, reason: impl ToString) -> SyncError {
        SyncError::BadAnswer {
            site: self.site,
            reason: reason.to_string(),
        }
    }
}

#[cfg(test)]
mod testing;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeNet;

    #[test]
    fn names_that_cannot_be_usernames_are_refused_before_any_request() {
        for name in ["", "a", "two words", "a/b", "me@example.com", "x?y=1"] {
            let net = FakeNet::default();
            let result = sync_account(&net, Site::Lichess, name, &[], &mut |_| {
                ControlFlow::Continue(())
            });
            assert!(matches!(result, Err(SyncError::BadUsername(_))), "{name}");
            assert!(net.asked().is_empty());
        }
        assert!(is_username("Some_Player-1"));
    }

    #[test]
    fn usernames_are_found_in_profile_addresses() {
        assert_eq!(username_in(" Some_Player-1 "), Some("Some_Player-1"));
        assert_eq!(username_in("@rook"), Some("rook"));
        assert_eq!(username_in("https://lichess.org/@/rook"), Some("rook"));
        assert_eq!(
            username_in("https://www.chess.com/member/rook/"),
            Some("rook")
        );
        for bad in ["", "two words", "me@example.com", "x?y=1"] {
            assert_eq!(username_in(bad), None, "{bad}");
        }
    }

    #[test]
    fn errors_read_plainly() {
        let error = SyncError::UnknownPlayer {
            site: Site::ChessCom,
            username: "nobody".to_owned(),
        };
        assert_eq!(
            error.to_string(),
            "Chess.com has no player called \"nobody\""
        );
    }
}

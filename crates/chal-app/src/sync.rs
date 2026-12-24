// SPDX-License-Identifier: GPL-3.0-or-later
//! Copying the user's own games from Lichess and Chess.com into My games.
//!
//! Chal is an offline app and this is an extra: nothing here runs until the
//! user has added a username in Settings and presses "Sync now". This is
//! the only place that starts a sync, and it must stay that way: no sync at
//! startup, on a timer or as part of anything else.

use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::ControlFlow;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chal_db::{Database, DbError, SyncPoint};
use chal_sync::{Batch, Cursor, Net, Outcome, Site, SyncError, Update, Web, sync_account};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::databases::{self, count_text, plural};
use crate::settings::Settings;
use crate::ui::{AccountRow, MainWindow};

const MY_GAMES: &str = "My games";

thread_local! {
    /// Set while a sync runs; storing true asks it to stop.
    static CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
    /// The rows in Settings, changed in place so that a half-typed username
    /// stays while the other row changes.
    static ROWS: Rc<VecModel<AccountRow>> = Rc::new(VecModel::default());
    /// What the last sync could not do, by site.
    static PROBLEMS: RefCell<Vec<(Site, String)>> = const { RefCell::new(Vec::new()) };
    /// The games the last sync brought, marked "New" in the list.
    static NEW: RefCell<HashSet<i64>> = RefCell::new(HashSet::new());
}

/// A username on a site.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Account {
    site: Site,
    username: String,
}

fn accounts() -> Vec<Account> {
    accounts_in(&Settings::load())
}

fn accounts_in(settings: &Settings) -> Vec<Account> {
    Site::ALL
        .into_iter()
        .filter_map(|site| {
            let username = settings.account(site)?.to_owned();
            Some(Account { site, username })
        })
        .collect()
}

/// The usernames that are the user's own, for reports.
pub fn own_names() -> Vec<String> {
    let mut names: Vec<String> = accounts().into_iter().map(|a| a.username).collect();
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Whether the last sync brought game `id` of My games.
pub fn is_new(id: i64) -> bool {
    NEW.with(|new| new.borrow().contains(&id))
}

/// Forgets games just removed: their ids can be reused.
pub fn forget_removed(name: &str, ids: &[i64]) {
    if name == MY_GAMES {
        NEW.with(|new| new.borrow_mut().retain(|id| !ids.contains(id)));
    }
}

/// Fills the accounts in Settings and shows "Sync now" if there are any.
pub fn show_accounts(window: &MainWindow) {
    let settings = Settings::load();
    let now = unix_now();
    window.set_has_accounts(!accounts_in(&settings).is_empty());
    ROWS.with(|rows| {
        for (index, site) in Site::ALL.into_iter().enumerate() {
            let row = account_row(site, settings.account(site), now);
            if index < rows.row_count() {
                rows.set_row_data(index, row);
            } else {
                rows.push(row);
            }
        }
        window.set_accounts(ModelRc::from(Rc::clone(rows)));
    });
}

fn account_row(site: Site, username: Option<&str>, now: i64) -> AccountRow {
    let problem = PROBLEMS.with(|problems| {
        let problems = problems.borrow();
        let found = problems.iter().find(|(at, _)| *at == site);
        found.map(|(_, text)| text.clone())
    });
    let status = match (&problem, username) {
        (Some(problem), _) => problem.clone(),
        (None, Some(username)) => stored_text(site, username, now),
        (None, None) => String::new(),
    };
    let removed = username.map_or(0, |_| removed_count(site));
    AccountRow {
        site: site.label().into(),
        username: username.unwrap_or_default().into(),
        status: status.into(),
        problem: problem.is_some(),
        removed: left_out_text(removed).into(),
    }
}

fn removed_count(site: Site) -> u64 {
    databases::with_database(MY_GAMES, |db| db.removed_count(site.source()))
        .and_then(Result::ok)
        .unwrap_or(0)
}

/// Why games may be missing after a sync; empty when none were removed.
fn left_out_text(removed: u64) -> String {
    match removed {
        0 => String::new(),
        1 => "1 game you removed is left out.".to_owned(),
        _ => format!("{} you removed are left out.", games_text(removed)),
    }
}

/// "Synced 2 hours ago. 1,204 games."
fn stored_text(site: Site, username: &str, now: i64) -> String {
    let source = site.source();
    let found = databases::with_database(MY_GAMES, |db| {
        Ok::<_, DbError>((
            db.synced_at(source, username)?,
            db.synced_count(source, username)?,
        ))
    });
    match found {
        Some(Ok((Some(at), games))) => {
            format!("Synced {}. {}.", ago(now - at), games_text(games))
        }
        Some(Ok((None, 0))) => "Not synced yet.".to_owned(),
        Some(Ok((None, games))) => format!("Not finished yet. {} so far.", games_text(games)),
        _ => String::new(),
    }
}

/// Adds the username typed in row `index` of Settings.
pub fn add_account(window: &MainWindow, index: i32, text: &str) {
    let Some(site) = site_at(index).filter(|_| !window.get_syncing()) else {
        return;
    };
    match chal_sync::username_in(text) {
        Some(username) => set_account(window, site, username),
        None if text.trim().is_empty() => {}
        None => {
            set_problem(site, Some("That is not a possible username.".to_owned()));
            show_accounts(window);
        }
    }
}

/// Forgets the username in row `index`. Its games stay, but adding it again
/// starts afresh, so games the user removed come back too.
pub fn remove_account(window: &MainWindow, index: i32) {
    let Some(site) = site_at(index).filter(|_| !window.get_syncing()) else {
        return;
    };
    let username = Settings::load().account(site).map(str::to_owned);
    set_account(window, site, "");
    if let Some(username) = username {
        sync_afresh(window, Account { site, username }, "");
    }
}

/// Lets the next sync of the username in row `index` bring back the games
/// the user removed. Goes online only when they press "Sync now".
pub fn bring_back(window: &MainWindow, index: i32) {
    let Some(site) = site_at(index).filter(|_| !window.get_syncing()) else {
        return;
    };
    let account = accounts().into_iter().find(|account| account.site == site);
    if let Some(account) = account {
        window.set_sync_problem(false);
        let done = "Press Sync now to download the removed games again.";
        sync_afresh(window, account, done);
    }
}

/// On a worker thread, because a running import can hold the database.
fn sync_afresh(window: &MainWindow, account: Account, done: &'static str) {
    let Some(path) = databases::path_of(MY_GAMES) else {
        return;
    };
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let Account { site, username } = &account;
        let result = Database::open_another(&path)
            .and_then(|mut db| db.sync_afresh(site.source(), site.streams(), username));
        let _ = weak.upgrade_in_event_loop(move |window| {
            match result {
                Ok(()) if window.get_syncing() => {}
                Ok(()) => window.set_sync_status(done.into()),
                Err(error) => set_problem(
                    account.site,
                    Some(format!("Could not bring removed games back: {error}.")),
                ),
            }
            show_accounts(&window);
        });
    });
}

fn set_account(window: &MainWindow, site: Site, username: &str) {
    let mut settings = Settings::load();
    settings.set_account(site, username);
    let problem = settings
        .save()
        .err()
        .map(|error| format!("Could not save the username: {error}."));
    set_problem(site, problem);
    window.set_sync_status("".into());
    show_accounts(window);
}

fn set_problem(site: Site, problem: Option<String>) {
    PROBLEMS.with(|problems| {
        let mut problems = problems.borrow_mut();
        problems.retain(|(at, _)| *at != site);
        problems.extend(problem.map(|text| (site, text)));
    });
}

fn site_at(index: i32) -> Option<Site> {
    usize::try_from(index)
        .ok()
        .and_then(|index| Site::ALL.get(index).copied())
}

/// "Sync now", or "Stop sync" while one runs.
pub fn clicked(window: &MainWindow) {
    if let Some(cancel) = CANCEL.with(|cancel| cancel.borrow().clone()) {
        cancel.store(true, Ordering::Relaxed);
        window.set_sync_status("Stopping…".into());
        return;
    }
    let accounts = accounts();
    let Some(path) = databases::path_of(MY_GAMES) else {
        window.set_sync_status("My games is not open, so there is nowhere to sync to.".into());
        return;
    };
    if accounts.is_empty() || window.get_importing() {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    CANCEL.with(|slot| *slot.borrow_mut() = Some(Arc::clone(&cancel)));
    PROBLEMS.with(|problems| problems.borrow_mut().clear());
    window.set_syncing(true);
    window.set_sync_problem(false);
    window.set_sync_progress(-1.0);
    window.set_sync_status("Connecting…".into());
    // Whatever is listed, this is where the games go.
    if window.get_list_source() != MY_GAMES {
        crate::db_list::choose(window, MY_GAMES);
    }
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let summary = Database::open_another(&path).map(|mut db| {
            run(&Web::new(), &mut db, &accounts, &cancel, &mut |progress| {
                let _ = weak.upgrade_in_event_loop(move |window| show_progress(&window, &progress));
            })
        });
        let _ = weak.upgrade_in_event_loop(move |window| finish(&window, summary));
    });
}

fn show_progress(window: &MainWindow, progress: &Progress) {
    window.set_sync_status(progress.text.as_str().into());
    window.set_sync_progress(progress.fraction);
    if progress.saved {
        databases::refresh_status(window);
        // An empty list fills up as soon as there is something to show.
        if window.get_games().row_count() == 0 {
            crate::db_list::refresh_if_showing(window, MY_GAMES);
        }
    }
}

fn finish(window: &MainWindow, summary: Result<Summary, DbError>) {
    CANCEL.with(|cancel| *cancel.borrow_mut() = None);
    window.set_syncing(false);
    window.set_sync_progress(-1.0);
    match summary {
        Ok(summary) => {
            for done in &summary.sites {
                if let Ended::Failed(failure) = &done.ended {
                    set_problem(done.site, Some(row_text(done.site, failure)));
                }
            }
            window.set_sync_status(summary_text(&summary.sites).into());
            window.set_sync_problem(summary.failed());
            NEW.with(|new| *new.borrow_mut() = summary.new_games);
        }
        Err(error) => {
            window.set_sync_status(format!("Could not open My games: {error}").into());
            window.set_sync_problem(true);
        }
    }
    show_accounts(window);
    databases::refresh_status(window);
    crate::db_list::refresh_if_showing(window, MY_GAMES);
}

#[derive(Debug, Default, PartialEq)]
struct Progress {
    text: String,
    /// 0 to 1, or -1 when the site doesn't say how much there is.
    fraction: f32,
    /// New games are in the database.
    saved: bool,
}

#[derive(Debug)]
enum Failure {
    Site(SyncError),
    Database(DbError),
}

#[derive(Debug)]
enum Ended {
    Finished,
    Stopped,
    Failed(Failure),
}

#[derive(Debug)]
struct SiteDone {
    site: Site,
    added: usize,
    unreadable: usize,
    /// Games the user removed, which a sync does not bring back.
    left_out: u64,
    ended: Ended,
}

#[derive(Debug, Default)]
struct Summary {
    sites: Vec<SiteDone>,
    /// Games to mark as new: none from an account's first sync, where every
    /// game is.
    new_games: HashSet<i64>,
}

impl Summary {
    fn failed(&self) -> bool {
        self.sites
            .iter()
            .any(|done| matches!(done.ended, Ended::Failed(_)))
    }
}

/// Syncs the accounts one after the other. One that fails does not keep the
/// next from its turn; stopping ends all of it.
fn run(
    net: &dyn Net,
    db: &mut Database,
    accounts: &[Account],
    cancel: &AtomicBool,
    show: &mut dyn FnMut(Progress),
) -> Summary {
    let mut summary = Summary::default();
    for account in accounts {
        let done = sync_one(net, db, account, cancel, show, &mut summary.new_games);
        let stopped = matches!(done.ended, Ended::Stopped);
        summary.sites.push(done);
        if stopped {
            break;
        }
    }
    summary
}

fn sync_one(
    net: &dyn Net,
    db: &mut Database,
    account: &Account,
    cancel: &AtomicBool,
    show: &mut dyn FnMut(Progress),
    new_games: &mut HashSet<i64>,
) -> SiteDone {
    let site = account.site;
    let mut done = SiteDone {
        site,
        added: 0,
        unreadable: 0,
        left_out: db.removed_count(site.source()).unwrap_or(0),
        ended: Ended::Stopped,
    };
    let (cursors, first) = match starting_point(db, account) {
        Ok(start) => start,
        Err(error) => {
            done.ended = Ended::Failed(Failure::Database(error));
            return done;
        }
    };
    show(Progress {
        text: format!("{}: looking for new games…", site.label()),
        fraction: -1.0,
        saved: false,
    });
    let mut database_error = None;
    let ended = sync_account(net, site, &account.username, &cursors, &mut |update| {
        if cancel.load(Ordering::Relaxed) {
            return ControlFlow::Break(());
        }
        let saved = matches!(update, Update::Games(_));
        let mut receiving = 0;
        let mut months = None;
        match update {
            Update::Waiting { seconds } => {
                show(Progress {
                    text: waiting_text(site, seconds),
                    fraction: -1.0,
                    saved: false,
                });
                return ControlFlow::Continue(());
            }
            Update::Receiving { games } => receiving = games,
            Update::Games(batch) => match save(db, account, &batch) {
                Ok(ids) => {
                    months = batch.months;
                    done.added += ids.len();
                    done.unreadable += batch.unreadable.len();
                    if !first {
                        new_games.extend(ids);
                    }
                }
                Err(error) => {
                    database_error = Some(error);
                    return ControlFlow::Break(());
                }
            },
        }
        show(Progress {
            text: progress_text(site, first, done.added, receiving, months),
            fraction: months.map_or(-1.0, |(now, all)| now as f32 / all as f32),
            saved,
        });
        ControlFlow::Continue(())
    });
    done.ended = match (database_error, ended) {
        (Some(error), _) => Ended::Failed(Failure::Database(error)),
        (None, Ok(Outcome::Stopped)) => Ended::Stopped,
        (None, Ok(Outcome::Finished)) => match db.sync_finished(site.source(), &account.username) {
            Ok(()) => Ended::Finished,
            Err(error) => Ended::Failed(Failure::Database(error)),
        },
        (None, Err(error)) => Ended::Failed(Failure::Site(error)),
    };
    done
}

/// How far earlier syncs got, and whether none has finished yet.
fn starting_point(db: &Database, account: &Account) -> Result<(Vec<Cursor>, bool), DbError> {
    let mut cursors = Vec::new();
    for &stream in account.site.streams() {
        let time = db.sync_time(stream, &account.username)?;
        cursors.extend(time.map(|time| Cursor { stream, time }));
    }
    let synced = db.synced_at(account.site.source(), &account.username)?;
    Ok((cursors, synced.is_none()))
}

/// Saves a batch and returns the ids of the games that were not there.
fn save(db: &mut Database, account: &Account, batch: &Batch) -> Result<Vec<i64>, DbError> {
    let point = batch.cursor.as_ref().map(|cursor| SyncPoint {
        stream: cursor.stream,
        username: &account.username,
        time: cursor.time,
    });
    let games = batch
        .games
        .iter()
        .map(|synced| (synced.source_id.as_str(), &synced.game));
    Ok(db.add_synced(account.site.source(), games, point)?.added)
}

fn progress_text(
    site: Site,
    first: bool,
    added: usize,
    receiving: usize,
    months: Option<(usize, usize)>,
) -> String {
    let label = site.label();
    if let Some((now, all)) = months {
        return format!("{label}: month {now} of {all}, {}…", new_games_text(added));
    }
    if first {
        // Everything that arrives is new, so it can be counted at once.
        return format!("{label}: {} so far…", plural(added + receiving, "game"));
    }
    if added == 0 {
        return format!("{label}: looking for new games…");
    }
    format!("{label}: {}…", new_games_text(added))
}

fn waiting_text(site: Site, seconds: u64) -> String {
    format!(
        "{} asked for a short pause. Going on in {seconds} s…",
        site.label()
    )
}

/// What the whole sync did, and what went wrong.
fn summary_text(sites: &[SiteDone]) -> String {
    let added: usize = sites.iter().map(|done| done.added).sum();
    let stopped = sites
        .iter()
        .any(|done| matches!(done.ended, Ended::Stopped));
    let mut parts = Vec::new();
    if stopped {
        parts.push("Stopped.".to_owned());
    }
    let unreached = |done: &SiteDone| {
        matches!(
            done.ended,
            Ended::Failed(Failure::Site(SyncError::Unreachable { .. }))
        )
    };
    if added > 0 {
        let new = new_games_text(added);
        let with_games: Vec<&SiteDone> = sites.iter().filter(|done| done.added > 0).collect();
        parts.push(if let [only] = with_games.as_slice() {
            format!("{new} from {}.", only.site.label())
        } else {
            let by_site: Vec<String> = with_games
                .iter()
                .map(|done| format!("{} from {}", count(done.added), done.site.label()))
                .collect();
            format!("{new}: {}.", by_site.join(", "))
        });
    } else if sites
        .iter()
        .any(|done| matches!(done.ended, Ended::Finished))
    {
        parts.push("No new games.".to_owned());
        let left_out = sites.iter().map(|done| done.left_out).sum();
        if left_out > 0 {
            let them = if left_out == 1 { "it" } else { "them" };
            parts.push(format!(
                "{} Settings can bring {them} back.",
                left_out_text(left_out)
            ));
        }
    }
    let unreadable: usize = sites.iter().map(|done| done.unreadable).sum();
    if unreadable > 0 {
        parts.push(format!("{} could not be read.", plural(unreadable, "game")));
    }
    if sites.len() > 1 && sites.iter().all(unreached) {
        parts.push(offline_text("Lichess or Chess.com"));
    } else {
        for done in sites {
            if let Ended::Failed(failure) = &done.ended {
                parts.push(failure_text(done.site, failure));
            }
        }
    }
    if stopped {
        parts.push("Sync now goes on from here.".to_owned());
    }
    parts.join(" ")
}

fn offline_text(site: &str) -> String {
    format!(
        "Could not reach {site}. Check the internet connection and try again; \
         everything else in Chal works without one."
    )
}

fn failure_text(site: Site, failure: &Failure) -> String {
    match failure {
        Failure::Site(SyncError::Unreachable { .. }) => offline_text(site.label()),
        Failure::Site(error @ SyncError::UnknownPlayer { .. }) => {
            format!("{error}. Check the spelling in Settings.")
        }
        Failure::Site(error) => format!("{error}."),
        Failure::Database(error) => format!("Could not save the games: {error}."),
    }
}

/// What went wrong, under the username it went wrong for.
fn row_text(site: Site, failure: &Failure) -> String {
    match failure {
        Failure::Site(SyncError::UnknownPlayer { .. }) => {
            format!("Not found on {}. Check the spelling.", site.label())
        }
        _ => failure_text(site, failure),
    }
}

fn new_games_text(games: usize) -> String {
    if games == 1 {
        "1 new game".to_owned()
    } else {
        format!("{} new games", count(games))
    }
}

fn games_text(games: u64) -> String {
    let noun = if games == 1 { "game" } else { "games" };
    format!("{} {noun}", count_text(Some(games)))
}

fn count(games: usize) -> String {
    count_text(u64::try_from(games).ok())
}

/// "just now", "5 minutes ago", "3 days ago".
fn ago(seconds: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let (count, unit) = match seconds {
        ..MINUTE => return "just now".to_owned(),
        MINUTE..HOUR => (seconds / MINUTE, "minute"),
        HOUR..DAY => (seconds / HOUR, "hour"),
        _ => (seconds / DAY, "day"),
    };
    format!("{} ago", plural(usize::try_from(count).unwrap_or(0), unit))
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Duration;

    use chal_sync::Reply;

    use super::*;

    /// Answers every request with one of its texts, by a part of the
    /// address, and counts the requests.
    #[derive(Default)]
    struct FakeNet {
        answers: Vec<(&'static str, String)>,
        requests: Cell<usize>,
    }

    impl Net for FakeNet {
        fn get(&self, url: &str, _accept: &str) -> Result<Reply, String> {
            self.requests.set(self.requests.get() + 1);
            let (_, body) = self
                .answers
                .iter()
                .find(|(part, _)| url.contains(part))
                .ok_or("no connection")?;
            Ok(Reply {
                status: 200,
                body: Box::new(std::io::Cursor::new(body.clone().into_bytes())),
            })
        }

        fn sleep(&self, _: Duration) {}
    }

    fn lichess_games(ids: &[&str]) -> String {
        ids.iter()
            .map(|id| {
                format!(
                    "[White \"Me\"]\n[Black \"{id}\"]\n[GameId \"{id}\"]\n\
                     [UTCDate \"2026.12.01\"]\n[UTCTime \"10:00:00\"]\n\n1. e4 e5 *\n\n"
                )
            })
            .collect()
    }

    fn lichess(ids: &[&str]) -> FakeNet {
        FakeNet {
            answers: vec![
                ("perfType=correspondence", String::new()),
                ("lichess.org", lichess_games(ids)),
            ],
            ..FakeNet::default()
        }
    }

    fn account(site: Site) -> Account {
        Account {
            site,
            username: "Me".to_owned(),
        }
    }

    fn sync(net: &FakeNet, db: &mut Database, accounts: &[Account]) -> Summary {
        run(net, db, accounts, &AtomicBool::new(false), &mut |_| {})
    }

    #[test]
    fn chal_starts_without_accounts() {
        assert!(accounts_in(&Settings::default()).is_empty());
    }

    #[test]
    fn without_accounts_nothing_goes_online() {
        let net = lichess(&["a"]);
        let mut db = Database::open_in_memory().unwrap();
        let summary = sync(&net, &mut db, &[]);
        assert!(summary.sites.is_empty());
        assert_eq!(net.requests.get(), 0);
    }

    /// The promise in docs/privacy.md: Chal goes online only from the sync
    /// button and the two Stockfish buttons.
    #[test]
    fn only_the_buttons_go_online() {
        let online = [
            "Web::new(",
            "download_stockfish(",
            "latest_stockfish_release(",
        ];
        let main = include_str!("main.rs");
        let startup = main
            .split("fn main()")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        for call in [
            "sync::clicked(",
            "engine_setup::download(",
            "check_for_update(",
        ] {
            assert_eq!(main.matches(call).count(), 1, "{call}");
            let before = startup.split(call).next().unwrap();
            let handler = before.rsplit("window.on_").next().unwrap();
            assert!(!handler.contains("});"), "{call} is outside a button");
        }
        let sources = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(sources).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if ["sync.rs", "engine_setup.rs"].contains(&name.as_str()) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for call in online {
                assert!(!text.contains(call), "{name} calls {call}");
            }
        }
    }

    #[test]
    fn the_first_sync_marks_nothing_as_new() {
        let mut db = Database::open_in_memory().unwrap();
        let me = [account(Site::Lichess)];
        let first = sync(&lichess(&["a", "b"]), &mut db, &me);
        assert_eq!(summary_text(&first.sites), "2 new games from Lichess.");
        assert!(first.new_games.is_empty());
        let second = sync(&lichess(&["a", "b", "c"]), &mut db, &me);
        assert_eq!(summary_text(&second.sites), "1 new game from Lichess.");
        assert_eq!(second.new_games, HashSet::from([3]));
        let third = sync(&lichess(&["c"]), &mut db, &me);
        assert_eq!(summary_text(&third.sites), "No new games.");
        assert!(!third.failed());
    }

    #[test]
    fn a_sync_says_which_games_it_left_out_and_can_bring_them_back() {
        let mut db = Database::open_in_memory().unwrap();
        let me = [account(Site::Lichess)];
        let net = lichess(&["a", "b"]);
        sync(&net, &mut db, &me);
        db.remove_games(&[1, 2]).unwrap();

        let again = sync(&net, &mut db, &me);
        assert_eq!(
            summary_text(&again.sites),
            "No new games. 2 games you removed are left out. Settings can bring them back."
        );
        assert_eq!(db.game_count().unwrap(), 0);

        let site = Site::Lichess;
        db.sync_afresh(site.source(), site.streams(), "Me").unwrap();
        let back = sync(&net, &mut db, &me);
        assert_eq!(summary_text(&back.sites), "2 new games from Lichess.");
        assert_eq!(db.game_count().unwrap(), 2);
        let third = sync(&net, &mut db, &me);
        assert_eq!(summary_text(&third.sites), "No new games.");
    }

    #[test]
    fn one_site_failing_leaves_the_other_its_turn() {
        let mut db = Database::open_in_memory().unwrap();
        let both = [account(Site::ChessCom), account(Site::Lichess)];
        let summary = sync(&lichess(&["a"]), &mut db, &both);
        assert!(summary.failed());
        assert_eq!(
            summary_text(&summary.sites),
            "1 new game from Lichess. Could not reach Chess.com. Check the internet \
             connection and try again; everything else in Chal works without one."
        );
        assert!(db.synced_at("chesscom", "Me").unwrap().is_none());
    }

    #[test]
    fn offline_says_so_once() {
        let mut db = Database::open_in_memory().unwrap();
        let both = [account(Site::Lichess), account(Site::ChessCom)];
        let summary = sync(&FakeNet::default(), &mut db, &both);
        let text = summary_text(&summary.sites);
        assert!(
            text.starts_with("Could not reach Lichess or Chess.com."),
            "{text}"
        );
        assert_eq!(text.matches("Could not reach").count(), 1);
    }

    #[test]
    fn stopping_ends_the_whole_sync() {
        let mut db = Database::open_in_memory().unwrap();
        let both = [account(Site::Lichess), account(Site::ChessCom)];
        let net = lichess(&["a"]);
        let summary = run(&net, &mut db, &both, &AtomicBool::new(true), &mut |_| {});
        assert_eq!(summary.sites.len(), 1);
        assert_eq!(net.requests.get(), 1);
        assert_eq!(
            summary_text(&summary.sites),
            "Stopped. Sync now goes on from here."
        );
        assert_eq!(db.game_count().unwrap(), 0);
    }

    #[test]
    fn progress_reads_plainly() {
        let text = |first, added, receiving, months| {
            progress_text(Site::ChessCom, first, added, receiving, months)
        };
        assert_eq!(text(true, 300, 25, None), "Chess.com: 325 games so far…");
        assert_eq!(
            text(false, 0, 25, None),
            "Chess.com: looking for new games…"
        );
        assert_eq!(
            text(true, 1204, 0, Some((3, 14))),
            "Chess.com: month 3 of 14, 1,204 new games…"
        );
        assert_eq!(ago(5), "just now");
        assert_eq!(ago(3700), "1 hour ago");
        assert_eq!(ago(200_000), "2 days ago");
    }
}

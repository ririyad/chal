// SPDX-License-Identifier: GPL-3.0-or-later
//! Reviewing many games in one go: queues games from the Database page and
//! reviews them in the background. The queue is in the databases, so what is
//! left can go on after Chal was closed, when the user says so.

use std::cell::{Cell, RefCell};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chal_analysis::{
    Evaluation, Evaluator, GameInHand, QueueError, QueueProgress, queue_engine, review_queue,
};
use chal_db::{Database, DbError, GameFilter, QueueState, ReviewQueue, SortBy};
use chal_engine::{Engine, EngineError, Limit};
use slint::{ComponentHandle, Model, Weak};

use crate::databases::{self, count_text};
use crate::settings::Settings;
use crate::ui::{GameRow, MainWindow};

/// The databases with a queue, in the order they are worked through.
const DATABASES: [&str; 2] = [MY_GAMES, "Masters"];
const MY_GAMES: &str = "My games";
/// The smallest hash table an engine gets, in MB.
const LEAST_HASH: u32 = 16;
/// How often a paused engine looks whether it may go on.
const PAUSE_CHECK: Duration = Duration::from_millis(100);

/// True while the engine works for the Game page, which goes first.
static PAUSED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Set while a run goes on; storing true asks it to stop.
    static STOP: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
    /// The run's latest progress.
    static LATEST: RefCell<Shown> = RefCell::new(Shown::default());
    /// The last run's result, until it is dismissed.
    static DONE: RefCell<Option<Done>> = const { RefCell::new(None) };
    /// Set while games are being queued, so a second press does nothing.
    static QUEUING: Cell<bool> = const { Cell::new(false) };
    /// What the list on screen was searched with, for "Review all".
    static LISTED: RefCell<Option<(String, GameFilter, SortBy)>> = const { RefCell::new(None) };
}

/// How far a run is, over all databases.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shown {
    database: &'static str,
    /// Games done, and all games of the run so far.
    done: u64,
    total: u64,
    /// 0 to 1, by positions.
    fraction: f32,
    time_left: Option<Duration>,
    in_hand: Vec<GameInHand>,
    saved: Option<i64>,
}

/// What a run did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Done {
    reviewed: usize,
    failed: usize,
    /// Some of the reviewed games are in My games, which Reports count.
    in_reports: bool,
    problem: Option<String>,
}

/// Stockfish, resting while the Game page needs the computer.
struct Resting {
    engine: Engine,
    stop: Arc<AtomicBool>,
}

impl Evaluator for Resting {
    fn evaluate(&mut self, fen: &str, limit: Limit) -> Result<Evaluation, EngineError> {
        while PAUSED.load(Ordering::Relaxed) && !self.stop.load(Ordering::Relaxed) {
            std::thread::sleep(PAUSE_CHECK);
        }
        self.engine.evaluate(fen, limit)
    }

    fn new_game(&mut self) -> Result<(), EngineError> {
        self.engine.new_game()
    }
}

pub fn connect(window: &MainWindow) {
    let weak = window.as_weak();
    window.on_review_ticked(move || with(&weak, review_ticked));
    let weak = window.as_weak();
    window.on_review_listed(move || with(&weak, review_listed));
    let weak = window.as_weak();
    window.on_many_stop(move || with(&weak, stop));
    let weak = window.as_weak();
    window.on_many_go_on(move || with(&weak, start));
    let weak = window.as_weak();
    window.on_many_forget(move || {
        with(&weak, |window| {
            change_queues(window, |db| db.clear_review_queue(), show_state);
        });
    });
    let weak = window.as_weak();
    window.on_many_retry(move || {
        with(&weak, |window| {
            change_queues(window, |db| db.retry_failed_reviews().map(drop), start);
        });
    });
    let weak = window.as_weak();
    window.on_many_dismiss(move || {
        with(&weak, |window| {
            DONE.with(|done| done.borrow_mut().take());
            show_state(window);
        });
    });
}

fn with(weak: &Weak<MainWindow>, act: impl FnOnce(&MainWindow)) {
    if let Some(window) = weak.upgrade() {
        act(&window);
    }
}

fn is_running() -> bool {
    STOP.with(|stop| stop.borrow().is_some())
}

/// Notes what the list on screen was searched with and shows how many of
/// its games could be reviewed.
pub fn listed(
    window: &MainWindow,
    name: &str,
    filter: GameFilter,
    sort: SortBy,
    (games, positions): (u64, u64),
) {
    LISTED.with(|listed| *listed.borrow_mut() = Some((name.to_owned(), filter, sort)));
    window.set_listed_to_review(if games == 0 {
        "".into()
    } else {
        count_text(Some(games)).into()
    });
    window.set_listed_review_time(estimate(positions).into());
}

/// Hides "Review all" until the new list has been counted.
pub fn listing(window: &MainWindow) {
    LISTED.with(|listed| listed.borrow_mut().take());
    window.set_listed_to_review("".into());
}

/// Counts the ticked games that could be reviewed.
pub fn ticks_changed(window: &MainWindow) {
    let (mut games, mut positions) = (0, 0);
    for row in window.get_games().iter().filter(|row| row.ticked) {
        let moves: u64 = row.moves.parse().unwrap_or(0);
        if !row.reviewed && row.queue != "waiting" && !row.queue.ends_with('%') && moves > 0 {
            games += 1;
            positions += 2 * moves + 1;
        }
    }
    window.set_ticked_to_review(games);
    window.set_ticked_review_time(estimate(positions).into());
}

fn review_ticked(window: &MainWindow) {
    if let Some((name, ids)) = crate::remove_games::ticked(window) {
        queue(window, name, move |db| db.queue_reviews(&ids));
    }
}

fn review_listed(window: &MainWindow) {
    if let Some((name, filter, sort)) = LISTED.with(|listed| listed.borrow().clone()) {
        queue(window, name, move |db| {
            db.queue_matching_reviews(&filter, sort)
        });
    }
}

/// Queues games on a worker thread, because an import can keep the database
/// busy, then starts reviewing.
fn queue(
    window: &MainWindow,
    name: String,
    add: impl FnOnce(&mut Database) -> Result<usize, DbError> + Send + 'static,
) {
    let Some(path) = databases::path_of(&name) else {
        return;
    };
    if QUEUING.with(|queuing| queuing.replace(true)) {
        return;
    }
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let added = Database::open_another(&path).and_then(|mut db| add(&mut db));
        let _ = weak.upgrade_in_event_loop(move |window| {
            QUEUING.with(|queuing| queuing.set(false));
            match added {
                Ok(_) => {
                    start(&window);
                    refresh_list(&window, &name);
                }
                Err(error) => report(&window, &error),
            }
        });
    });
}

/// Changes the queues of all databases on a worker thread, then goes on
/// with `next`.
fn change_queues(
    window: &MainWindow,
    change: impl Fn(&mut Database) -> Result<(), DbError> + Send + 'static,
    next: impl FnOnce(&MainWindow) + Send + 'static,
) {
    let paths = paths();
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let changed = paths
            .iter()
            .try_for_each(|(_, path)| change(&mut Database::open_another(path)?));
        let _ = weak.upgrade_in_event_loop(move |window| {
            match changed {
                Ok(()) => {
                    DONE.with(|done| done.borrow_mut().take());
                    next(&window);
                }
                Err(error) => report(&window, &error),
            }
            let name = window.get_list_source();
            refresh_list(&window, &name);
        });
    });
}

fn report(window: &MainWindow, error: &DbError) {
    if !is_running() {
        DONE.with(|done| {
            *done.borrow_mut() = Some(Done {
                problem: Some(format!("The list of games to review: {error}.")),
                ..Done::default()
            });
        });
    }
    show_state(window);
}

fn refresh_list(window: &MainWindow, name: &str) {
    if window.get_list_source() == name {
        crate::db_list::refresh(window);
    }
}

fn paths() -> Vec<(&'static str, PathBuf)> {
    DATABASES
        .into_iter()
        .filter_map(|name| Some((name, databases::path_of(name)?)))
        .collect()
}

/// What all queues hold together.
fn waiting() -> ReviewQueue {
    let mut all = ReviewQueue::default();
    for name in DATABASES {
        if let Some(Ok(queue)) = databases::with_database(name, |db| db.review_queue()) {
            all.waiting += queue.waiting;
            all.positions += queue.positions;
            all.failed += queue.failed;
        }
    }
    all
}

/// Reviews what is queued, unless that is happening already.
fn start(window: &MainWindow) {
    if is_running() {
        return;
    }
    let queue = waiting();
    let Some(engine) = crate::engine_setup::engine_path().filter(|_| queue.waiting > 0) else {
        show_state(window);
        return;
    };
    let stop = Arc::new(AtomicBool::new(false));
    STOP.with(|current| *current.borrow_mut() = Some(Arc::clone(&stop)));
    DONE.with(|done| done.borrow_mut().take());
    LATEST.with(|latest| {
        *latest.borrow_mut() = Shown {
            total: queue.waiting,
            ..Shown::default()
        };
    });
    show_state(window);

    let settings = Settings::load();
    let databases = paths();
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let mut done = Done::default();
        let start = || {
            let (engine, name) = queue_engine(&engine, hash_each(&settings))?;
            let stop = Arc::clone(&stop);
            Ok((Resting { engine, stop }, name))
        };
        let result = run(
            &databases,
            settings.threads as usize,
            &start,
            crate::review::limit(&settings),
            &mut done,
            &mut |shown| {
                let _ = weak.upgrade_in_event_loop(move |window| progressed(&window, shown));
                if stop.load(Ordering::Relaxed) {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        );
        done.problem = result
            .err()
            .map(|error| format!("Reviews stopped: {error}."));
        let stopped = stop.load(Ordering::Relaxed);
        let _ = weak.upgrade_in_event_loop(move |window| finished(&window, done, stopped));
    });
}

/// The engines share the memory from Settings.
fn hash_each(settings: &Settings) -> u32 {
    (settings.hash_mb / settings.threads.max(1)).max(LEAST_HASH)
}

/// Works through the queues of `databases` until they are empty or `show`
/// answers `Break`.
fn run<E: Evaluator>(
    databases: &[(&'static str, PathBuf)],
    engines: usize,
    start: &(impl Fn() -> Result<(E, String), EngineError> + Sync),
    limit: Limit,
    done: &mut Done,
    show: &mut impl FnMut(Shown) -> ControlFlow<()>,
) -> Result<(), QueueError> {
    let mut positions = 0;
    loop {
        let before = done.reviewed + done.failed;
        for (name, path) in databases {
            let mut db = Database::open_another(path)?;
            if db.review_queue()?.waiting == 0 {
                continue;
            }
            let mut others = ReviewQueue::default();
            for (_, path) in databases.iter().filter(|(other, _)| other != name) {
                let queue = Database::open_another(path)?.review_queue()?;
                others.waiting += queue.waiting;
                others.positions += queue.positions;
            }
            let (earlier, mut stopped) = (done.clone(), false);
            let mut latest = QueueProgress::default();
            let ended = review_queue(&mut db, engines, start, limit, |progress| {
                latest.clone_from(progress);
                let answer = show(shown(name, &earlier, positions, others, progress));
                stopped = answer.is_break();
                answer
            });
            // Also after an error: what was saved until then counts.
            done.reviewed += latest.reviewed;
            done.failed += latest.failed;
            done.in_reports |= *name == MY_GAMES && latest.reviewed > 0;
            positions += latest.positions;
            ended?;
            if stopped {
                return Ok(());
            }
        }
        if done.reviewed + done.failed == before {
            return Ok(());
        }
    }
}

fn shown(
    database: &'static str,
    earlier: &Done,
    earlier_positions: u64,
    others: ReviewQueue,
    progress: &QueueProgress,
) -> Shown {
    let done = (earlier.reviewed + earlier.failed + progress.reviewed + progress.failed) as u64;
    let left = progress.positions_left + others.positions;
    let finished = earlier_positions + progress.positions;
    // The other database goes at the same pace.
    let time_left = progress
        .time_left
        .filter(|_| progress.positions_left > 0)
        .map(|time| time.mul_f64(left as f64 / progress.positions_left as f64));
    Shown {
        database,
        done,
        total: done + progress.waiting + others.waiting,
        fraction: (finished as f64 / (finished + left).max(1) as f64) as f32,
        time_left,
        in_hand: progress.in_hand.clone(),
        saved: progress.saved,
    }
}

fn progressed(window: &MainWindow, shown: Shown) {
    let before = LATEST.with(|latest| latest.replace(shown.clone()));
    mark_rows(window, &before, &shown);
    if let Some(id) = shown.saved {
        let on_board = crate::review::source().is_some_and(|(name, game)| {
            name == shown.database && game == id && !crate::review::is_running()
        });
        if on_board {
            crate::review::open_stored(window, shown.database, id);
        }
    }
    show_state(window);
}

/// Shows on the listed games which are under review, done or failed,
/// without searching again: that would take away ticks and rows in use.
fn mark_rows(window: &MainWindow, before: &Shown, now: &Shown) {
    if !crate::remove_games::shows(window, now.database) {
        return;
    }
    let games = window.get_games();
    let selected = window.get_selected_game();
    let mut changed = false;
    for index in 0..games.row_count() {
        let Some(row) = games.row_data(index) else {
            continue;
        };
        let id = i64::from(row.number);
        let left = before.in_hand.iter().any(|game| game.id == id);
        let marked = match now.in_hand.iter().find(|game| game.id == id) {
            _ if now.saved == Some(id) => GameRow {
                reviewed: true,
                queue: "".into(),
                ..row.clone()
            },
            Some(game) => GameRow {
                queue: percent(game).into(),
                ..row.clone()
            },
            None if left && !row.reviewed => GameRow {
                queue: "failed".into(),
                ..row.clone()
            },
            None => continue,
        };
        if marked != row {
            changed |= marked.reviewed != row.reviewed;
            games.set_row_data(index, marked);
            if now.saved == Some(id) && row.number == selected {
                crate::preview::show_selected(window);
            }
        }
    }
    if changed {
        ticks_changed(window);
    }
}

fn percent(game: &GameInHand) -> String {
    format!("{}%", game.done * 100 / game.positions.max(1))
}

/// How a game's state in the queue is named in its row.
pub fn queue_name(state: Option<QueueState>) -> &'static str {
    match state {
        Some(QueueState::Waiting) => "waiting",
        Some(QueueState::Failed) => "failed",
        None => "",
    }
}

fn stop(window: &MainWindow) {
    STOP.with(|stop| {
        if let Some(stop) = stop.borrow().as_ref() {
            stop.store(true, Ordering::Relaxed);
        }
    });
    show_state(window);
}

fn finished(window: &MainWindow, done: Done, stopped: bool) {
    STOP.with(|stop| stop.borrow_mut().take());
    let clean = !stopped && done.problem.is_none();
    if !stopped {
        DONE.with(|last| *last.borrow_mut() = Some(done));
    }
    if clean && waiting().waiting > 0 {
        // Queued just as the run was ending.
        start(window);
        return;
    }
    show_state(window);
    if !clean || window.get_ticked_games() == 0 {
        let name = window.get_list_source();
        refresh_list(window, &name);
    }
    crate::reports::games_reviewed(window);
}

/// Rests or goes on: live analysis, a review or a playout on the Game page
/// has started or ended.
pub fn game_page_changed(window: &MainWindow) {
    let busy = crate::analysis::is_running()
        || crate::review::is_running()
        || crate::play_out::is_running();
    if PAUSED.swap(busy, Ordering::Relaxed) != busy && is_running() {
        show_state(window);
    }
}

/// Shows the running or last run, or the games still to review.
pub fn show_state(window: &MainWindow) {
    let stopping = STOP.with(|stop| {
        let stop = stop.borrow();
        stop.as_ref().map(|stop| stop.load(Ordering::Relaxed))
    });
    if let Some(stopping) = stopping {
        let paused = PAUSED.load(Ordering::Relaxed);
        LATEST.with(|latest| {
            let latest = latest.borrow();
            window.set_many_state(if stopping { "stopping" } else { "running" }.into());
            window.set_many_text(running_text(&latest, stopping, paused).into());
            window.set_many_chip(chip_text(&latest, paused).into());
            window.set_many_progress(latest.fraction);
        });
        window.set_many_problem(false);
        return;
    }
    let queue = waiting();
    let done = DONE.with(|done| done.borrow().clone());
    let state = match &done {
        _ if queue.waiting > 0 => "waiting",
        Some(_) => "done",
        None => "",
    };
    window.set_many_state(state.into());
    let text = if queue.waiting > 0 {
        waiting_text(&queue, done.as_ref())
    } else {
        done.as_ref().map(done_text).unwrap_or_default()
    };
    window.set_many_text(text.into());
    window.set_many_chip(
        if queue.waiting > 0 {
            format!("{} to review", games_text(queue.waiting))
        } else {
            String::new()
        }
        .into(),
    );
    let done = done.unwrap_or_default();
    window.set_many_problem(done.problem.is_some());
    window.set_many_can_retry(done.failed > 0 && queue.failed > 0);
    window.set_many_in_reports(done.in_reports);
}

fn running_text(shown: &Shown, stopping: bool, paused: bool) -> String {
    let (now, all) = (shown.done.min(shown.total), games_text(shown.total));
    if stopping {
        return "Stopping…".to_owned();
    }
    if paused {
        let now = count_text(Some(now));
        return format!("Paused while Stockfish works on the Game page · {now} of {all} done");
    }
    let now = count_text(Some((shown.done + 1).min(shown.total)));
    let time = shown.time_left.map_or_else(String::new, |time| {
        format!(" · about {} left", time_text(time))
    });
    format!("Reviewing {now} of {all}{time}")
}

fn chip_text(shown: &Shown, paused: bool) -> String {
    if paused {
        return "Reviews paused".to_owned();
    }
    let now = (shown.done + 1).min(shown.total);
    let count = |games| count_text(Some(games));
    format!("Reviewing {} of {}", count(now), count(shown.total))
}

fn waiting_text(queue: &ReviewQueue, done: Option<&Done>) -> String {
    let problem = done.and_then(|done| done.problem.as_ref());
    let problem = problem.map_or_else(String::new, |problem| format!("{problem} "));
    let time = estimate(queue.positions);
    format!(
        "{problem}{} still to review · {time}",
        games_text(queue.waiting)
    )
}

fn done_text(done: &Done) -> String {
    let mut parts: Vec<String> = done.problem.iter().cloned().collect();
    if done.reviewed > 0 {
        parts.push(format!("{} reviewed.", games_text(done.reviewed as u64)));
    }
    if done.failed > 0 {
        parts.push(format!(
            "{} could not be reviewed.",
            games_text(done.failed as u64)
        ));
    }
    if parts.is_empty() {
        parts.push("There was nothing left to review.".to_owned());
    }
    parts.join(" ")
}

fn games_text(games: u64) -> String {
    let noun = if games == 1 { "game" } else { "games" };
    format!("{} {noun}", count_text(Some(games)))
}

/// "up to 12 min": every position takes the review's full time.
fn estimate(positions: u64) -> String {
    let settings = Settings::load();
    let ms = positions.saturating_mul(u64::from(settings.review_ms));
    let time = Duration::from_millis(ms / u64::from(settings.threads.max(1)));
    format!("up to {}", time_text(time))
}

fn time_text(time: Duration) -> String {
    const HOUR: u64 = 60;
    let minutes = time.as_secs().div_ceil(60).max(1);
    let hours = minutes.div_ceil(HOUR);
    match minutes {
        0..=90 => format!("{minutes} min"),
        _ if hours <= 48 => format!("{hours} hours"),
        _ => format!("{} days", count_text(Some(hours.div_ceil(24)))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;

    impl Evaluator for Fake {
        fn evaluate(&mut self, _: &str, _: Limit) -> Result<Evaluation, EngineError> {
            Ok(Evaluation::default())
        }
    }

    fn fake() -> Result<(Fake, String), EngineError> {
        Ok((Fake, "Fake".to_owned()))
    }

    fn two_databases(dir: &std::path::Path) -> Vec<(&'static str, PathBuf)> {
        let games = ["1. e4 e5 *\n\n1. d4 d5 *\n", "1. c4 *\n"];
        let names = DATABASES.into_iter().zip(games);
        names
            .map(|(name, pgn)| {
                let path = dir.join(name);
                let mut db = Database::open(&path).unwrap();
                db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
                    .unwrap();
                db.queue_matching_reviews(&GameFilter::default(), SortBy::NEWEST)
                    .unwrap();
                (name, path)
            })
            .collect()
    }

    #[test]
    fn a_run_goes_through_both_databases_as_one() {
        let dir = tempfile::tempdir().unwrap();
        let databases = two_databases(dir.path());
        let mut done = Done::default();
        let mut seen = Vec::new();
        run(
            &databases,
            1,
            &fake,
            Limit::default(),
            &mut done,
            &mut |shown| {
                seen.push(shown);
                ControlFlow::Continue(())
            },
        )
        .unwrap();
        assert_eq!((done.reviewed, done.failed), (3, 0));
        assert!(done.in_reports);
        assert!(seen.iter().all(|shown| shown.total == 3), "{seen:?}");
        assert!(seen.is_sorted_by(|a, b| a.fraction <= b.fraction && a.done <= b.done));
        assert_eq!(seen.last().map(|shown| shown.fraction), Some(1.0));
    }

    #[test]
    fn a_stopped_run_leaves_the_other_database_alone() {
        let dir = tempfile::tempdir().unwrap();
        let databases = two_databases(dir.path());
        let mut done = Done::default();
        run(
            &databases,
            1,
            &fake,
            Limit::default(),
            &mut done,
            &mut |shown| {
                if shown.saved.is_some() {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        )
        .unwrap();
        assert_eq!(done.reviewed, 1);
        let left = |index: usize| {
            let db = Database::open(&databases[index].1).unwrap();
            db.review_queue().unwrap().waiting
        };
        assert_eq!((left(0), left(1)), (1, 1));
    }

    #[test]
    fn the_text_says_how_far_it_is() {
        let shown = Shown {
            done: 4,
            total: 1200,
            time_left: Some(Duration::from_secs(290)),
            ..Shown::default()
        };
        assert_eq!(
            running_text(&shown, false, false),
            "Reviewing 5 of 1,200 games · about 5 min left"
        );
        assert_eq!(
            running_text(&shown, false, true),
            "Paused while Stockfish works on the Game page · 4 of 1,200 games done"
        );
        assert_eq!(chip_text(&shown, false), "Reviewing 5 of 1,200");
        let done = Done {
            reviewed: 13,
            failed: 1,
            ..Done::default()
        };
        assert_eq!(
            done_text(&done),
            "13 games reviewed. 1 game could not be reviewed."
        );
    }

    #[test]
    fn times_are_rounded_up_to_something_readable() {
        let text = |seconds| time_text(Duration::from_secs(seconds));
        assert_eq!(text(0), "1 min");
        assert_eq!(text(61), "2 min");
        assert_eq!(text(90 * 60), "90 min");
        assert_eq!(text(91 * 60), "2 hours");
        assert_eq!(text(72 * 3600), "3 days");
    }

    #[test]
    fn the_engines_share_the_memory() {
        let mut settings = Settings {
            threads: 4,
            hash_mb: 256,
            ..Settings::default()
        };
        assert_eq!(hash_each(&settings), 64);
        settings.hash_mb = 16;
        assert_eq!(hash_each(&settings), 16);
    }
}

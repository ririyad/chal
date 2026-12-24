// SPDX-License-Identifier: GPL-3.0-or-later
//! Reviews the games in a database's review queue one after another, saving
//! each as it finishes.
//!
//! Several engines with one thread each review a game each: that gets
//! through a list of games about twice to three times as fast as one engine
//! with all the threads, at the same depth.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use chal_core::Game;
use chal_db::{Database, DbError, QueuedGame, StoredAnalysis};
use chal_engine::{Engine, EngineError, Limit};
use thiserror::Error;

use crate::{Evaluator, ReviewError, review_game, stored_review};

/// Games in a row on which the engine may fail before the run ends: then it
/// is the engine that is broken, not the games.
const FAILURES_IN_A_ROW: usize = 3;
/// Positions to review before guessing how long the rest takes.
const POSITIONS_BEFORE_ESTIMATE: u64 = 20;
/// The longest pause between two positions that counts as work. Anything
/// longer is the computer having slept.
const LONGEST_STEP: Duration = Duration::from_secs(30);

/// How long to wait for another connection's write before asking again
/// whether to stop.
const BUSY_WAIT: Duration = Duration::from_millis(500);

/// How far a run has got.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueProgress {
    /// Games reviewed and saved in this run.
    pub reviewed: usize,
    /// Games this run could not review.
    pub failed: usize,
    /// Games still in the queue, the ones under review included.
    pub waiting: u64,
    /// Positions reviewed in this run, and those left.
    pub positions: u64,
    pub positions_left: u64,
    /// Unknown at the beginning.
    pub time_left: Option<Duration>,
    /// The game whose review was saved just now.
    pub saved: Option<i64>,
    /// The games under review.
    pub in_hand: Vec<GameInHand>,
}

/// A game under review.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameInHand {
    pub id: i64,
    /// Positions reviewed so far, and in all.
    pub done: u64,
    pub positions: u64,
}

/// Why a run ended before the queue was empty, other than being stopped.
/// The games not reviewed yet stay in the queue.
#[derive(Debug, Error)]
pub enum QueueError {
    #[error(transparent)]
    Database(#[from] DbError),
    #[error(transparent)]
    Engine(#[from] EngineError),
}

/// Starts an engine for [`review_queue`], which runs several side by side.
/// Returns it with its name.
pub fn queue_engine(path: &Path, hash_mb: u32) -> Result<(Engine, String), EngineError> {
    let mut engine = Engine::start(path)?;
    engine.set_option("Threads", "1")?;
    engine.set_option("Hash", &hash_mb.to_string())?;
    // The second line tells when the move played was the only good one.
    engine.set_option("MultiPV", "2")?;
    let name = engine.name().to_owned();
    Ok((engine, name))
}

/// Reviews every game in the queue of `db`, `engines` at a time, also those
/// queued while it runs. `start` starts an engine and gives its name.
///
/// `progress` is called after every position; returning `Break` from it
/// stops the run, and the games under review go back to waiting. A game that
/// cannot be reviewed is noted in the queue and passed over.
///
/// Give the run its own connection: other threads can then use theirs.
pub fn review_queue<E: Evaluator>(
    db: &mut Database,
    engines: usize,
    start: impl Fn() -> Result<(E, String), EngineError> + Sync,
    limit: Limit,
    progress: impl FnMut(&QueueProgress) -> ControlFlow<()>,
) -> Result<QueueProgress, QueueError> {
    db.set_busy_wait(BUSY_WAIT)?;
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (events, inbox) = channel();
        let workers = (0..engines.max(1))
            .map(|worker| {
                let (jobs, todo) = channel();
                let events = events.clone();
                let (start, cancel) = (&start, &cancel);
                scope.spawn(move || work(worker, &todo, &events, start, limit, cancel));
                jobs
            })
            .collect();
        drop(events);
        let run = Run {
            db,
            workers,
            cancel: &cancel,
            report: progress,
            progress: QueueProgress::default(),
            last_place: 0,
            in_hand: BTreeMap::new(),
            queued_positions: 0,
            working: Duration::ZERO,
            last_step: Instant::now(),
            in_a_row: Vec::new(),
        };
        let result = run.run(&inbox);
        // Also after an error: the scope waits for the other workers.
        cancel.store(true, Ordering::Relaxed);
        result
    })
}

enum Event {
    Position { worker: usize },
    Finished { worker: usize, outcome: Outcome },
}

enum Outcome {
    Reviewed(Vec<StoredAnalysis>),
    Failed(EngineError),
    /// The engine does not even start.
    NoEngine(EngineError),
    Cancelled,
}

/// One worker's thread: reviews the games it is handed with its own engine.
fn work<E: Evaluator>(
    worker: usize,
    todo: &Receiver<Game>,
    events: &Sender<Event>,
    start: &impl Fn() -> Result<(E, String), EngineError>,
    limit: Limit,
    cancel: &AtomicBool,
) {
    let mut engine = None;
    while let Ok(game) = todo.recv() {
        let mut step = || {
            // Fails only when the run is over.
            let _ = events.send(Event::Position { worker });
            !cancel.load(Ordering::Relaxed)
        };
        let mut outcome = review(&mut engine, start, &game, limit, &mut step);
        if matches!(outcome, Outcome::Failed(_)) && !cancel.load(Ordering::Relaxed) {
            // Once more with a new engine, in case it was only a hiccup.
            outcome = review(&mut engine, start, &game, limit, &mut step);
        }
        if events.send(Event::Finished { worker, outcome }).is_err() {
            return;
        }
    }
}

fn review<E: Evaluator>(
    engine: &mut Option<(E, String)>,
    start: &impl Fn() -> Result<(E, String), EngineError>,
    game: &Game,
    limit: Limit,
    step: &mut impl FnMut() -> bool,
) -> Outcome {
    let (mut evaluator, name) = match engine.take() {
        Some(running) => running,
        None => match start() {
            Ok(started) => started,
            Err(error) => return Outcome::NoEngine(error),
        },
    };
    let review = evaluator
        .new_game()
        .map_err(ReviewError::from)
        .and_then(|()| review_game(&mut evaluator, game, limit, |_, _| step()));
    match review {
        Ok(review) => {
            let rows = stored_review(game, &review, &name);
            // Only an engine that worked is used again.
            *engine = Some((evaluator, name));
            Outcome::Reviewed(rows)
        }
        Err(ReviewError::Cancelled) => Outcome::Cancelled,
        Err(ReviewError::Engine(error)) => Outcome::Failed(error),
    }
}

/// The side of a run that hands out games and saves reviews. It is the only
/// one to use the database.
struct Run<'a, P> {
    db: &'a mut Database,
    workers: Vec<Sender<Game>>,
    cancel: &'a AtomicBool,
    report: P,
    progress: QueueProgress,
    last_place: i64,
    in_hand: BTreeMap<usize, (QueuedGame, GameInHand)>,
    /// Positions in the queued games, with those done in the games in hand.
    queued_positions: u64,
    /// Time spent, without the computer's sleep.
    working: Duration,
    last_step: Instant,
    /// The latest games if the engine failed on all of them.
    in_a_row: Vec<i64>,
}

impl<P: FnMut(&QueueProgress) -> ControlFlow<()>> Run<'_, P> {
    fn run(mut self, inbox: &Receiver<Event>) -> Result<QueueProgress, QueueError> {
        self.count()?;
        for worker in 0..self.workers.len() {
            self.hand_out(worker)?;
        }
        self.tell(None);
        while !self.in_hand.is_empty() {
            let Ok(event) = inbox.recv() else {
                break;
            };
            match event {
                Event::Position { worker } => {
                    self.count_step(worker);
                    self.tell(None);
                }
                Event::Finished { worker, outcome } => {
                    self.finished(worker, outcome)?;
                    // Games may have been queued since a worker ran out.
                    for worker in 0..self.workers.len() {
                        self.hand_out(worker)?;
                    }
                }
            }
        }
        Ok(self.progress)
    }

    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Gives `worker` the next game, if it is idle and there is one.
    fn hand_out(&mut self, worker: usize) -> Result<(), QueueError> {
        while !self.stopped() && !self.in_hand.contains_key(&worker) {
            let Some(queued) = self.db.next_queued_review(self.last_place)? else {
                return Ok(());
            };
            self.last_place = queued.place;
            let Some(game) = self.db.game(queued.game_id)? else {
                self.fail(queued, "The game could not be read.")?;
                continue;
            };
            let in_hand = GameInHand {
                id: queued.game_id,
                done: 0,
                positions: std::iter::successors(Some(Game::ROOT), |&id| game.next(id)).count()
                    as u64,
            };
            if self.workers[worker].send(game).is_ok() {
                self.in_hand.insert(worker, (queued, in_hand));
            }
        }
        Ok(())
    }

    fn finished(&mut self, worker: usize, outcome: Outcome) -> Result<(), QueueError> {
        let Some((queued, _)) = self.in_hand.remove(&worker) else {
            return Ok(());
        };
        let mut saved = None;
        match outcome {
            Outcome::Reviewed(rows) => {
                self.in_a_row.clear();
                let done = self.patiently(|db| db.finish_queued_review(queued, &rows))?;
                if done == Some(true) {
                    self.progress.reviewed += 1;
                    saved = Some(queued.game_id);
                }
            }
            Outcome::Failed(error) => {
                self.fail(queued, &error.to_string())?;
                self.in_a_row.push(queued.game_id);
                if self.in_a_row.len() >= FAILURES_IN_A_ROW {
                    // It was not the games' fault.
                    let games = std::mem::take(&mut self.in_a_row);
                    self.patiently(|db| db.queue_reviews(&games))?;
                    return Err(error.into());
                }
            }
            Outcome::NoEngine(error) => return Err(error.into()),
            Outcome::Cancelled => {}
        }
        self.count()?;
        self.tell(saved);
        Ok(())
    }

    fn fail(&mut self, queued: QueuedGame, problem: &str) -> Result<(), QueueError> {
        if self.patiently(|db| db.fail_queued_review(queued, problem))? == Some(true) {
            self.progress.failed += 1;
        }
        Ok(())
    }

    /// Writes to the database, waiting for as long as an import keeps it
    /// busy. `None` if the run was stopped while waiting.
    fn patiently<T>(
        &mut self,
        mut write: impl FnMut(&mut Database) -> chal_db::Result<T>,
    ) -> Result<Option<T>, QueueError> {
        loop {
            match write(self.db) {
                Err(error) if error.is_busy() => {
                    self.tell(None);
                    if self.stopped() {
                        return Ok(None);
                    }
                }
                result => return Ok(Some(result?)),
            }
        }
    }

    /// Reads how much is left; games can be queued or removed meanwhile.
    fn count(&mut self) -> Result<(), QueueError> {
        let queue = self.db.review_queue()?;
        self.progress.waiting = queue.waiting;
        self.queued_positions = queue.positions;
        Ok(())
    }

    fn count_step(&mut self, worker: usize) {
        self.progress.positions += 1;
        if let Some((_, game)) = self.in_hand.get_mut(&worker) {
            game.done += 1;
        }
        let now = Instant::now();
        self.working += (now - self.last_step).min(LONGEST_STEP);
        self.last_step = now;
    }

    /// Reports the progress and notes when the answer is to stop.
    fn tell(&mut self, saved: Option<i64>) {
        let progress = &mut self.progress;
        progress.in_hand = self.in_hand.values().map(|&(_, game)| game).collect();
        let in_hand: u64 = progress.in_hand.iter().map(|game| game.done).sum();
        progress.positions_left = self.queued_positions.saturating_sub(in_hand);
        progress.time_left = time_left(self.working, progress.positions, progress.positions_left);
        progress.saved = saved;
        if (self.report)(progress).is_break() {
            self.cancel.store(true, Ordering::Relaxed);
        }
        self.progress.saved = None;
    }
}

fn time_left(working: Duration, done: u64, left: u64) -> Option<Duration> {
    (done >= POSITIONS_BEFORE_ESTIMATE)
        .then(|| Duration::from_secs_f64(working.as_secs_f64() / done as f64 * left as f64))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    use chal_db::{GameFilter, SortBy};
    use chal_engine::Score;

    use super::*;
    use crate::{Evaluation, review_from_stored};

    /// Counts its searches and fails on positions whose FEN contains `bad`.
    struct Fake<'a> {
        searches: &'a AtomicUsize,
        bad: &'a str,
    }

    impl Evaluator for Fake<'_> {
        fn evaluate(&mut self, fen: &str, _limit: Limit) -> Result<Evaluation, EngineError> {
            self.searches.fetch_add(1, Ordering::Relaxed);
            if !self.bad.is_empty() && fen.contains(self.bad) {
                return Err(EngineError::Exited);
            }
            Ok(Evaluation {
                score: Some(Score::Centipawns(20)),
                depth: Some(18),
                ..Evaluation::default()
            })
        }
    }

    /// The board after 1. h4, which only the game "Bad" reaches.
    const AFTER_H4: &str = "/7P/8/PPPPPPP1/";

    fn database(games: &[(&str, &str)]) -> Database {
        let mut db = Database::open_in_memory().unwrap();
        for (white, moves) in games {
            let pgn = format!("[White \"{white}\"]\n\n{moves} *\n");
            db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
                .unwrap();
        }
        let oldest = SortBy {
            descending: false,
            ..SortBy::NEWEST
        };
        db.queue_matching_reviews(&GameFilter::default(), oldest)
            .unwrap();
        db
    }

    const THREE: [(&str, &str); 3] = [
        ("A", "1. e4 e5"),
        ("Bad", "1. h4 h5"),
        ("C", "1. d4 d5 2. c4"),
    ];

    fn run(
        db: &mut Database,
        engines: usize,
        bad: &str,
        progress: impl FnMut(&QueueProgress) -> ControlFlow<()>,
    ) -> Result<QueueProgress, QueueError> {
        let searches = AtomicUsize::new(0);
        let start = || {
            let fake = Fake {
                searches: &searches,
                bad,
            };
            Ok((fake, "Fake 1".to_owned()))
        };
        review_queue(db, engines, start, Limit::default(), progress)
    }

    fn reviewed(db: &Database) -> Vec<String> {
        let (games, _) = db
            .find_games(&GameFilter::default(), SortBy::NEWEST, 100)
            .unwrap();
        let mut names: Vec<String> = games
            .into_iter()
            .filter(|game| game.reviewed)
            .map(|game| game.white)
            .collect();
        names.sort();
        names
    }

    #[test]
    fn every_queued_game_is_reviewed_and_saved() {
        for engines in [1, 2, 5] {
            let mut db = database(&THREE);
            let mut saved = Vec::new();
            let mut left = Vec::new();
            let end = run(&mut db, engines, "", |progress| {
                saved.extend(progress.saved);
                left.push(progress.positions_left);
                assert!(progress.in_hand.len() <= engines);
                assert!(progress.in_hand.iter().all(|g| g.done <= g.positions));
                ControlFlow::Continue(())
            })
            .unwrap();
            assert_eq!((end.reviewed, end.failed, end.waiting), (3, 0, 0));
            assert_eq!(end.positions, 10);
            assert_eq!(saved.len(), 3);
            assert_eq!((left[0], left.last()), (10, Some(&0)));
            assert!(end.in_hand.is_empty());
            assert!(left.is_sorted_by(|a, b| a >= b), "{left:?}");
            for id in saved {
                let game = db.game(id).unwrap().unwrap();
                let rows = db.load_analyses(id).unwrap();
                assert_eq!(rows[0].engine_id, "Fake 1");
                assert!(review_from_stored(&game, &rows).is_some());
            }
        }
    }

    #[test]
    fn one_failed_game_does_not_end_the_run() {
        let mut db = database(&THREE);
        let end = run(&mut db, 1, AFTER_H4, |_| ControlFlow::Continue(())).unwrap();
        assert_eq!((end.reviewed, end.failed, end.waiting), (2, 1, 0));
        assert_eq!(reviewed(&db), ["A", "C"]);
        assert_eq!(db.review_queue().unwrap().failed, 1);
    }

    #[test]
    fn a_broken_engine_ends_the_run_and_the_games_go_on_waiting() {
        let mut db = database(&THREE);
        let result = run(&mut db, 1, "/", |_| ControlFlow::Continue(()));
        assert!(matches!(result, Err(QueueError::Engine(_))), "{result:?}");
        let queue = db.review_queue().unwrap();
        assert_eq!((queue.waiting, queue.failed), (3, 0));
    }

    #[test]
    fn an_engine_that_does_not_start_ends_the_run() {
        let mut db = database(&THREE);
        let start = || Err::<(Fake, String), _>(EngineError::Timeout("uci"));
        let result = review_queue(&mut db, 2, start, Limit::default(), |_| {
            ControlFlow::Continue(())
        });
        assert!(matches!(result, Err(QueueError::Engine(_))), "{result:?}");
        assert_eq!(db.review_queue().unwrap().waiting, 3);
    }

    #[test]
    fn an_engine_that_stops_once_is_started_again() {
        /// Works for as many searches as it is given.
        struct Tired(usize);
        impl Evaluator for Tired {
            fn evaluate(&mut self, _: &str, _: Limit) -> Result<Evaluation, EngineError> {
                self.0 = self.0.checked_sub(1).ok_or(EngineError::Exited)?;
                Ok(Evaluation::default())
            }
        }
        let mut db = database(&THREE);
        let starts = Mutex::new([4].into_iter());
        let start = || {
            let searches = starts.lock().unwrap().next().unwrap_or(100);
            Ok((Tired(searches), String::new()))
        };
        let end = review_queue(&mut db, 1, start, Limit::default(), |_| {
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!((end.reviewed, end.failed), (3, 0));
    }

    #[test]
    fn a_stopped_run_goes_on_where_it_was() {
        let mut db = database(&THREE);
        let end = run(&mut db, 1, "", |progress| {
            if progress.reviewed == 1 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap();
        assert_eq!((end.reviewed, end.waiting), (1, 2));
        assert_eq!(reviewed(&db), ["A"]);

        let end = run(&mut db, 1, "", |_| ControlFlow::Continue(())).unwrap();
        assert_eq!((end.reviewed, end.waiting, end.positions), (2, 0, 7));
        assert_eq!(reviewed(&db), ["A", "Bad", "C"]);
    }

    #[test]
    fn games_queued_or_removed_during_a_run_are_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.chal.sqlite");
        let mut db = Database::open(&path).unwrap();
        let pgn = "[White \"A\"]\n\n1. e4 e5 *\n\n[White \"B\"]\n\n1. d4 d5 *\n\n\
                   [White \"C\"]\n\n1. c4 c5 *\n";
        db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        let mut other = Database::open_another(&path).unwrap();
        db.queue_reviews(&[1, 2]).unwrap();
        let end = run(&mut db, 1, "", |progress| {
            if progress.positions == 1 && progress.saved.is_none() {
                other.remove_games(&[1]).unwrap();
                other.queue_reviews(&[3]).unwrap();
            }
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!((end.reviewed, end.waiting), (2, 0));
        assert_eq!(reviewed(&db), ["B", "C"]);
    }

    #[test]
    fn a_review_waits_for_a_busy_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.chal.sqlite");
        let mut db = Database::open(&path).unwrap();
        db.import_pgn("1. e4 e5 *\n".as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        db.queue_reviews(&[1]).unwrap();
        std::thread::scope(|scope| {
            let (locked, ready) = channel();
            scope.spawn(move || {
                let other = rusqlite::Connection::open(&path).unwrap();
                other.execute_batch("BEGIN IMMEDIATE").unwrap();
                locked.send(()).unwrap();
                std::thread::sleep(BUSY_WAIT * 3 / 2);
                other.execute_batch("COMMIT").unwrap();
            });
            ready.recv().unwrap();
            let end = run(&mut db, 1, "", |_| ControlFlow::Continue(())).unwrap();
            assert_eq!((end.reviewed, end.failed), (1, 0));
        });
    }

    #[test]
    fn the_time_left_follows_the_pace_so_far() {
        let minute = Duration::from_secs(60);
        assert_eq!(time_left(minute, 5, 100), None);
        assert_eq!(time_left(minute, 60, 120), Some(2 * minute));
        assert_eq!(time_left(minute, 60, 0), Some(Duration::ZERO));
    }
}

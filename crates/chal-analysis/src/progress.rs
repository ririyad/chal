// SPDX-License-Identifier: GPL-3.0-or-later
//! Progress over time: whether a player is getting better, by comparing
//! their last months with the months before, for one speed at a time.
//!
//! Games differ a lot from one to the next, so a change only counts when it
//! is larger than that spread explains (see [`Verdict`]).

use chal_core::{Color, Game};
use chal_db::{Database, DbError, GameFilter, GameListing, GameSite, SortBy, Speed};

use crate::style::side_of;
use crate::{
    Classification, GameReview, MistakeFacts, Phase, judge_moves, mistake_facts, review_from_stored,
};

/// How many months the chart covers: twice the longest period.
pub const CHART_MONTHS: usize = 12;

/// Fewer games than this in either period are too few to compare.
pub const MIN_GAMES: usize = 20;

/// A change counts when it is more than this many standard errors, which
/// luck alone reaches about one time in twenty.
const CLEAR_ERRORS: f64 = 2.0;

/// Ratings follow the games before them, so their spread says nothing about
/// luck; a change counts from this many points.
const CLEAR_RATING: f64 = 50.0;

/// A phase is the weakest when its accuracy is this far below the others.
const CLEAR_PHASE: f64 = 2.0;

/// With fewer games the spread itself is a guess, so none is given.
const MIN_FOR_SPREAD: usize = 5;

/// A calendar month, counted from year 0 so that months can be subtracted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Month(i32);

impl Month {
    /// From a PGN date; `None` when its year or month is unknown.
    pub fn of_date(date: &str) -> Option<Month> {
        let mut parts = date.split('.');
        let year: i32 = parts.next()?.parse().ok()?;
        let month: i32 = parts.next()?.parse().ok()?;
        (year > 0 && (1..=12).contains(&month)).then_some(Month(year * 12 + month - 1))
    }

    pub fn year(self) -> i32 {
        self.0.div_euclid(12)
    }

    /// "Jan" to "Dec".
    pub fn name(self) -> &'static str {
        const NAMES: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        usize::try_from(self.0.rem_euclid(12)).map_or("", |month| NAMES[month])
    }

    fn earlier(self, months: usize) -> Month {
        Month(self.0 - i32::try_from(months).unwrap_or(i32::MAX / 2))
    }
}

/// What went wrong in a mistake or blunder; one move can have several.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Hanging,
    Allowed,
    Missed,
    Other,
}

impl ErrorKind {
    pub const ALL: [ErrorKind; 4] = [
        ErrorKind::Hanging,
        ErrorKind::Allowed,
        ErrorKind::Missed,
        ErrorKind::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ErrorKind::Hanging => "Left a piece hanging",
            ErrorKind::Allowed => "Allowed a tactic or mate",
            ErrorKind::Missed => "Missed a tactic or mate",
            ErrorKind::Other => "No simple tactic",
        }
    }

    fn applies(self, facts: &MistakeFacts) -> bool {
        let tactic = |line: &Option<(String, crate::MoveFacts)>| {
            line.as_ref().is_some_and(|(_, f)| !f.tactics.is_empty())
        };
        match self {
            ErrorKind::Hanging => facts.played_hangs,
            ErrorKind::Allowed => facts.opponent_mate.is_some() || tactic(&facts.refutation),
            ErrorKind::Missed => facts.missed_mate.is_some() || tactic(&facts.best),
            ErrorKind::Other => !ErrorKind::ALL[..3].iter().any(|kind| kind.applies(facts)),
        }
    }
}

/// A reviewed game from the player's side.
#[derive(Clone, Debug, Default, PartialEq)]
struct ReviewedGame {
    moves: usize,
    /// Mistakes and blunders.
    serious: usize,
    blunders: usize,
    /// Sum and count of the move accuracies in each phase.
    phases: [(f64, usize); 3],
    /// The serious errors by [`ErrorKind`].
    kinds: [usize; 4],
}

impl ReviewedGame {
    fn new(game: &Game, review: &GameReview, side: Color) -> Option<ReviewedGame> {
        let mut read = ReviewedGame::default();
        for judgement in judge_moves(game, review).iter().filter(|j| j.mover == side) {
            read.moves += 1;
            if let Some(before) = game.node(judgement.node).parent {
                let phase = Phase::of(&game.node(before).position) as usize;
                read.phases[phase].0 += judgement.accuracy;
                read.phases[phase].1 += 1;
            }
            if !matches!(
                judgement.classification,
                Classification::Mistake | Classification::Blunder
            ) {
                continue;
            }
            read.serious += 1;
            read.blunders += usize::from(judgement.classification == Classification::Blunder);
            if let Some(facts) = mistake_facts(game, review, judgement) {
                for (count, kind) in read.kinds.iter_mut().zip(ErrorKind::ALL) {
                    *count += usize::from(kind.applies(&facts));
                }
            }
        }
        (read.moves > 0).then_some(read)
    }

    fn accuracy(&self) -> f64 {
        self.phases.iter().map(|(sum, _)| sum).sum::<f64>() / count(self.moves)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PlayedGame {
    month: Month,
    site: Option<GameSite>,
    rating: Option<u32>,
    review: Option<ReviewedGame>,
}

/// One speed's games in the months the chart covers.
#[derive(Clone, Debug, PartialEq)]
struct SpeedGames {
    /// `None` for games that do not say their time control.
    speed: Option<Speed>,
    /// The month of the newest game, where the last period ends.
    last: Month,
    games: Vec<PlayedGame>,
}

/// A player's games, read once so that every speed and period can be
/// compared without the database.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgressGames {
    speeds: Vec<SpeedGames>,
    /// Games left out because their month is unknown.
    pub undated: usize,
}

/// Reads the games of the player `filter` picks; `None` without a player.
pub fn progress_games(
    db: &Database,
    filter: &GameFilter,
) -> Result<Option<ProgressGames>, DbError> {
    if !filter.has_player() {
        return Ok(None);
    }
    let (listings, _) = db.find_games(filter, SortBy::NEWEST, usize::MAX)?;
    let mut read = ProgressGames::default();
    let mut dated = Vec::new();
    for listing in &listings {
        match Month::of_date(&listing.date) {
            Some(month) => dated.push((month, listing)),
            None => read.undated += 1,
        }
    }
    let speeds = Speed::ALL.into_iter().map(Some).chain([None]);
    for speed in speeds {
        let played = || {
            dated
                .iter()
                .filter(move |(_, g)| Speed::from_time_control(&g.time_control) == speed)
        };
        let Some(last) = played().map(|(month, _)| *month).max() else {
            continue;
        };
        let mut games = Vec::new();
        for &(month, listing) in played().filter(|(month, _)| *month > last.earlier(CHART_MONTHS)) {
            if let Some(side) = side_of(listing, filter) {
                games.push(PlayedGame {
                    month,
                    site: listing.played_on,
                    rating: match side {
                        Color::White => listing.white_elo,
                        Color::Black => listing.black_elo,
                    },
                    review: reviewed(db, listing, side)?,
                });
            }
        }
        read.speeds.push(SpeedGames { speed, last, games });
    }
    Ok(Some(read))
}

fn reviewed(
    db: &Database,
    listing: &GameListing,
    side: Color,
) -> Result<Option<ReviewedGame>, DbError> {
    if !listing.reviewed {
        return Ok(None);
    }
    let Some(game) = db.game(listing.id)? else {
        return Ok(None);
    };
    let rows = db.load_analyses(listing.id)?;
    Ok(review_from_stored(&game, &rows).and_then(|review| ReviewedGame::new(&game, &review, side)))
}

/// A number that is compared between the periods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    /// Mistakes and blunders per 100 of the player's moves.
    SeriousErrors,
    /// The mean of the games' accuracies.
    Accuracy,
    /// The share of games without a blunder, 0 to 100.
    BlunderFree,
    /// The mean rating on one site, because sites' ratings differ.
    Rating(Option<GameSite>),
}

impl Measure {
    /// Whether only reviewed games count.
    pub fn needs_review(self) -> bool {
        !matches!(self, Measure::Rating(_))
    }

    pub fn higher_is_better(self) -> bool {
        self != Measure::SeriousErrors
    }

    fn estimate(self, games: &[&PlayedGame]) -> Option<Estimate> {
        let reviews = || games.iter().filter_map(|game| game.review.as_ref());
        match self {
            Measure::SeriousErrors => {
                errors_per_100(&reviews().map(|r| (r.serious, r.moves)).collect::<Vec<_>>())
            }
            Measure::Accuracy => mean(&reviews().map(ReviewedGame::accuracy).collect::<Vec<_>>()),
            Measure::BlunderFree => share(&reviews().map(|r| r.blunders == 0).collect::<Vec<_>>()),
            Measure::Rating(site) => {
                let ratings: Vec<f64> = games
                    .iter()
                    .filter(|game| game.site == site)
                    .filter_map(|game| game.rating.map(f64::from))
                    .collect();
                mean(&ratings).map(|estimate| Estimate {
                    error: None,
                    ..estimate
                })
            }
        }
    }

    fn verdict(self, now: Option<Estimate>, before: Option<Estimate>) -> Verdict {
        let (Some(now), Some(before)) = (now, before) else {
            return Verdict::TooFewGames;
        };
        if now.games < MIN_GAMES || before.games < MIN_GAMES {
            return Verdict::TooFewGames;
        }
        let change = now.value - before.value;
        let clear = match (now.error, before.error) {
            (Some(a), Some(b)) => change.abs() > CLEAR_ERRORS * a.hypot(b),
            _ => change.abs() >= CLEAR_RATING,
        };
        if !clear {
            Verdict::NoClearChange
        } else if (change > 0.0) == self.higher_is_better() {
            Verdict::Better
        } else {
            Verdict::Worse
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Better,
    Worse,
    NoClearChange,
    TooFewGames,
}

/// A measure over some games.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    pub value: f64,
    /// The standard error; `None` for ratings and for very few games.
    error: Option<f64>,
    pub games: usize,
}

impl Estimate {
    /// Where the value would probably lie without the games' luck.
    pub fn range(&self) -> Option<(f64, f64)> {
        self.error.map(|error| {
            let spread = CLEAR_ERRORS * error;
            (self.value - spread, self.value + spread)
        })
    }
}

fn count(n: usize) -> f64 {
    n as f64
}

fn mean(values: &[f64]) -> Option<Estimate> {
    let n = count(values.len());
    let value = values.iter().sum::<f64>() / n;
    let squares: f64 = values.iter().map(|v| (v - value).powi(2)).sum();
    (!values.is_empty()).then(|| Estimate {
        value,
        error: enough(values.len()).then(|| (squares / (n - 1.0) / n).sqrt()),
        games: values.len(),
    })
}

/// Errors and moves of each game: all errors by all moves, with the error
/// of a ratio, since long games count for more.
fn errors_per_100(games: &[(usize, usize)]) -> Option<Estimate> {
    let moves = count(games.iter().map(|(_, moves)| moves).sum());
    let errors = count(games.iter().map(|(errors, _)| errors).sum());
    let rate = errors / moves;
    let n = count(games.len());
    let squares: f64 = games
        .iter()
        .map(|&(errors, moves)| (count(errors) - rate * count(moves)).powi(2))
        .sum();
    (moves > 0.0).then(|| Estimate {
        value: 100.0 * rate,
        error: enough(games.len()).then(|| 100.0 * (squares * n / (n - 1.0)).sqrt() / moves),
        games: games.len(),
    })
}

/// Two games of each kind are added for the error (Agresti and Coull), or
/// it would be zero when every game is alike.
fn share(games: &[bool]) -> Option<Estimate> {
    let n = count(games.len());
    let yes = count(games.iter().filter(|&&yes| yes).count());
    let p = (yes + 2.0) / (n + 4.0);
    (!games.is_empty()).then(|| Estimate {
        value: 100.0 * yes / n,
        error: enough(games.len()).then(|| 100.0 * (p * (1.0 - p) / (n + 4.0)).sqrt()),
        games: games.len(),
    })
}

fn enough(games: usize) -> bool {
    games >= MIN_FOR_SPREAD
}

/// Months that are compared, both ends included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub first: Month,
    pub last: Month,
    pub games: usize,
    pub reviewed: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NowAndBefore {
    pub now: Option<f64>,
    pub before: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeasureReport {
    pub measure: Measure,
    pub now: Option<Estimate>,
    pub before: Option<Estimate>,
    pub verdict: Verdict,
    /// Each of the [`CHART_MONTHS`] months, oldest first.
    pub months: Vec<(Month, Option<Estimate>)>,
}

/// One speed's last months against the months before.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgressReport {
    pub now: Period,
    pub before: Period,
    /// The serious errors first and the ratings, one per site, last.
    pub measures: Vec<MeasureReport>,
    /// Mean move accuracy in each phase.
    pub phases: [(Phase, NowAndBefore); 3],
    /// Serious errors of each kind per 100 moves.
    pub kinds: [(ErrorKind, NowAndBefore); 4],
}

impl ProgressReport {
    /// The phase whose accuracy is clearly the lowest now, when enough
    /// games say so.
    pub fn weakest_phase(&self) -> Option<Phase> {
        if self.now.reviewed < MIN_GAMES {
            return None;
        }
        let mut phases: Vec<(Phase, f64)> = self
            .phases
            .iter()
            .filter_map(|(phase, accuracy)| Some((*phase, accuracy.now?)))
            .collect();
        phases.sort_by(|a, b| a.1.total_cmp(&b.1));
        match phases[..] {
            [(weakest, lowest), (_, next), ..] if next - lowest >= CLEAR_PHASE => Some(weakest),
            _ => None,
        }
    }
}

impl ProgressGames {
    /// The speeds with games, fastest first, and how many games each has in
    /// the months of its chart.
    pub fn speeds(&self) -> Vec<(Option<Speed>, usize)> {
        self.speeds
            .iter()
            .map(|speed| (speed.speed, speed.games.len()))
            .collect()
    }

    /// Compares the `months` up to the newest game of that speed with as
    /// many before; `None` without games of that speed.
    pub fn report(&self, speed: Option<Speed>, months: usize) -> Option<ProgressReport> {
        let SpeedGames { last, games, .. } = self.speeds.iter().find(|s| s.speed == speed)?;
        let between = |first: Month, last: Month| -> Vec<&PlayedGame> {
            games
                .iter()
                .filter(|game| (first..=last).contains(&game.month))
                .collect()
        };
        let period = |last: Month| {
            let first = last.earlier(months.saturating_sub(1));
            let games = between(first, last);
            let period = Period {
                first,
                last,
                games: games.len(),
                reviewed: games.iter().filter(|game| game.review.is_some()).count(),
            };
            (period, games)
        };
        let (now, now_games) = period(*last);
        let (before, before_games) = period(last.earlier(months));

        let mut measures = vec![
            Measure::SeriousErrors,
            Measure::Accuracy,
            Measure::BlunderFree,
        ];
        let mut sites: Vec<Option<GameSite>> = games
            .iter()
            .filter(|game| game.rating.is_some())
            .map(|game| game.site)
            .collect();
        // The sites before games played elsewhere.
        sites.sort_by_key(|site| (site.is_none(), *site));
        sites.dedup();
        measures.extend(sites.into_iter().map(Measure::Rating));

        let measures = measures.into_iter().map(|measure| {
            let (now, before) = (
                measure.estimate(&now_games),
                measure.estimate(&before_games),
            );
            let months = (0..CHART_MONTHS).rev().map(|ago| {
                let month = last.earlier(ago);
                (month, measure.estimate(&between(month, month)))
            });
            MeasureReport {
                measure,
                now,
                before,
                verdict: measure.verdict(now, before),
                months: months.collect(),
            }
        });
        let both = |read: &dyn Fn(&[&PlayedGame]) -> Option<f64>| NowAndBefore {
            now: read(&now_games),
            before: read(&before_games),
        };
        Some(ProgressReport {
            now,
            before,
            measures: measures.collect(),
            phases: Phase::ALL.map(|phase| (phase, both(&|games| phase_accuracy(games, phase)))),
            kinds: ErrorKind::ALL.map(|kind| (kind, both(&|games| kind_rate(games, kind)))),
        })
    }
}

fn phase_accuracy(games: &[&PlayedGame], phase: Phase) -> Option<f64> {
    let (sum, moves) = games
        .iter()
        .filter_map(|game| game.review.as_ref())
        .map(|review| review.phases[phase as usize])
        .fold((0.0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    (moves > 0).then(|| sum / count(moves))
}

fn kind_rate(games: &[&PlayedGame], kind: ErrorKind) -> Option<f64> {
    let games: Vec<(usize, usize)> = games
        .iter()
        .filter_map(|game| game.review.as_ref())
        .map(|review| (review.kinds[kind as usize], review.moves))
        .collect();
    errors_per_100(&games).map(|estimate| estimate.value)
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use chal_core::{Eval, NodeId};

    use super::*;
    use crate::{PositionReview, stored_review};

    const DEC: Month = Month(2026 * 12 + 11);

    /// A 40-move game `ago` months before December 2026.
    fn played(ago: usize, serious: usize, blunders: usize, rating: u32) -> PlayedGame {
        PlayedGame {
            month: DEC.earlier(ago),
            site: Some(GameSite::Lichess),
            rating: Some(rating),
            review: Some(ReviewedGame {
                moves: 40,
                serious,
                blunders,
                phases: [(900.0, 10), (1600.0, 20), (700.0, 10)],
                kinds: [serious, 0, 0, 0],
            }),
        }
    }

    fn rapid(games: Vec<PlayedGame>) -> ProgressGames {
        ProgressGames {
            speeds: vec![SpeedGames {
                speed: Some(Speed::Rapid),
                last: DEC,
                games,
            }],
            undated: 0,
        }
    }

    /// `n` games in each month, with 1 or 2 errors now and more before.
    fn improving(n: usize, more: usize) -> ProgressReport {
        let games = (0..2 * n).map(|i| {
            let ago = i / n;
            let errors = 1 + i % 2 + ago * more;
            played(ago, errors, errors / 3, 1600 - 50 * u32::from(ago == 1))
        });
        rapid(games.collect())
            .report(Some(Speed::Rapid), 1)
            .unwrap()
    }

    fn verdicts(report: &ProgressReport) -> Vec<Verdict> {
        report.measures.iter().map(|m| m.verdict).collect()
    }

    #[test]
    fn reads_months_from_dates() {
        let month = Month::of_date("2026.01.31").unwrap();
        assert_eq!((month.name(), month.year()), ("Jan", 2026));
        let before = month.earlier(1);
        assert_eq!((before.name(), before.year()), ("Dec", 2025));
        assert_eq!(Month::of_date("2026.??.??"), None);
        assert_eq!(Month::of_date("2026.13.01"), None);
        assert_eq!(Month::of_date("2026"), None);
        assert_eq!(Month::of_date(""), None);
    }

    #[test]
    fn a_large_change_is_better_and_the_other_way_worse() {
        use Verdict::{Better, NoClearChange};
        let report = improving(20, 2);
        let errors = &report.measures[0];
        assert_eq!(errors.measure, Measure::SeriousErrors);
        assert!((errors.now.unwrap().value - 3.75).abs() < 1e-9);
        assert!((errors.before.unwrap().value - 8.75).abs() < 1e-9);
        // The accuracies are all the same here.
        assert_eq!(verdicts(&report), [Better, NoClearChange, Better, Better]);
        let reversed = Measure::SeriousErrors.verdict(errors.before, errors.now);
        assert_eq!(reversed, Verdict::Worse);
    }

    #[test]
    fn needs_twenty_games_in_both_periods() {
        assert!(
            verdicts(&improving(19, 2))
                .iter()
                .all(|&v| v == Verdict::TooFewGames)
        );
        assert_eq!(improving(19, 2).weakest_phase(), None);
        let mut enough = improving(20, 2);
        assert_eq!(enough.weakest_phase(), Some(Phase::Endgame));
        enough.phases[1].1.now = Some(71.0);
        assert_eq!(enough.weakest_phase(), None, "as good as the middlegame");
        let nothing = rapid(vec![played(0, 1, 0, 1500)]);
        let report = nothing.report(Some(Speed::Rapid), 6).unwrap();
        assert_eq!(report.measures[0].before, None);
        assert_eq!(report.measures[0].verdict, Verdict::TooFewGames);
    }

    #[test]
    fn a_change_within_the_usual_spread_is_not_clear() {
        // From 0 or 8 errors a game to 0 or 7.
        let games = (0..40).map(|i| played(i / 20, (i % 2) * (7 + i / 20), 0, 1500 + 49));
        let report = rapid(games.collect())
            .report(Some(Speed::Rapid), 1)
            .unwrap();
        assert_eq!(report.measures[0].verdict, Verdict::NoClearChange);
    }

    #[test]
    fn errors_are_the_usual_formulas() {
        let mean = mean(&[1.0, 2.0, 3.0, 4.0, 5.0]).unwrap();
        assert!((mean.value - 3.0).abs() < 1e-9);
        assert!((mean.error.unwrap() - 0.5_f64.sqrt()).abs() < 1e-9);
        // With games of one length, a ratio is a plain mean.
        let games = [(1, 100), (2, 100), (3, 100), (4, 100), (5, 100)];
        let rate = errors_per_100(&games).unwrap();
        assert!((rate.value - 3.0).abs() < 1e-9);
        assert!((rate.error.unwrap() - 0.5_f64.sqrt()).abs() < 1e-9);
        let all = share(&[true; 20]).unwrap();
        assert!((all.value - 100.0).abs() < 1e-9);
        assert!(all.error.unwrap() > 0.0, "20 games do not prove 100%");
        assert_eq!(share(&[true; 4]).unwrap().range(), None);
        assert_eq!(super::mean(&[]), None);
    }

    #[test]
    fn sites_keep_their_own_ratings() {
        let mut games: Vec<PlayedGame> = (0..40).map(|i| played(i / 20, 1, 0, 1700)).collect();
        for game in games.iter_mut().skip(1).step_by(2) {
            game.site = Some(GameSite::ChessCom);
            game.rating = Some(1500);
        }
        let report = rapid(games).report(Some(Speed::Rapid), 1).unwrap();
        let ratings: Vec<(Measure, f64)> = report.measures[3..]
            .iter()
            .map(|m| (m.measure, m.now.unwrap().value))
            .collect();
        assert_eq!(
            ratings,
            [
                (Measure::Rating(Some(GameSite::Lichess)), 1700.0),
                (Measure::Rating(Some(GameSite::ChessCom)), 1500.0),
            ]
        );
    }

    #[test]
    fn periods_and_months_follow_each_other() {
        let games = rapid(vec![played(0, 1, 0, 1500), played(5, 2, 1, 1500)]);
        let report = games.report(Some(Speed::Rapid), 3).unwrap();
        let names = |p: Period| (p.first.name(), p.last.name(), p.games);
        assert_eq!(names(report.now), ("Oct", "Dec", 1));
        assert_eq!(names(report.before), ("Jul", "Sep", 1));
        let months = &report.measures[0].months;
        assert_eq!(months.len(), CHART_MONTHS);
        assert_eq!((months[0].0.name(), months[0].1), ("Jan", None));
        assert!(months[6].1.is_some(), "July");
        assert_eq!(games.report(Some(Speed::Blitz), 3), None);
    }

    /// Scholar's mate twice, reviewed once, with Black's 3... Nf6?? judged
    /// a blunder; a blitz game and a game without a month.
    #[test]
    fn reads_the_players_reviewed_games() {
        let game = |date: &str, tc: &str, site: &str, moves: &str| {
            format!(
                "[White \"Friend\"]\n[Black \"Rashed\"]\n[Date \"{date}\"]\n[Site \"{site}\"]\n\
                 [TimeControl \"{tc}\"]\n[BlackElo \"1500\"]\n[Result \"*\"]\n\n{moves} *\n\n"
            )
        };
        let mate = "1. e4 e5 2. Qh5 Nc6 3. Bc4 Nf6 4. Qxf7#";
        let pgn = [
            game("2026.12.01", "600+0", "https://lichess.org/a", mate),
            game("2026.10.01", "600+0", "Chess.com", mate),
            game("2025.12.01", "600+0", "Chess.com", "1. d4"),
            game("2026.02.01", "300+0", "?", "1. c4"),
            game("2026.??.??", "600+0", "?", "1. b3"),
        ]
        .concat();
        let mut db = Database::open_in_memory().unwrap();
        db.import_pgn(pgn.as_bytes(), |_| ControlFlow::Continue(()))
            .unwrap();
        let filter = GameFilter {
            names: vec!["rashed".into()],
            ..GameFilter::default()
        };
        assert_eq!(progress_games(&db, &GameFilter::default()).unwrap(), None);

        let (listings, _) = db.find_games(&filter, SortBy::NEWEST, 10).unwrap();
        let newest = listings.iter().find(|g| g.date == "2026.12.01").unwrap();
        let game = db.game(newest.id).unwrap().unwrap();
        let cp = |cp| Some(Eval::Centipawns(cp));
        let evals = [
            (cp(30), "e4"),
            (cp(25), "e5"),
            (cp(30), "Nf3"),
            (cp(-20), "Nc6"),
            (cp(0), "Bc4"),
            (cp(-10), "g6"),
            (Some(Eval::Mate(1)), "Qxf7#"),
            (None, ""),
        ];
        let review = GameReview {
            positions: evals
                .into_iter()
                .enumerate()
                .map(|(i, (eval, best))| PositionReview {
                    node: NodeId(i),
                    white_win: eval.map_or(100.0, Eval::white_win_percent),
                    eval,
                    best_line: Some(best.to_owned())
                        .filter(|best| !best.is_empty())
                        .into_iter()
                        .collect(),
                    depth: Some(18),
                    second_eval: None,
                })
                .collect(),
        };
        db.save_analyses(newest.id, &stored_review(&game, &review, "test"))
            .unwrap();

        let read = progress_games(&db, &filter).unwrap().unwrap();
        assert_eq!(read.undated, 1);
        assert_eq!(
            read.speeds(),
            [(Some(Speed::Blitz), 1), (Some(Speed::Rapid), 2)],
            "the game of a year before is off the chart"
        );
        let report = read.report(Some(Speed::Rapid), 1).unwrap();
        assert_eq!((report.now.games, report.now.reviewed), (1, 1));
        let errors = report.measures[0].now.unwrap();
        assert!((errors.value - 100.0 / 3.0).abs() < 1e-9, "1 of 3 moves");
        assert_eq!(report.measures[2].now.unwrap().value, 0.0);
        assert_eq!(report.phases[0].0, Phase::Opening);
        assert!(report.phases[0].1.now.is_some());
        assert_eq!(report.phases[2].1.now, None);
        let kind = |kind: ErrorKind| report.kinds[kind as usize].1.now.unwrap();
        assert!(kind(ErrorKind::Allowed) > 0.0, "it allowed a mate");
        assert_eq!(kind(ErrorKind::Other), 0.0);
        assert_eq!(report.measures.len(), 5, "a rating for each site");
    }
}

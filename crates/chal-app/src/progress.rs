// SPDX-License-Identifier: GPL-3.0-or-later
//! "Progress" on the Reports page: a player's last months against the
//! months before. `chal-analysis` compares them; this turns the numbers
//! into texts and the chart.

use std::cell::{Cell, RefCell};

use chal_analysis::{
    Estimate, MIN_GAMES, Measure, MeasureReport, NowAndBefore, Period, Phase, ProgressGames,
    ProgressReport, Verdict, progress_games,
};
use chal_db::{Database, GameFilter, Speed};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::databases::{count_text, plural};
use crate::people::{self, Person};
use crate::reports::{Nothing, OPEN_DATABASE};
use crate::ui::{
    MainWindow, Progress, ProgressMonth, ProgressPair, ProgressTick, ProgressTile, Reports,
};

/// The choices of "Compare the last".
const SPANS: [usize; 3] = [1, 3, 6];

/// What was read last, so that choosing a speed or period is instant.
struct Read {
    person: Person,
    games: Option<ProgressGames>,
}

thread_local! {
    static READ: RefCell<Option<Read>> = const { RefCell::new(None) };
    /// Counts requests, so a slow one that finishes late is dropped.
    static COUNT: Cell<u64> = const { Cell::new(0) };
    /// The speed on show, which keeps its place when the list changes.
    static SPEED: Cell<Option<Option<Speed>>> = const { Cell::new(None) };
    static CHART: RefCell<Chart> = RefCell::new(Chart::default());
}

/// Wires the callbacks.
pub fn connect(window: &MainWindow) {
    let progress = window.global::<Progress>();
    let weak = window.as_weak();
    progress.on_chosen(move || {
        if let Some(window) = weak.upgrade() {
            choose_speed(&window);
            show(&window);
        }
    });
    progress.on_line_path(|width, height, _| {
        CHART.with(|chart| chart.borrow().line(width, height).into())
    });
    progress.on_band_path(|width, height, _| {
        CHART.with(|chart| chart.borrow().band(width, height).into())
    });
}

/// Drops what was read, so that it is read again when next shown.
pub fn forget() {
    COUNT.with(|count| count.set(count.get() + 1));
    READ.with(|read| read.borrow_mut().take());
}

pub fn is_read() -> bool {
    READ.with(|read| read.borrow().is_some())
}

/// Reads the games on a worker thread, then shows them.
pub fn refresh(window: &MainWindow, database: &str) {
    let Some(path) = crate::databases::path_of(database) else {
        return;
    };
    let person = people::current();
    let filter = GameFilter {
        names: person.names.clone(),
        ..GameFilter::default()
    };
    let count = COUNT.with(|count| {
        count.set(count.get() + 1);
        count.get()
    });
    window.global::<Reports>().set_summary("Counting…".into());
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let found = Database::open_another(&path).and_then(|db| progress_games(&db, &filter));
        let _ = weak.upgrade_in_event_loop(move |window| {
            if COUNT.with(Cell::get) != count {
                return;
            }
            match found {
                Ok(games) => {
                    READ.with(|read| *read.borrow_mut() = Some(Read { person, games }));
                    crate::reports::show(&window);
                }
                Err(error) => window
                    .global::<Reports>()
                    .set_summary(format!("Could not count: {error}").into()),
            }
        });
    });
}

fn choose_speed(window: &MainWindow) {
    let index = usize::try_from(window.global::<Progress>().get_speed()).unwrap_or(0);
    READ.with(|read| {
        let read = read.borrow();
        let games = read.as_ref().and_then(|read| read.games.as_ref());
        if let Some((speed, _)) = games.and_then(|games| games.speeds().get(index).copied()) {
            SPEED.with(|chosen| chosen.set(Some(speed)));
        }
    });
}

/// Fills the page; says so when there is nothing to show.
pub fn show(window: &MainWindow) -> Option<Nothing> {
    READ.with(|read| {
        let read = read.borrow();
        let read = read.as_ref()?;
        let Some(games) = read.games.as_ref() else {
            return Some(Nothing {
                title: "Whose progress?".into(),
                text: "Progress follows one player. Choose one in the Player box above.".into(),
                action: "",
            });
        };
        let speeds = games.speeds();
        let index = speed_index(&speeds, SPEED.with(Cell::get));
        let Some((speed, _)) = index.and_then(|index| speeds.get(index).copied()) else {
            return Some(no_games(&read.person, games.undated));
        };
        let progress = window.global::<Progress>();
        progress.set_speeds(texts(speeds.iter().map(|(speed, _)| speed_name(*speed))));
        progress.set_speed(int(index.unwrap_or(0)));
        let span = usize::try_from(progress.get_span())
            .ok()
            .and_then(|index| SPANS.get(index).copied())
            .unwrap_or(SPANS[1]);
        if let Some(report) = games.report(speed, span) {
            progress.set_headline(headline(&report, &read.person).into());
            progress.set_detail(detail(&report, games.undated).into());
            progress.set_period(int(span));
            show_report(&progress, &report);
        }
        None
    })
}

fn no_games(person: &Person, undated: usize) -> Nothing {
    let title = if undated == 0 {
        format!("My games has none of {}", person.games())
    } else {
        format!("None of {} have a date", person.games())
    };
    Nothing {
        title,
        text:
            "Progress compares months. Import or sync some games, or choose another player above."
                .into(),
        action: OPEN_DATABASE,
    }
}

/// The chosen speed's place, else that of the speed played most.
fn speed_index(speeds: &[(Option<Speed>, usize)], chosen: Option<Option<Speed>>) -> Option<usize> {
    let place = |speed| speeds.iter().position(|(s, _)| *s == speed);
    chosen.and_then(place).or_else(|| {
        let most = speeds.iter().map(|(_, games)| *games).max()?;
        speeds.iter().position(|(_, games)| *games == most)
    })
}

fn speed_name(speed: Option<Speed>) -> String {
    match speed {
        Some(Speed::Bullet) => "Bullet",
        Some(Speed::Blitz) => "Blitz",
        Some(Speed::Rapid) => "Rapid",
        Some(Speed::Classical) => "Classical",
        Some(Speed::Correspondence) => "Correspondence",
        None => "Not stated",
    }
    .to_owned()
}

fn show_report(progress: &Progress<'_>, report: &ProgressReport) {
    let several_sites = report.measures.len() > 4;
    let tiles = report.measures.iter().map(|m| tile(m, several_sites));
    progress.set_tiles(model(tiles.collect()));
    let chosen = usize::try_from(progress.get_tile())
        .unwrap_or(0)
        .min(report.measures.len().saturating_sub(1));
    progress.set_tile(int(chosen));
    if let Some(measure) = report.measures.get(chosen) {
        progress.set_chart_title(
            format!("{} by month", measure_name(measure.measure, several_sites)).into(),
        );
        progress.set_chart_note(chart_note(measure.measure).into());
        let chart = Chart::new(measure);
        progress.set_ticks(model(chart.ticks()));
        progress.set_months(model(
            measure
                .months
                .iter()
                .zip(&chart.points)
                .map(|((month, estimate), point)| ProgressMonth {
                    label: month.name().into(),
                    name: format!("{} {}", month.name(), month.year()).into(),
                    y: point.map_or(0.0, |point| point.y),
                    ..month_texts(measure.measure, estimate.as_ref())
                })
                .collect(),
        ));
        CHART.with(|drawn| *drawn.borrow_mut() = chart);
        progress.set_version(progress.get_version().wrapping_add(1));
    }
    progress.set_now_name(period_name(&report.now).into());
    progress.set_before_name(period_name(&report.before).into());
    progress.set_phases(model(phase_rows(report)));
    progress.set_kinds(model(kind_rows(report)));
}

fn measure_name(measure: Measure, several_sites: bool) -> String {
    match measure {
        Measure::SeriousErrors => "Serious errors per 100 moves".to_owned(),
        Measure::Accuracy => "Accuracy".to_owned(),
        Measure::BlunderFree => "Blunder-free games".to_owned(),
        Measure::Rating(Some(site)) => format!("{} rating", site.name()),
        Measure::Rating(None) if several_sites => "Rating elsewhere".to_owned(),
        Measure::Rating(None) => "Rating".to_owned(),
    }
}

fn value_text(measure: Measure, value: f64) -> String {
    match measure {
        Measure::SeriousErrors | Measure::Accuracy => format!("{value:.1}"),
        Measure::BlunderFree => format!("{value:.0}%"),
        Measure::Rating(_) => format!("{value:.0}"),
    }
}

fn tile(report: &MeasureReport, several_sites: bool) -> ProgressTile {
    let text = |e: Option<Estimate>| e.map(|estimate| value_text(report.measure, estimate.value));
    let (class, verdict) = match report.verdict {
        Verdict::Better => ("better", "Better"),
        Verdict::Worse => ("worse", "Worse"),
        Verdict::NoClearChange => ("", "No clear change"),
        Verdict::TooFewGames => ("", "Too few games"),
    };
    ProgressTile {
        name: measure_name(report.measure, several_sites).into(),
        value: text(report.now).unwrap_or_else(|| "–".into()).into(),
        class: class.into(),
        verdict: verdict.into(),
        before: text(report.before)
            .map_or_else(String::new, |before| format!(", was {before}"))
            .into(),
    }
}

fn chart_note(measure: Measure) -> &'static str {
    match measure {
        Measure::Rating(_) => "Average rating each month.",
        measure if measure.higher_is_better() => {
            "Higher is better. The pale band shows how much each month could be luck."
        }
        _ => "Lower is better. The pale band shows how much each month could be luck.",
    }
}

fn month_texts(measure: Measure, estimate: Option<&Estimate>) -> ProgressMonth {
    let kind = if measure.needs_review() {
        "reviewed game"
    } else {
        "rated game"
    };
    let range = estimate.and_then(|e| likely(measure, e));
    ProgressMonth {
        value: estimate
            .map(|e| value_text(measure, e.value))
            .unwrap_or_default()
            .into(),
        range: range
            .map(|(low, high)| {
                format!(
                    "{} to {}",
                    value_text(measure, low),
                    value_text(measure, high)
                )
            })
            .unwrap_or_default()
            .into(),
        games: plural(estimate.map_or(0, |e| e.games), kind).into(),
        ..ProgressMonth::default()
    }
}

/// The estimate's range within what the measure can be.
fn likely(measure: Measure, estimate: &Estimate) -> Option<(f64, f64)> {
    let most = match measure {
        Measure::Accuracy | Measure::BlunderFree => 100.0,
        Measure::SeriousErrors | Measure::Rating(_) => f64::MAX,
    };
    let (low, high) = estimate.range()?;
    Some((low.clamp(0.0, most), high.clamp(0.0, most)))
}

/// "Oct to Dec 2026", "Nov 2025 to Jan 2026" or "Dec 2026".
fn period_name(period: &Period) -> String {
    let (first, last) = (period.first, period.last);
    if first == last {
        format!("{} {}", last.name(), last.year())
    } else if first.year() == last.year() {
        format!("{} to {} {}", first.name(), last.name(), last.year())
    } else {
        format!(
            "{} {} to {} {}",
            first.name(),
            first.year(),
            last.name(),
            last.year()
        )
    }
}

fn headline(report: &ProgressReport, person: &Person) -> String {
    let verdict = report.measures.first().map(|m| m.verdict);
    let improved = report
        .measures
        .iter()
        .any(|measure| measure.verdict == Verdict::Better);
    let worse = report
        .measures
        .iter()
        .any(|measure| measure.verdict == Verdict::Worse);
    let (who, whose) = match person.other() {
        Some(name) => (format!("{name} is"), "the"),
        None => ("You are".to_owned(), "your"),
    };
    let first = match verdict {
        Some(Verdict::Better) => format!("{who} making fewer serious errors."),
        Some(Verdict::Worse) => format!("{who} making more serious errors."),
        Some(Verdict::NoClearChange) => match (improved, worse) {
            (true, false) => "Serious errors are steady, but something else improved.".into(),
            (false, true) => "Serious errors are steady, but something else got worse.".into(),
            (true, true) => "Serious errors are steady, and the other numbers are mixed.".into(),
            (false, false) => "Steady play, with no clear change.".into(),
        },
        Some(Verdict::TooFewGames) | None => {
            return "Too few reviewed games to compare yet.".to_owned();
        }
    };
    let weakest = match report.weakest_phase() {
        Some(Phase::Opening) => "Openings",
        Some(Phase::Middlegame) => "Middlegames",
        Some(Phase::Endgame) => "Endgames",
        None => return first,
    };
    format!("{first} {weakest} are {whose} weakest phase.")
}

fn detail(report: &ProgressReport, undated: usize) -> String {
    let count = |n: usize| count_text(u64::try_from(n).ok());
    let (now, before) = (&report.now, &report.before);
    let mut text = format!(
        "{} compared with {}. {} of {} reviewed, against {} of {} before.",
        period_name(now),
        period_name(before),
        count(now.reviewed),
        plural(now.games, "game"),
        count(before.reviewed),
        count(before.games),
    );
    if now.reviewed < MIN_GAMES || before.reviewed < MIN_GAMES {
        text.push_str(&format!(
            " Each period needs at least {MIN_GAMES} reviewed games."
        ));
    }
    if undated > 0 {
        text.push_str(&format!(
            " {} without a date left out.",
            plural(undated, "game")
        ));
    }
    text
}

fn phase_rows(report: &ProgressReport) -> Vec<ProgressPair> {
    let values = report.phases.iter().flat_map(|(_, p)| [p.now, p.before]);
    let lowest = values.flatten().fold(100.0, f64::min);
    // From a round number below the lowest, so that small changes show.
    let start = ((lowest - 5.0) / 10.0).floor().clamp(0.0, 6.0) * 10.0;
    let pairs = report.phases.iter();
    pairs
        .map(|(phase, accuracy)| {
            pair(phase.name(), accuracy, |value| {
                (value - start) / (100.0 - start)
            })
        })
        .collect()
}

fn kind_rows(report: &ProgressReport) -> Vec<ProgressPair> {
    let values = report.kinds.iter().flat_map(|(_, p)| [p.now, p.before]);
    let most = values.flatten().fold(0.0, f64::max).max(0.1);
    let pairs = report.kinds.iter();
    pairs
        .map(|(kind, rate)| pair(kind.name(), rate, |value| value / most))
        .collect()
}

fn pair(label: &str, values: &NowAndBefore, place: impl Fn(f64) -> f64) -> ProgressPair {
    let text = |value: Option<f64>| value.map_or_else(|| "–".to_owned(), |v| format!("{v:.1}"));
    let at = |value: Option<f64>| value.map_or(-1.0, |v| place(v) as f32);
    ProgressPair {
        label: label.into(),
        before: text(values.before).into(),
        now: text(values.now).into(),
        before_at: at(values.before),
        now_at: at(values.now),
    }
}

/// A month's value and range as heights, from 0 at the top to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    y: f32,
    band: Option<(f32, f32)>,
}

/// The chart without its size.
#[derive(Debug, Default)]
struct Chart {
    points: Vec<Option<Point>>,
    low: f64,
    high: f64,
    step: f64,
    percent: bool,
}

impl Chart {
    fn new(report: &MeasureReport) -> Chart {
        let measure = report.measure;
        let estimates = || report.months.iter().filter_map(|(_, e)| e.as_ref());
        let values: Vec<f64> = estimates()
            .flat_map(|e| {
                let (low, high) = likely(measure, e).unwrap_or((e.value, e.value));
                [low, high]
            })
            .collect();
        let least = values.iter().copied().reduce(f64::min).unwrap_or(0.0);
        let most = values.iter().copied().reduce(f64::max).unwrap_or(1.0);
        let (least, most) = match measure {
            Measure::SeriousErrors => (0.0, most.max(1.0)),
            Measure::BlunderFree => (0.0, 100.0),
            Measure::Accuracy => (least - 1.0, (most + 1.0).min(100.0)),
            Measure::Rating(_) => (least - 10.0, most + 10.0),
        };
        let step = tick_step(most - least);
        let low = (least / step).floor() * step;
        let high = (most / step).ceil() * step;
        let height = |value: f64| ((high - value) / (high - low)) as f32;
        let points = report.months.iter().map(|(_, estimate)| {
            estimate.as_ref().map(|e| Point {
                y: height(e.value),
                band: likely(measure, e).map(|(low, high)| (height(high), height(low))),
            })
        });
        Chart {
            points: points.collect(),
            low,
            high,
            step,
            percent: measure == Measure::BlunderFree,
        }
    }

    fn ticks(&self) -> Vec<ProgressTick> {
        let steps = ((self.high - self.low) / self.step).round() as usize;
        (0..=steps)
            .map(|index| {
                let value = self.low + index as f64 * self.step;
                let sign = if self.percent { "%" } else { "" };
                ProgressTick {
                    label: format!("{value}{sign}").into(),
                    y: ((self.high - value) / (self.high - self.low)) as f32,
                }
            })
            .collect()
    }

    /// The months in a row for which `read` gives something, with their
    /// horizontal centres.
    fn runs<T>(&self, width: f32, read: impl Fn(&Point) -> Option<T>) -> Vec<Vec<(f32, T)>> {
        let column = width / self.points.len().max(1) as f32;
        let mut runs = vec![Vec::new()];
        for (index, point) in self.points.iter().enumerate() {
            match (point.as_ref().and_then(&read), runs.last_mut()) {
                (Some(found), Some(run)) => run.push(((index as f32 + 0.5) * column, found)),
                _ => runs.push(Vec::new()),
            }
        }
        runs.retain(|run| !run.is_empty());
        runs
    }

    /// The line through the values, broken at months without games.
    fn line(&self, width: f32, height: f32) -> String {
        let runs = self.runs(width, |point| Some(point.y));
        runs.iter()
            .map(|run| path(run.iter().map(|&(x, y)| (x, y * height))))
            .collect()
    }

    /// The area between the ends of the ranges.
    fn band(&self, width: f32, height: f32) -> String {
        /// Half the width of a range without neighbours.
        const ALONE: f32 = 6.0;
        let runs = self.runs(width, |point| point.band);
        runs.iter()
            .map(|run| {
                let ends: Vec<(f32, (f32, f32))> = match run[..] {
                    [(x, band)] => vec![(x - ALONE, band), (x + ALONE, band)],
                    _ => run.clone(),
                };
                let top = ends.iter().map(|&(x, (top, _))| (x, top * height));
                let bottom = ends.iter().rev().map(|&(x, (_, low))| (x, low * height));
                path(top.chain(bottom)) + "Z "
            })
            .collect()
    }
}

/// A round step that gives three to six lines.
fn tick_step(span: f64) -> f64 {
    let size = 10_f64.powf((span / 5.0).log10().floor()).max(1.0);
    let steps = [1.0, 2.0, 2.5, 5.0, 10.0].map(|factor| factor * size);
    let round = steps.iter().copied().filter(|step| step.fract() == 0.0);
    let mut fitting = round.filter(|step| span / step <= 5.0);
    fitting.next().unwrap_or(10.0 * size)
}

fn path(points: impl Iterator<Item = (f32, f32)>) -> String {
    points
        .enumerate()
        .map(|(index, (x, y))| {
            let command = if index == 0 { "M" } else { "L" };
            format!("{command} {x:.1} {y:.1} ")
        })
        .collect()
}

fn texts(items: impl Iterator<Item = String>) -> ModelRc<SharedString> {
    model(items.map(SharedString::from).collect())
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn int(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use super::*;

    /// Rashed's rated, unreviewed rapid games, 20 in November and 20 in
    /// December.
    fn report() -> ProgressReport {
        let games = (0..40).map(|i| {
            let (month, rating) = if i < 20 { (11, 1500) } else { (12, 1560) };
            format!(
                "[White \"Rashed\"]\n[Black \"Friend {i}\"]\n[Date \"2026.{month}.01\"]\n\
                 [TimeControl \"600+0\"]\n[WhiteElo \"{rating}\"]\n[Result \"*\"]\n\n1. e4 *\n\n"
            )
        });
        let mut db = Database::open_in_memory().unwrap();
        db.import_pgn(games.collect::<String>().as_bytes(), |_| {
            ControlFlow::Continue(())
        })
        .unwrap();
        let filter = GameFilter {
            player: "Rashed".into(),
            ..GameFilter::default()
        };
        let games = progress_games(&db, &filter).unwrap().unwrap();
        games.report(Some(Speed::Rapid), 1).unwrap()
    }

    #[test]
    fn says_what_was_compared() {
        let report = report();
        assert_eq!(
            detail(&report, 0),
            "Dec 2026 compared with Nov 2026. 0 of 20 games reviewed, against 0 of 20 before. \
             Each period needs at least 20 reviewed games."
        );
        assert!(detail(&report, 1).ends_with("1 game without a date left out."));
        let you = Person::default();
        assert_eq!(
            headline(&report, &you),
            "Too few reviewed games to compare yet."
        );
    }

    #[test]
    fn tiles_show_the_number_and_the_verdict() {
        let report = report();
        let rating = tile(&report.measures[3], false);
        assert_eq!(
            (rating.name.as_str(), rating.value.as_str()),
            ("Rating", "1560")
        );
        assert_eq!(
            (rating.verdict.as_str(), rating.before.as_str()),
            ("Better", ", was 1500")
        );
        let errors = tile(&report.measures[0], false);
        assert_eq!((errors.value.as_str(), errors.before.as_str()), ("–", ""));
    }

    #[test]
    fn the_headline_names_the_change_and_the_weakest_phase() {
        let mut report = report();
        report.now.reviewed = 20;
        for ((_, accuracy), now) in report.phases.iter_mut().zip([90.0, 80.0, 70.0]) {
            accuracy.now = Some(now);
        }
        report.measures[0].verdict = Verdict::Better;
        assert_eq!(
            headline(&report, &Person::default()),
            "You are making fewer serious errors. Endgames are your weakest phase."
        );
        report.measures[0].verdict = Verdict::NoClearChange;
        assert_eq!(
            headline(&report, &Person::default()),
            "Serious errors are steady, but something else improved. \
             Endgames are your weakest phase."
        );
    }

    #[test]
    fn the_chart_breaks_where_no_games_were_played() {
        let point = |y| {
            Some(Point {
                y,
                band: Some((y, y)),
            })
        };
        let chart = Chart {
            points: vec![point(0.0), point(0.5), None, point(1.0)],
            ..Chart::default()
        };
        assert_eq!(
            chart.line(400.0, 100.0),
            "M 50.0 0.0 L 150.0 50.0 M 350.0 100.0 "
        );
        assert_eq!(chart.band(400.0, 100.0).matches('Z').count(), 2);
    }

    #[test]
    fn ticks_are_round() {
        assert_eq!(tick_step(9.4), 2.0);
        assert_eq!(tick_step(100.0), 20.0);
        assert_eq!(tick_step(120.0), 25.0);
        assert_eq!(tick_step(1.0), 1.0);
        let chart = Chart::new(&report().measures[3]);
        let labels: Vec<SharedString> = chart.ticks().into_iter().map(|t| t.label).collect();
        assert_eq!(labels, ["1480", "1500", "1520", "1540", "1560", "1580"]);
    }

    #[test]
    fn starts_with_the_speed_played_most() {
        let speeds = [(Some(Speed::Blitz), 3), (Some(Speed::Rapid), 9), (None, 9)];
        assert_eq!(speed_index(&speeds, None), Some(1));
        assert_eq!(speed_index(&speeds, Some(Some(Speed::Blitz))), Some(0));
        assert_eq!(speed_index(&speeds, Some(Some(Speed::Bullet))), Some(1));
        assert_eq!(speed_index(&[], None), None);
    }
}

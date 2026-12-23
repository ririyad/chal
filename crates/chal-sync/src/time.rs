// SPDX-License-Identifier: GPL-3.0-or-later
//! The little calendar arithmetic sync needs.

use chal_core::Game;

pub const DAY: i64 = 24 * 60 * 60;

/// Days from 1970-01-01 to a date of the Gregorian calendar (Howard
/// Hinnant's `days_from_civil`).
fn days_since_1970(year: i64, month: i64, day: i64) -> i64 {
    // Years start in March, so that the leap day comes last.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Unix time at which the month after this one starts.
pub fn month_end(year: i64, month: i64) -> i64 {
    let (year, month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    days_since_1970(year, month, 1) * DAY
}

/// When a game started, from its `UTCDate` and `UTCTime` tags.
pub fn started_at(game: &Game) -> Option<i64> {
    let [year, month, day] = three_numbers(game.tag("UTCDate")?, '.')?;
    let [hour, minute, second] = three_numbers(game.tag("UTCTime")?, ':')?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_since_1970(year, month, day) * DAY + hour * 3600 + minute * 60 + second)
}

fn three_numbers(text: &str, separator: char) -> Option<[i64; 3]> {
    let numbers: Vec<i64> = text
        .split(separator)
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    numbers.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_days_across_leap_years() {
        assert_eq!(days_since_1970(1970, 1, 1), 0);
        assert_eq!(days_since_1970(2000, 2, 29), 11_016);
        assert_eq!(days_since_1970(2000, 3, 1), 11_017);
        assert_eq!(month_end(2023, 12), 1_704_067_200);
        assert_eq!(month_end(2024, 2), 1_709_251_200);
    }
}

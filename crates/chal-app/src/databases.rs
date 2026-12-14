// SPDX-License-Identifier: GPL-3.0-or-later
//! The default databases, My games and Masters, opened at startup from
//! Chal's data folder.

use std::cell::RefCell;

use chal_db::Database;

use crate::settings::databases_dir;
use crate::ui::MainWindow;

/// The databases every user starts with: display name and file name.
const DEFAULTS: [(&str, &str); 2] = [
    ("My games", "my-games.chal.sqlite"),
    ("Masters", "masters.chal.sqlite"),
];

pub struct OpenDatabase {
    pub name: &'static str,
    pub db: Database,
}

thread_local! {
    static OPEN: RefCell<Vec<OpenDatabase>> = const { RefCell::new(Vec::new()) };
}

/// Opens (creating if needed) the default databases and shows them in the
/// window. A database that fails to open is reported and left out, so the
/// rest of the app still works.
pub fn open_defaults(window: &MainWindow) {
    let Some(dir) = databases_dir() else {
        window.set_database_status("no data folder on this system".into());
        return;
    };
    let mut problems = Vec::new();
    let opened: Vec<OpenDatabase> = DEFAULTS
        .iter()
        .filter_map(|&(name, file)| match Database::open(&dir.join(file)) {
            Ok(db) => Some(OpenDatabase { name, db }),
            Err(error) => {
                problems.push(format!("{name} could not open: {error}"));
                None
            }
        })
        .collect();
    let mut status = describe(&opened);
    if !problems.is_empty() {
        status = [status, problems.join("; ")].join(". ");
    }
    window.set_database_status(status.into());
    OPEN.with(|open| *open.borrow_mut() = opened);
}

fn describe(open: &[OpenDatabase]) -> String {
    open.iter()
        .map(|entry| summary(entry.name, entry.db.game_count().ok()))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn summary(name: &str, games: Option<u64>) -> String {
    match games {
        Some(1) => format!("{name} (1 game)"),
        Some(count) => format!("{name} ({count} games)"),
        None => format!("{name} (unreadable)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_count_games() {
        assert_eq!(summary("My games", Some(0)), "My games (0 games)");
        assert_eq!(summary("Masters", Some(1)), "Masters (1 game)");
        assert_eq!(summary("Masters", None), "Masters (unreadable)");
    }
}

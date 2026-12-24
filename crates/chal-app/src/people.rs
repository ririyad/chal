// SPDX-License-Identifier: GPL-3.0-or-later
//! Whose games Openings and Reports count: the user, everyone, or any
//! player in My games. Chosen once for both pages and remembered.

use std::cell::{Cell, RefCell};

use chal_db::Database;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::databases::{self, count_text};
use crate::settings::Settings;
use crate::ui::{MainWindow, People};

const DATABASE: &str = "My games";
/// How many players the box offers, the most frequent ones.
const PLAYERS: usize = 200;
/// Someone with at least this many games, and half of all, is probably the
/// user.
const ENOUGH_GAMES: u64 = 3;

/// One choice in the box.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    label: String,
    /// Their whole names; none for everyone.
    pub names: Vec<String>,
    /// The usernames from Settings.
    own: bool,
}

impl Person {
    /// "Carlsen's games", "your games" or "My games".
    pub fn games(&self) -> String {
        match self.names.first() {
            _ if self.own => "your games".to_owned(),
            Some(name) => format!("{name}'s games"),
            None => DATABASE.to_owned(),
        }
    }

    /// The player's name, unless they are the user (or everyone).
    pub fn other(&self) -> Option<&str> {
        let name = self.names.first().filter(|_| !self.own)?;
        Some(name)
    }

    pub fn is_everyone(&self) -> bool {
        self.names.is_empty()
    }
}

thread_local! {
    static CHOICES: RefCell<Vec<Person>> = const { RefCell::new(Vec::new()) };
    static CURRENT: Cell<usize> = const { Cell::new(0) };
}

/// Who is chosen now; everyone before the players are read.
pub fn current() -> Person {
    CHOICES.with(|choices| {
        let choices = choices.borrow();
        choices
            .get(CURRENT.with(Cell::get))
            .cloned()
            .unwrap_or_default()
    })
}

/// Reads the players of My games again, then runs `then`.
pub fn refresh(window: &MainWindow, then: impl FnOnce(&MainWindow) + Send + 'static) {
    let path = databases::path_of(DATABASE);
    let weak = window.as_weak();
    std::thread::spawn(move || {
        let found = path
            .and_then(|path| Database::open_another(&path).ok())
            .and_then(|db| Some((db.players(PLAYERS).ok()?, db.game_count().ok()?)));
        let (players, games) = found.unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |window| {
            let own = crate::sync::own_names();
            let saved = Settings::load().player;
            let choices = choices(&own, &players, saved.as_deref());
            let current = pick(&choices, saved.as_deref(), &players, games);
            show(&window, choices, current);
            then(&window);
        });
    });
}

/// Remembers the choice just made in the box.
pub fn chosen(window: &MainWindow) {
    let index = usize::try_from(window.global::<People>().get_current()).unwrap_or(0);
    CURRENT.with(|current| current.set(index));
    let person = current();
    window.global::<People>().set_someone(!person.is_everyone());
    let mut settings = Settings::load();
    settings.player = if person.own {
        None
    } else {
        Some(person.names.first().cloned().unwrap_or_default())
    };
    // The choice holds until Chal closes even if it cannot be saved.
    let _ = settings.save();
}

fn show(window: &MainWindow, choices: Vec<Person>, current: usize) {
    let people = window.global::<People>();
    let labels: Vec<SharedString> = choices.iter().map(|c| c.label.as_str().into()).collect();
    // An unchanged list stays, so that an open box does not close.
    if !people.get_names().iter().eq(labels.iter().cloned()) {
        people.set_names(ModelRc::new(VecModel::from(labels)));
    }
    people.set_current(i32::try_from(current).unwrap_or(0));
    people.set_someone(choices.get(current).is_some_and(|c| !c.is_everyone()));
    CURRENT.with(|cell| cell.set(current));
    CHOICES.with(|cell| *cell.borrow_mut() = choices);
}

/// The user first if they added a username, then everyone, then the
/// players with the most games.
fn choices(own: &[String], players: &[(String, u64)], saved: Option<&str>) -> Vec<Person> {
    let mut choices = Vec::new();
    if !own.is_empty() {
        choices.push(Person {
            label: format!("You ({})", own.join(", ")),
            names: own.to_vec(),
            own: true,
        });
    }
    choices.push(Person {
        label: "Everyone".to_owned(),
        ..Person::default()
    });
    choices.extend(players.iter().map(|(name, games)| Person {
        label: format!("{name} ({})", count_text(Some(*games))),
        names: vec![name.clone()],
        own: false,
    }));
    if let Some(name) = saved.filter(|name| !name.is_empty())
        && !players.iter().any(|(player, _)| player == name)
    {
        choices.push(Person {
            label: name.to_owned(),
            names: vec![name.to_owned()],
            own: false,
        });
    }
    choices
}

/// The saved choice. Without one: the user by their usernames, else the
/// player who is in at least half of the games, else everyone.
fn pick(choices: &[Person], saved: Option<&str>, players: &[(String, u64)], games: u64) -> usize {
    let named = |name: &str| {
        choices
            .iter()
            .position(|c| !c.own && c.names.first().map(String::as_str) == Some(name))
    };
    let everyone = choices.iter().position(Person::is_everyone).unwrap_or(0);
    match saved {
        Some("") => everyone,
        Some(name) => named(name).unwrap_or(everyone),
        None if choices.first().is_some_and(|c| c.own) => 0,
        None => players
            .first()
            .filter(|(_, count)| *count >= ENOUGH_GAMES && count * 2 >= games)
            .and_then(|(name, _)| named(name))
            .unwrap_or(everyone),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn players() -> Vec<(String, u64)> {
        vec![("Rashed".into(), 60), ("Friend".into(), 4)]
    }

    fn picked(own: &[&str], saved: Option<&str>, games: u64) -> String {
        let own: Vec<String> = own.iter().map(|&name| name.to_owned()).collect();
        let choices = choices(&own, &players(), saved);
        choices[pick(&choices, saved, &players(), games)]
            .label
            .clone()
    }

    #[test]
    fn the_user_is_found_without_being_asked() {
        assert_eq!(picked(&["rashed_l"], None, 100), "You (rashed_l)");
        assert_eq!(picked(&[], None, 100), "Rashed (60)");
        assert_eq!(picked(&[], None, 1000), "Everyone");
    }

    #[test]
    fn a_choice_is_kept() {
        assert_eq!(picked(&["rashed_l"], Some("Friend"), 100), "Friend (4)");
        assert_eq!(picked(&["rashed_l"], Some(""), 100), "Everyone");
        assert_eq!(picked(&[], Some("Gone"), 100), "Gone");
    }

    #[test]
    fn says_whose_games_they_are() {
        let all = choices(&["me".into()], &players(), None);
        let games: Vec<String> = all.iter().take(3).map(Person::games).collect();
        assert_eq!(games, ["your games", "My games", "Rashed's games"]);
    }
}

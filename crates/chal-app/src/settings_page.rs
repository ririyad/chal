// SPDX-License-Identifier: GPL-3.0-or-later
//! The Settings page: engine threads, hash and lines, how deep a game
//! review searches, the board colour and move sounds. Changes are saved at once and restart a running live
//! analysis so they take effect.

use slint::{ModelRc, SharedString, VecModel};

use crate::settings::{HASH_SIZES, REVIEW_TIMES, Settings, cores};
use crate::ui::MainWindow;

/// Fills the page from the saved settings.
pub fn show(window: &MainWindow) {
    window.set_setting_hash_sizes(labels(&HASH_SIZES, hash_label));
    window.set_setting_review_times(labels(&REVIEW_TIMES, time_label));
    window.set_setting_max_threads(to_int(cores()));
    crate::board_colours::show_choices(window);
    fill(window, &Settings::load());
}

/// Saves what the page shows and applies it.
pub fn changed(window: &MainWindow) {
    let settings = from_page(window, Settings::load()).clamped();
    fill(window, &settings);
    if let Err(err) = settings.save() {
        window.set_engine_status(format!("Could not save the settings: {err}").into());
        return;
    }
    if crate::analysis::is_running()
        && let Some(path) = crate::engine_setup::engine_path()
    {
        crate::analysis::restart(window, path);
    }
}

/// How long a review may take for each position, in milliseconds.
pub fn review_ms(window: &MainWindow) -> u32 {
    pick(&REVIEW_TIMES, window.get_setting_time(), 1000)
}

fn fill(window: &MainWindow, settings: &Settings) {
    window.set_setting_threads(to_int(settings.threads));
    window.set_setting_hash(index_of(&HASH_SIZES, settings.hash_mb));
    window.set_setting_lines(to_int(settings.lines));
    window.set_setting_depth(to_int(settings.review_depth));
    window.set_setting_time(index_of(&REVIEW_TIMES, settings.review_ms));
    window.set_setting_sounds(settings.sounds);
    crate::board_colours::apply(window, &settings.board_colour);
    crate::sounds::set_enabled(settings.sounds);
}

/// The page's values on top of `saved`, which keeps the engine path.
fn from_page(window: &MainWindow, saved: Settings) -> Settings {
    Settings {
        threads: to_u32(window.get_setting_threads()),
        hash_mb: pick(&HASH_SIZES, window.get_setting_hash(), saved.hash_mb),
        lines: to_u32(window.get_setting_lines()),
        review_depth: to_u32(window.get_setting_depth()),
        review_ms: pick(&REVIEW_TIMES, window.get_setting_time(), saved.review_ms),
        sounds: window.get_setting_sounds(),
        board_colour: crate::board_colours::name_at(window.get_setting_board_colour())
            .map_or(saved.board_colour, str::to_owned),
        ..saved
    }
}

fn labels(values: &[u32], label: fn(u32) -> String) -> ModelRc<SharedString> {
    let labels: Vec<SharedString> = values.iter().map(|&v| label(v).into()).collect();
    ModelRc::new(VecModel::from(labels))
}

fn hash_label(mb: u32) -> String {
    if mb >= 1024 && mb.is_multiple_of(1024) {
        format!("{} GB", mb / 1024)
    } else {
        format!("{mb} MB")
    }
}

fn time_label(ms: u32) -> String {
    if ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{} s", f64::from(ms) / 1000.0)
    }
}

fn index_of(values: &[u32], value: u32) -> i32 {
    values
        .iter()
        .position(|&v| v == value)
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(0)
}

fn pick(values: &[u32], index: i32, fallback: u32) -> u32 {
    usize::try_from(index)
        .ok()
        .and_then(|i| values.get(i).copied())
        .unwrap_or(fallback)
}

fn to_int(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

fn to_u32(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_read_naturally() {
        assert_eq!(hash_label(128), "128 MB");
        assert_eq!(hash_label(2048), "2 GB");
        assert_eq!(time_label(500), "0.5 s");
        assert_eq!(time_label(3000), "3 s");
    }

    #[test]
    fn indexes_round_trip_and_fall_back() {
        assert_eq!(index_of(&HASH_SIZES, 256), 4);
        assert_eq!(pick(&HASH_SIZES, 4, 16), 256);
        assert_eq!(pick(&HASH_SIZES, 99, 16), 16);
        assert_eq!(pick(&HASH_SIZES, -1, 64), 64);
        assert_eq!(index_of(&REVIEW_TIMES, 777), 0);
    }
}

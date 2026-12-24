// SPDX-License-Identifier: GPL-3.0-or-later
//! The board colours offered in Settings.

use slint::{Color, ComponentHandle, ModelRc, VecModel};

use crate::ui::{BoardColors, BoardPalette, MainWindow};

/// Two square colours under the name Settings shows and saves.
struct BoardColour {
    name: &'static str,
    light: u32,
    dark: u32,
}

/// The first is the default. The shades are picked so that the last-move
/// highlight, the review marks and the engine arrows stand out on both
/// squares: check those before adding or changing one.
const BOARD_COLOURS: [BoardColour; 6] = [
    colour("Blue", 0xeae9d4, 0x547296),
    colour("Green", 0xe9ecd6, 0x4c7a5c),
    colour("Brown", 0xf0dcbc, 0x9c6d49),
    colour("Purple", 0xe8e2ee, 0x80699f),
    colour("Grey", 0xdcdee0, 0x69727c),
    colour("Teal", 0xe2ebe8, 0x4a868c),
];

const fn colour(name: &'static str, light: u32, dark: u32) -> BoardColour {
    BoardColour { name, light, dark }
}

/// The offered name that `name` means, or the default for an unknown one.
pub fn known(name: &str) -> &'static str {
    BOARD_COLOURS[index_of(name)].name
}

/// The name at a swatch's index.
pub fn name_at(index: i32) -> Option<&'static str> {
    let index = usize::try_from(index).ok()?;
    BOARD_COLOURS.get(index).map(|colour| colour.name)
}

/// Fills the swatches in Settings.
pub fn show_choices(window: &MainWindow) {
    let palettes: Vec<BoardPalette> = BOARD_COLOURS.iter().map(palette).collect();
    window.set_setting_board_colours(ModelRc::new(VecModel::from(palettes)));
}

/// Marks the swatch called `name` and paints every board with it.
pub fn apply(window: &MainWindow, name: &str) {
    let index = index_of(name);
    window.set_setting_board_colour(i32::try_from(index).unwrap_or(0));
    let palette = palette(&BOARD_COLOURS[index]);
    let board = window.global::<BoardColors>();
    board.set_light(palette.light);
    board.set_dark(palette.dark);
}

fn index_of(name: &str) -> usize {
    BOARD_COLOURS
        .iter()
        .position(|colour| colour.name.eq_ignore_ascii_case(name))
        .unwrap_or(0)
}

fn palette(colour: &BoardColour) -> BoardPalette {
    BoardPalette {
        name: colour.name.into(),
        light: opaque(colour.light),
        dark: opaque(colour.dark),
    }
}

fn opaque(rgb: u32) -> Color {
    Color::from_argb_encoded(0xff00_0000 | rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_in_any_case_and_unknown_ones_are_blue() {
        assert_eq!(known("Green"), "Green");
        assert_eq!(known("teal"), "Teal");
        assert_eq!(known("tartan"), "Blue");
        assert_eq!(known(""), "Blue");
    }

    #[test]
    fn swatches_and_names_match() {
        for (index, colour) in BOARD_COLOURS.iter().enumerate() {
            assert_eq!(index_of(colour.name), index);
            assert_eq!(name_at(i32::try_from(index).unwrap()), Some(colour.name));
        }
        assert_eq!(name_at(-1), None);
        assert_eq!(name_at(6), None);
    }
}

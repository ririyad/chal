// SPDX-License-Identifier: GPL-3.0-or-later
//! Arrows for the engine's lines: the first move of each line drawn on the
//! board, as an SVG-style path in board units (a square is 1 by 1, a8's
//! top-left corner is 0,0), for both orientations of the board.

use crate::ui::BoardArrow;

const SHAFT: f32 = 0.16;
const HEAD_WIDTH: f32 = 0.44;
const HEAD_LENGTH: f32 = 0.42;

/// The FEN-order index (a8 = 0, h1 = 63) of a square such as "e4".
fn square_index(name: &str) -> Option<usize> {
    let mut chars = name.chars();
    let file = chars.next()?;
    let rank = chars.next()?;
    if !('a'..='h').contains(&file) || !('1'..='8').contains(&rank) {
        return None;
    }
    let file = file as usize - 'a' as usize;
    let rank = rank as usize - '1' as usize;
    Some((7 - rank) * 8 + file)
}

/// The from and to squares of a UCI move such as "e2e4" or "e7e8q".
pub fn move_squares(uci: &str) -> Option<(usize, usize)> {
    let from = square_index(uci.get(0..2)?)?;
    let to = square_index(uci.get(2..4)?)?;
    (from != to).then_some((from, to))
}

/// The centre of a square in board units, with Black at the bottom when
/// `flipped`.
fn centre(index: usize, flipped: bool) -> (f32, f32) {
    let index = if flipped { 63 - index } else { index };
    // Indexes are below 64, so the casts are exact.
    #[allow(clippy::cast_precision_loss)]
    let (column, row) = ((index % 8) as f32, (index / 8) as f32);
    (column + 0.5, row + 0.5)
}

/// A closed path for an arrow from one square's centre to another's.
fn path(from: usize, to: usize, flipped: bool) -> String {
    let (fx, fy) = centre(from, flipped);
    let (tx, ty) = centre(to, flipped);
    let (dx, dy) = (tx - fx, ty - fy);
    let length = dx.hypot(dy);
    let (ux, uy) = (dx / length, dy / length);
    // Perpendicular to the arrow.
    let (nx, ny) = (-uy, ux);
    let (bx, by) = (tx - ux * HEAD_LENGTH, ty - uy * HEAD_LENGTH);
    let point = |x: f32, y: f32, side: f32, width: f32| {
        format!(
            "{:.3} {:.3}",
            x + nx * side * width / 2.0,
            y + ny * side * width / 2.0
        )
    };
    format!(
        "M {} L {} L {} L {:.3} {:.3} L {} L {} L {} Z",
        point(fx, fy, 1.0, SHAFT),
        point(bx, by, 1.0, SHAFT),
        point(bx, by, 1.0, HEAD_WIDTH),
        tx,
        ty,
        point(bx, by, -1.0, HEAD_WIDTH),
        point(bx, by, -1.0, SHAFT),
        point(fx, fy, -1.0, SHAFT),
    )
}

/// Arrows for the first moves of the engine's lines, best first. A move
/// that several lines start with is drawn once, as the better line.
pub fn arrows(first_moves: &[&str]) -> Vec<BoardArrow> {
    let mut seen = Vec::new();
    let mut arrows = Vec::new();
    for (rank, uci) in first_moves.iter().enumerate() {
        let Some(squares) = move_squares(uci) else {
            continue;
        };
        if seen.contains(&squares) {
            continue;
        }
        seen.push(squares);
        arrows.push(BoardArrow {
            path: path(squares.0, squares.1, false).into(),
            flipped_path: path(squares.0, squares.1, true).into(),
            best: rank == 0,
        });
    }
    arrows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_uci_squares() {
        assert_eq!(move_squares("e2e4"), Some((52, 36)));
        assert_eq!(move_squares("a7a8q"), Some((8, 0)));
        assert_eq!(move_squares("e1g1"), Some((60, 62)));
        assert_eq!(move_squares("0000"), None);
        assert_eq!(move_squares("e2"), None);
        assert_eq!(move_squares("i2i4"), None);
    }

    #[test]
    fn arrow_runs_from_centre_to_centre() {
        // e2e4: e2's centre is (4.5, 6.5), e4's (4.5, 4.5); the tip is at e4.
        let drawn = path(52, 36, false);
        assert!(drawn.starts_with("M 4.580 6.500 L 4.580 4.920"), "{drawn}");
        assert!(drawn.contains("L 4.500 4.500 L"), "{drawn}");
        assert!(drawn.ends_with('Z'));
        // Flipped, e4 is on the fourth row from the top: (3.5, 3.5).
        assert!(path(52, 36, true).contains("L 3.500 3.500 L"));
    }

    #[test]
    fn repeated_first_moves_draw_once() {
        let drawn = arrows(&["e2e4", "e2e4", "d2d4", "bad"]);
        assert_eq!(drawn.len(), 2);
        assert!(drawn[0].best);
        assert!(!drawn[1].best);
    }
}

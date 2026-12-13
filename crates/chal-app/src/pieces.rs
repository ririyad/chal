// SPDX-License-Identifier: GPL-3.0-or-later
//! Pieces as long-lived sprites, so that the board can slide a piece from
//! its old square to its new one instead of redrawing it in place. Each new
//! position is matched against the sprites already on the board: pieces
//! that stayed keep their sprite, pieces that moved slide, captured pieces
//! vanish and pieces that come back (stepping back over a capture) appear.

/// One sprite as the board draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sprite {
    /// Image name such as `wN`.
    pub code: String,
    /// `BoardView` index (a8 is 0, h1 is 63).
    pub square: usize,
    pub visible: bool,
    /// Slides to its square instead of jumping there.
    pub moving: bool,
}

/// Matches `board` (64 image names, empty for no piece) against `old`
/// sprites and returns the new sprites, in the same slots so that the UI
/// keeps each piece's identity. `animate` is false after a drag, where the
/// piece is already where it was dropped.
pub fn place(old: &[Sprite], board: &[String], animate: bool) -> Vec<Sprite> {
    let mut sprites: Vec<Sprite> = old
        .iter()
        .map(|s| Sprite {
            moving: false,
            ..s.clone()
        })
        .collect();
    let mut placed = vec![false; sprites.len()];
    let mut waiting: Vec<(usize, &str)> = Vec::new();

    // Pieces that did not move keep their sprite.
    for (square, code) in board.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
        match sprites
            .iter()
            .position(|s| s.visible && s.square == square && s.code == *code)
        {
            Some(slot) => placed[slot] = true,
            None => waiting.push((square, code)),
        }
    }

    // Moved pieces slide from the nearest sprite of the same kind; a
    // promoted piece slides from the nearest pawn of its colour.
    let mut appearing = Vec::new();
    for pass in [same_kind as fn(&str, &str) -> bool, promoted_from] {
        for (square, code) in std::mem::take(&mut waiting) {
            let nearest = (0..sprites.len())
                .filter(|&slot| !placed[slot] && sprites[slot].visible)
                .filter(|&slot| pass(&sprites[slot].code, code))
                .min_by_key(|&slot| distance(sprites[slot].square, square));
            match nearest {
                Some(slot) => {
                    placed[slot] = true;
                    sprites[slot].square = square;
                    sprites[slot].code = code.to_owned();
                    sprites[slot].moving = animate;
                }
                None => waiting.push((square, code)),
            }
        }
        appearing = waiting.clone();
    }

    // What is left over vanished (captured); pieces still waiting appear.
    for (slot, sprite) in sprites.iter_mut().enumerate() {
        if !placed[slot] {
            sprite.visible = false;
        }
    }
    for (square, code) in appearing {
        let fresh = Sprite {
            code: code.to_owned(),
            square,
            visible: true,
            moving: false,
        };
        match (0..sprites.len()).find(|&slot| !placed[slot]) {
            Some(slot) => {
                placed[slot] = true;
                sprites[slot] = fresh;
            }
            None => {
                placed.push(true);
                sprites.push(fresh);
            }
        }
    }
    sprites
}

fn same_kind(old: &str, new: &str) -> bool {
    old == new
}

fn promoted_from(old: &str, new: &str) -> bool {
    old.ends_with('P') && old.get(..1) == new.get(..1)
}

fn distance(a: usize, b: usize) -> usize {
    let (ax, ay) = (a % 8, a / 8);
    let (bx, by) = (b % 8, b / 8);
    ax.abs_diff(bx).max(ay.abs_diff(by)) * 8 + ax.abs_diff(bx) + ay.abs_diff(by)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(pieces: &[(usize, &str)]) -> Vec<String> {
        let mut squares = vec![String::new(); 64];
        for (square, code) in pieces {
            squares[*square] = (*code).to_owned();
        }
        squares
    }

    fn at(sprites: &[Sprite], square: usize) -> &Sprite {
        sprites
            .iter()
            .find(|s| s.visible && s.square == square)
            .expect("a sprite on that square")
    }

    // e2 is 52, e4 is 36, d5 is 27, e1 is 60, g1 is 62, h1 is 63, f1 is 61.

    #[test]
    fn first_placement_appears_without_sliding() {
        let sprites = place(&[], &board(&[(60, "wK"), (52, "wP")]), true);
        assert_eq!(sprites.len(), 2);
        assert!(sprites.iter().all(|s| s.visible && !s.moving));
    }

    #[test]
    fn a_move_slides_the_same_sprite() {
        let before = place(&[], &board(&[(60, "wK"), (52, "wP")]), true);
        let after = place(&before, &board(&[(60, "wK"), (36, "wP")]), true);
        let pawn_slot = before.iter().position(|s| s.square == 52).unwrap();
        assert_eq!(after[pawn_slot].square, 36);
        assert!(after[pawn_slot].moving);
        assert!(!at(&after, 60).moving);
    }

    #[test]
    fn a_drag_does_not_slide() {
        let before = place(&[], &board(&[(52, "wP")]), true);
        let after = place(&before, &board(&[(36, "wP")]), false);
        assert!(!after[0].moving);
        assert_eq!(after[0].square, 36);
    }

    #[test]
    fn a_capture_hides_the_taken_piece_and_stepping_back_shows_it() {
        let start = board(&[(36, "wP"), (27, "bP")]);
        let before = place(&[], &start, true);
        let after = place(&before, &board(&[(27, "wP")]), true);
        assert_eq!(after.iter().filter(|s| s.visible).count(), 1);
        assert!(at(&after, 27).moving);
        assert_eq!(at(&after, 27).code, "wP");

        let back = place(&after, &start, true);
        assert!(at(&back, 36).moving, "the pawn slides back");
        assert!(!at(&back, 27).moving, "the taken pawn reappears in place");
        assert_eq!(back.len(), 2, "slots are reused");
    }

    #[test]
    fn castling_slides_king_and_rook() {
        let before = place(&[], &board(&[(60, "wK"), (63, "wR")]), true);
        let after = place(&before, &board(&[(62, "wK"), (61, "wR")]), true);
        assert!(at(&after, 62).moving && at(&after, 61).moving);
    }

    #[test]
    fn promotion_slides_the_pawn_and_becomes_a_queen() {
        let before = place(&[], &board(&[(9, "wP")]), true);
        let after = place(&before, &board(&[(1, "wQ")]), true);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].code, "wQ");
        assert!(after[0].moving);
    }

    #[test]
    fn the_nearest_of_two_like_pieces_moves() {
        // Knights on b1 (57) and g1 (62); Nf3 (45).
        let before = place(&[], &board(&[(57, "wN"), (62, "wN")]), true);
        let after = place(&before, &board(&[(57, "wN"), (45, "wN")]), true);
        let g1 = before.iter().position(|s| s.square == 62).unwrap();
        assert_eq!(after[g1].square, 45);
    }
}

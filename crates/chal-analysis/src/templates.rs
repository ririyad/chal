// SPDX-License-Identifier: GPL-3.0-or-later
//! All the wording of move explanations, kept in one place so it can be
//! improved without touching the rules in [`crate::facts`].

use chal_core::{Color, Role, Square};

use crate::facts::{Castle, MoveFacts};
use crate::mistakes::MistakeFacts;
use crate::tactics::Tactic;

/// One or two plain-English sentences: what the move did, then what it
/// changed.
pub fn explain(facts: &MoveFacts) -> String {
    let mut text = what_it_did(facts);
    text.push('.');
    if let Some(tactic) = facts.tactics.first() {
        text.push(' ');
        text.push_str(&tactic_sentence(tactic));
        text.push('.');
    }
    if let Some(change) = what_it_changed(facts) {
        text.push(' ');
        text.push_str(&change);
        text.push('.');
    }
    text
}

/// What the review adds for an inaccuracy, mistake or blunder: what the
/// opponent can now do, and what was better and why.
pub fn explain_mistake(m: &MistakeFacts) -> String {
    let opponent = colour(!m.mover);
    let mut sentences = Vec::new();
    if let (Some(n), Some((best, _))) = (m.missed_mate, &m.best) {
        sentences.push(format!("This misses {}, starting with {best}", mate_in(n)));
    }
    if let Some(n) = m.opponent_mate {
        match &m.refutation {
            Some((reply, _)) if n == 1 => {
                sentences.push(format!("Now {opponent} mates with {reply}"));
            }
            Some((reply, _)) => sentences.push(format!(
                "Now {opponent} has {}, starting with {reply}",
                mate_in(n)
            )),
            None => sentences.push(format!("Now {opponent} has {}", mate_in(n))),
        }
    } else if let Some((reply, facts)) = &m.refutation {
        sentences.push(format!(
            "{opponent}'s best answer is {reply}{}",
            reply_reason(facts)
        ));
    }
    if let (None, Some((best, facts))) = (m.missed_mate, &m.best) {
        sentences.push(format!("Better was {best}{}", best_reason(facts, m)));
    }
    sentences
        .into_iter()
        .map(|sentence| sentence + ".")
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the review adds for a brilliant move: the sacrifice it makes.
pub fn explain_brilliant(facts: &MoveFacts) -> String {
    let given: Vec<_> = facts
        .hanging
        .iter()
        .copied()
        .filter(|&(role, _)| role != Role::Pawn)
        .collect();
    format!(
        "A brilliant sacrifice: it offers {}, and the engine says that is sound.",
        pieces(&given)
    )
}

/// What the review adds for a great move.
pub fn explain_great() -> String {
    "A great find: this was the only good move, and every other move would have been a mistake."
        .to_owned()
}

/// "This forks the king on e8 and the rook on a8", for the move played.
fn tactic_sentence(tactic: &Tactic) -> String {
    match tactic {
        Tactic::BackRankMate => "It is a back-rank mate".to_owned(),
        other => format!("This {}", tactic_phrase(other, false)),
    }
}

/// The tactic as a verb phrase: "forks the king on e8 and ...", or with
/// `participle`, "forking the king on e8 and ...".
fn tactic_phrase(tactic: &Tactic, participle: bool) -> String {
    let verb = |finite: &str, ing: &str| {
        if participle {
            ing.to_owned()
        } else {
            finite.to_owned()
        }
    };
    let piece = |(role, sq): &(Role, Square)| format!("the {} on {sq}", name(*role));
    match tactic {
        Tactic::Fork { targets } => format!("{} {}", verb("forks", "forking"), pieces(targets)),
        Tactic::Pin { pinned, behind } => format!(
            "{} {} to {}",
            verb("pins", "pinning"),
            piece(pinned),
            piece(behind)
        ),
        Tactic::Skewer { front, behind } => format!(
            "{} {}, with {} behind it",
            verb("skewers", "skewering"),
            piece(front),
            piece(behind)
        ),
        Tactic::Discovered { attacker, target } if target.0 == Role::King => format!(
            "{} a check from {}",
            verb("uncovers", "uncovering"),
            piece(attacker)
        ),
        Tactic::Discovered { attacker, target } => format!(
            "{} an attack by {} on {}",
            verb("uncovers", "uncovering"),
            piece(attacker),
            piece(target)
        ),
        Tactic::BackRankMate => verb("mates on the back rank", "mating on the back rank"),
    }
}

fn mate_in(moves: u32) -> String {
    if moves == 1 {
        "mate in one".to_owned()
    } else {
        format!("mate in {moves}")
    }
}

/// Why the opponent's answer hurts.
fn reply_reason(f: &MoveFacts) -> String {
    if let Some(taken) = f.captured {
        format!(", winning the {} on {}", name(taken), f.to)
    } else if let Some(tactic) = f.tactics.first() {
        format!(", {}", tactic_phrase(tactic, true))
    } else if let Some((role, sq)) = f.threatens.first() {
        let check = if f.check { " with check" } else { "" };
        format!(", attacking the {} on {sq}{check}", name(*role))
    } else if f.check {
        ", with check".to_owned()
    } else {
        String::new()
    }
}

/// Why the engine's move was better.
fn best_reason(f: &MoveFacts, m: &MistakeFacts) -> String {
    if f.mate {
        ", which is checkmate".to_owned()
    } else if let Some(taken) = f.captured {
        format!(", taking the {} on {}", name(taken), f.to)
    } else if let Some(tactic) = f.tactics.first() {
        format!(", {}", tactic_phrase(tactic, true))
    } else if m.opponent_mate.is_some() {
        ", which stops the mate".to_owned()
    } else if m.played_hangs && f.hanging.is_empty() {
        ", which keeps every piece protected".to_owned()
    } else if let Some((role, sq)) = f.threatens.first() {
        format!(", attacking the {} on {sq}", name(*role))
    } else if f.castled.is_some() {
        ", castling the king to safety".to_owned()
    } else if f.develops {
        format!(", developing the {}", name(f.piece))
    } else {
        String::new()
    }
}

fn what_it_did(f: &MoveFacts) -> String {
    if let Some(side) = f.castled {
        let side = match side {
            Castle::Kingside => "kingside",
            Castle::Queenside => "queenside",
        };
        return with_check(format!("Castles {side}, bringing the king to safety"), f);
    }
    let mut text = if let Some(promoted) = f.promotion {
        match f.captured {
            Some(taken) => format!(
                "Takes the {} on {} and promotes to a {}",
                name(taken),
                f.to,
                name(promoted)
            ),
            None => format!("Promotes the pawn on {} to a {}", f.to, name(promoted)),
        }
    } else if let Some(taken) = f.captured {
        format!(
            "The {} takes the {} on {}",
            name(f.piece),
            name(taken),
            f.to
        )
    } else if f.develops {
        format!("Develops the {} to {}", name(f.piece), f.to)
    } else if let Some(target) = f.pawn_break {
        format!(
            "Pushes the pawn to {}, striking at the pawn on {target}",
            f.to
        )
    } else if f.piece == Role::Pawn {
        format!("Pushes the pawn to {}", f.to)
    } else {
        format!("Moves the {} to {}", name(f.piece), f.to)
    };
    // A tactic sentence names the targets instead.
    if !f.threatens.is_empty() && f.tactics.is_empty() {
        text.push_str(" and attacks ");
        text.push_str(&pieces(&f.threatens));
    }
    with_check(text, f)
}

fn with_check(mut text: String, f: &MoveFacts) -> String {
    if f.mate {
        text.push_str(", giving checkmate");
    } else if f.check {
        text.push_str(", with check");
    } else if f.stalemate {
        text.push_str(". It is stalemate, so the game is drawn");
    }
    text
}

fn what_it_changed(f: &MoveFacts) -> Option<String> {
    if f.mate || f.stalemate {
        return None;
    }
    let mut clauses = Vec::new();
    if f.material_after != f.material_before {
        clauses.push(material(f.material_after));
    }
    if !f.new_passed_pawns.is_empty() {
        clauses.push(passed(&f.new_passed_pawns));
    }
    let mut text = clauses.join(", and ");
    if !f.hanging.is_empty() {
        let verb = if f.hanging.len() == 1 { "is" } else { "are" };
        let hanging = format!("{} {verb} left hanging", pieces(&f.hanging));
        text = if text.is_empty() {
            capitalise(&hanging)
        } else {
            format!("{text}, but {hanging}")
        };
    }
    (!text.is_empty()).then_some(text)
}

fn material(balance: i32) -> String {
    let side = if balance > 0 {
        Color::White
    } else {
        Color::Black
    };
    match balance.unsigned_abs() {
        0 => "Material is level".to_owned(),
        1 => format!("{} is now a pawn up", colour(side)),
        n => format!("{} is now {n} points of material up", colour(side)),
    }
}

fn passed(squares: &[Square]) -> String {
    let list = squares.iter().map(ToString::to_string).collect::<Vec<_>>();
    match list.as_slice() {
        [one] => format!("the pawn on {one} is now passed"),
        _ => format!("the pawns on {} are now passed", and_list(&list)),
    }
}

fn pieces(list: &[(Role, Square)]) -> String {
    let named = list
        .iter()
        .map(|(role, sq)| format!("the {} on {sq}", name(*role)))
        .collect::<Vec<_>>();
    and_list(&named)
}

fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn colour(colour: Color) -> &'static str {
    match colour {
        Color::White => "White",
        Color::Black => "Black",
    }
}

fn name(role: Role) -> &'static str {
    match role {
        Role::Pawn => "pawn",
        Role::Knight => "knight",
        Role::Bishop => "bishop",
        Role::Rook => "rook",
        Role::Queen => "queen",
        Role::King => "king",
    }
}

#[cfg(test)]
mod tests {
    use chal_core::Position;

    use crate::explain_move;

    fn explain(fen: &str, san: &str) -> String {
        let position = if fen.is_empty() {
            Position::start()
        } else {
            Position::from_fen(fen).unwrap()
        };
        explain_move(&position, san).unwrap()
    }

    #[test]
    fn quiet_moves() {
        assert_eq!(explain("", "Nf3"), "Develops the knight to f3.");
        assert_eq!(explain("", "e4"), "Pushes the pawn to e4.");
        assert_eq!(
            explain(
                "rnbqkbnr/pppp1ppp/4p3/8/3PP3/8/PPP2PPP/RNBQKBNR b KQkq - 0 2",
                "d5"
            ),
            "Pushes the pawn to d5, striking at the pawn on e4."
        );
    }

    #[test]
    fn castling() {
        assert_eq!(
            explain(
                "r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 4 4",
                "O-O"
            ),
            "Castles kingside, bringing the king to safety."
        );
    }

    #[test]
    fn captures_and_material() {
        assert_eq!(
            explain(
                "rnbqkbnr/ppp1pppp/8/3p4/4P3/8/PPPP1PPP/RNBQKBNR w KQkq d6 0 2",
                "exd5"
            ),
            "The pawn takes the pawn on d5. White is now a pawn up."
        );
        assert_eq!(
            explain(
                "rnbqkbnr/ppp2ppp/3p4/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 0 3",
                "Nxe5"
            ),
            "The knight takes the pawn on e5. White is now a pawn up, \
             but the knight on e5 is left hanging."
        );
    }

    #[test]
    fn hanging_and_threats() {
        assert_eq!(
            explain(
                "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3",
                "Nh4"
            ),
            "Moves the knight to h4. The knight on h4 is left hanging."
        );
        assert_eq!(
            explain("r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1", "Nc7+"),
            "Moves the knight to c7, with check. \
             This forks the king on e8 and the rook on a8."
        );
    }

    #[test]
    fn endings() {
        assert_eq!(
            explain(
                "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4",
                "Qxf7#"
            ),
            "The queen takes the pawn on f7, giving checkmate."
        );
        assert_eq!(
            explain("7k/8/6Q1/8/8/8/8/K7 w - - 0 1", "Qf7"),
            "Moves the queen to f7. It is stalemate, so the game is drawn."
        );
        assert_eq!(
            explain("4k3/1P6/8/8/8/8/8/4K3 w - - 0 1", "b8=Q+"),
            "Promotes the pawn on b8 to a queen, with check. White is now 9 points of material up."
        );
    }

    #[test]
    fn mistakes() {
        use crate::facts::move_facts;
        use crate::mistakes::MistakeFacts;
        use crate::{Classification, templates::explain_mistake};
        use chal_core::Color;

        let start =
            Position::from_fen("r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3")
                .unwrap();
        let (after, _) = start.play_san("Nh4").unwrap();
        let mut m = MistakeFacts {
            classification: Classification::Blunder,
            mover: Color::White,
            missed_mate: None,
            opponent_mate: None,
            refutation: Some(("Qxh4".into(), move_facts(&after, "Qxh4").unwrap())),
            best: Some(("Bb5".into(), move_facts(&start, "Bb5").unwrap())),
            played_hangs: true,
        };
        assert_eq!(
            explain_mistake(&m),
            "Black's best answer is Qxh4, winning the knight on h4. \
             Better was Bb5, which keeps every piece protected."
        );
        m.opponent_mate = Some(1);
        assert_eq!(
            explain_mistake(&m),
            "Now Black mates with Qxh4. Better was Bb5, which stops the mate."
        );
        m.opponent_mate = Some(2);
        m.missed_mate = Some(1);
        assert_eq!(
            explain_mistake(&m),
            "This misses mate in one, starting with Bb5. \
             Now Black has mate in 2, starting with Qxh4."
        );
    }

    #[test]
    fn brilliant_and_great() {
        use crate::facts::move_facts;
        use crate::templates::{explain_brilliant, explain_great};

        // Legal's mate: Nxe5 offers the queen to Bxd1.
        let before = Position::from_fen(
            "rn1qkbnr/ppp2p1p/3p2p1/4p3/2B1P1b1/2N2N2/PPPP1PPP/R1BQK2R w KQkq - 0 5",
        )
        .unwrap();
        let facts = move_facts(&before, "Nxe5").unwrap();
        assert_eq!(
            explain_brilliant(&facts),
            "A brilliant sacrifice: it offers the queen on d1 and the knight on e5, \
             and the engine says that is sound."
        );
        assert!(explain_great().starts_with("A great find"));
    }

    #[test]
    fn tactics() {
        assert_eq!(
            explain("4k3/8/2n5/8/8/8/8/4KB2 w - - 0 1", "Bb5"),
            "Develops the bishop to b5. This pins the knight on c6 to the king on e8."
        );
        assert_eq!(
            explain("4r3/8/8/4k3/8/8/8/R5K1 w - - 0 1", "Re1+"),
            "Moves the rook to e1, with check. \
             This skewers the king on e5, with the rook on e8 behind it."
        );
        assert_eq!(
            explain("3k4/8/8/8/3N4/8/8/3R2K1 w - - 0 1", "Nb5"),
            "Moves the knight to b5, with check. This uncovers a check from the rook on d1."
        );
        assert_eq!(
            explain("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1", "Ra8#"),
            "Moves the rook to a8, giving checkmate. It is a back-rank mate."
        );
    }

    #[test]
    fn passed_pawn() {
        assert_eq!(
            explain("4k3/8/8/2p5/1P6/8/8/4K3 w - - 0 1", "bxc5"),
            "The pawn takes the pawn on c5. White is now a pawn up, \
             and the pawn on c5 is now passed."
        );
    }
}

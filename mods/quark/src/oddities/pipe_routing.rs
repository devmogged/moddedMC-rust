//! Quark 4.1-489 PipeBlockEntity connection and target-face rules.
//! World inspection and item transactions are deliberately supplied by the caller.

use crate::chorus_generation::JavaRandom;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Face {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Face {
    const ALL: [Self; 6] = [
        Self::Down,
        Self::Up,
        Self::North,
        Self::South,
        Self::West,
        Self::East,
    ];
    const HORIZONTAL: [Self; 4] = [Self::North, Self::South, Self::West, Self::East];

    fn opposite(self) -> Self {
        Self::ALL[self as usize ^ 1]
    }

    fn axis(self) -> u8 {
        self as u8 / 2
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Connection {
    None,
    Pipe,
    Opening,
    Terminal,
    TerminalOffset,
}

impl Connection {
    fn solid(self) -> bool {
        matches!(self, Self::Pipe | Self::Terminal | Self::TerminalOffset)
    }
}

/// Open ends exist only opposite a solid connection on an otherwise straight axis.
/// Inspect direct neighbors first; inferred openings must never create more openings.
fn connections(direct: [Connection; 6]) -> [Connection; 6] {
    std::array::from_fn(|index| {
        let face = Face::ALL[index];
        if direct[index] != Connection::None {
            return direct[index];
        }
        if direct[face.opposite() as usize].solid()
            && !Face::ALL
                .iter()
                .any(|other| other.axis() != face.axis() && direct[*other as usize].solid())
        {
            Connection::Opening
        } else {
            Connection::None
        }
    })
}

/// Mirrors getTargetFace, including Java's seeded shuffle and its seed consumption.
/// `fits` checks the target neighbor through the opposite of the offered face.
fn target_face(
    incoming: Face,
    backlogged: Option<Face>,
    seed: &mut i64,
    mut fits: impl FnMut(Face) -> bool,
) -> Option<Face> {
    let mut eligible = |face| incoming != face && backlogged != Some(face) && fits(face);
    if eligible(Face::Down) {
        return Some(Face::Down);
    }
    let opposite = if incoming.axis() != Face::Down.axis() {
        let opposite = incoming.opposite();
        if eligible(opposite) {
            return Some(opposite);
        }
        opposite
    } else {
        incoming
    };
    let mut sides: Vec<_> = Face::HORIZONTAL
        .into_iter()
        .filter(|&face| face != incoming && face != opposite)
        .collect();
    let mut rng = JavaRandom::new(*seed);
    *seed = rng.next_long();
    for index in (1..sides.len()).rev() {
        let other = rng.next_int((index + 1) as i32) as usize;
        sides.swap(index, other);
    }
    for face in sides {
        if eligible(face) {
            return Some(face);
        }
    }
    if eligible(Face::Up) {
        return Some(Face::Up);
    }
    backlogged
}

#[test]
fn straight_end_opens_but_junction_does_not() {
    use Connection::{None, Opening, Pipe, Terminal, TerminalOffset};
    assert_eq!(
        connections([None, None, None, None, Pipe, None]),
        [None, None, None, None, Pipe, Opening]
    );
    assert_eq!(
        connections([None, None, TerminalOffset, None, Pipe, None]),
        [None, None, TerminalOffset, None, Pipe, None]
    );
    assert_eq!(
        connections([Terminal, None, None, None, None, None]),
        [Terminal, Opening, None, None, None, None]
    );
    assert_eq!(connections([None; 6]), [None; 6]);
}

#[test]
fn gravity_then_straight_do_not_consume_the_seed() {
    let mut seed = 42;
    assert_eq!(
        target_face(Face::West, None, &mut seed, |_| true),
        Some(Face::Down)
    );
    assert_eq!(
        target_face(Face::West, None, &mut seed, |face| face != Face::Down),
        Some(Face::East)
    );
    assert_eq!(seed, 42);
}

#[test]
fn shuffled_turns_precede_up_and_advance_the_java_seed() {
    let mut seed = 42;
    assert_eq!(
        target_face(Face::West, Some(Face::Down), &mut seed, |face| matches!(
            face,
            Face::North | Face::Up
        )),
        Some(Face::North)
    );
    assert_eq!(seed, -5025562857975149833);
    assert_eq!(
        target_face(Face::Down, None, &mut seed, |face| face == Face::Up),
        Some(Face::Up)
    );
    assert_ne!(seed, -5025562857975149833);
}

#[test]
fn excludes_incoming_and_backlog_then_returns_backlog_or_ejects() {
    let mut seed = 0;
    assert_eq!(
        target_face(Face::North, Some(Face::South), &mut seed, |face| matches!(
            face,
            Face::North | Face::South
        )),
        Some(Face::South)
    );
    assert_eq!(
        target_face(Face::North, None, &mut seed, |face| face == Face::North),
        None
    );
}

//! Quark 4.1-489 PipeBlockEntity connection and target-face rules.
//! World inspection and item transactions are deliberately supplied by the caller.

use crate::chorus_generation::JavaRandom;
use fastnbt::Value;
use std::collections::HashMap;

pub(crate) mod runtime;

type Compound = HashMap<String, Value>;

fn stack_remainder(stack: &Compound, accepted: i32) -> Option<Option<Compound>> {
    let Value::Int(total) = stack.get("count")? else {
        return None;
    };
    let left = total.checked_sub(accepted)?;
    if accepted < 0 || left < 0 {
        return None;
    }
    if left == 0 {
        return Some(None);
    }
    let mut remaining = stack.clone();
    remaining.insert("count".into(), Value::Int(left));
    Some(Some(remaining))
}

/// The host plans only whole-stack inserts. Find the largest accepted prefix
/// against one immutable target image, retaining every other stack field.
fn accepted_prefix(
    stack: &Compound,
    mut plan: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> Option<(i32, Vec<u8>)> {
    let Value::Int(total) = stack.get("count")? else {
        return None;
    };
    if *total <= 0 {
        return None;
    }
    if let Some(image) = plan(&fastnbt::to_bytes(stack).ok()?) {
        return Some((*total, image));
    }
    let (mut low, mut high) = (1, total - 1);
    let mut best = None;
    let mut offered = stack.clone();
    while low <= high {
        let count = low + (high - low) / 2;
        offered.insert("count".into(), Value::Int(count));
        if let Some(image) = plan(&fastnbt::to_bytes(&offered).ok()?) {
            best = Some((count, image));
            low = count + 1;
        } else {
            high = count - 1;
        }
    }
    best
}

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

    fn from_ordinal(ordinal: i32) -> Option<Self> {
        Self::ALL.get(usize::try_from(ordinal).ok()?).copied()
    }

    fn step(self) -> [i32; 3] {
        match self {
            Self::Down => [0, -1, 0],
            Self::Up => [0, 1, 0],
            Self::North => [0, 0, -1],
            Self::South => [0, 0, 1],
            Self::West => [-1, 0, 0],
            Self::East => [1, 0, 0],
        }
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

/// The exact released stack compound accompanies the transit metadata. Unknown
/// components must survive a hop, a partial insertion, and a save/reload.
#[derive(Clone, Debug, PartialEq)]
struct Transit {
    stack: Compound,
    ticks: i32,
    incoming: Face,
    outgoing: Face,
    backlog: Option<Face>,
    seed: i64,
    age: i32,
    last_tick: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    Waiting,
    Transfer(Face),
    Eject(Face),
}

impl Transit {
    fn new(stack: Compound, incoming: Face, seed: i64, time: i64) -> Option<Self> {
        if !matches!(stack.get("id"), Some(Value::String(id)) if !id.is_empty() && id != "minecraft:air")
            || !matches!(stack.get("count"), Some(Value::Int(count)) if *count > 0)
        {
            return None;
        }
        Some(Self {
            stack,
            ticks: 0,
            incoming,
            outgoing: incoming,
            backlog: None,
            seed,
            age: 0,
            last_tick: Some(time),
        })
    }

    /// Advance at most once per world tick. The host must settle Transfer/Eject
    /// with the source debit in one transaction; the original image stays
    /// authoritative if that transaction rejects.
    fn advance(
        &mut self,
        time: i64,
        effective_speed: i32,
        fits: impl FnMut(Face) -> bool,
    ) -> Progress {
        if self.last_tick != Some(time) {
            self.last_tick = Some(time);
            self.ticks = self.ticks.wrapping_add(1);
            self.age = self.age.wrapping_add(1);
            if self.ticks == effective_speed / 2 - 1 {
                let Some(outgoing) = target_face(self.incoming, self.backlog, &mut self.seed, fits)
                else {
                    return Progress::Eject(self.outgoing);
                };
                self.outgoing = outgoing;
            }
        }
        if self.ticks >= effective_speed {
            Progress::Transfer(self.outgoing)
        } else {
            Progress::Waiting
        }
    }

    /// A successful pipe-to-pipe hop cannot tick again on the receiver this tick.
    fn hop(&self, time: i64) -> Self {
        Self {
            ticks: 0,
            incoming: self.outgoing.opposite(),
            outgoing: self.outgoing.opposite(),
            backlog: None,
            last_tick: Some(time),
            ..self.clone()
        }
    }

    /// Failed output, or its exact remaining stack after a partial insertion.
    /// The old incoming side is the release's backlogged fallback.
    fn bounce(&self, remaining: Compound, time: i64) -> Option<Self> {
        let mut next = Self::new(remaining, self.outgoing, self.seed, time)?;
        next.age = self.age;
        next.backlog = Some(self.incoming);
        Some(next)
    }

    fn write(&self) -> Compound {
        let mut fields = self.stack.clone();
        fields.insert("ticksInPipe".into(), Value::Int(self.ticks));
        fields.insert("incomingFace".into(), Value::Int(self.incoming as i32));
        fields.insert("outgoingFace".into(), Value::Int(self.outgoing as i32));
        fields.insert(
            "backloggedFace".into(),
            Value::Int(self.backlog.map_or(-1, |face| face as i32)),
        );
        fields.insert("rngSeed".into(), Value::Long(self.seed));
        fields.insert("timeInWorld".into(), Value::Int(self.age));
        if let Some(time) = self.last_tick {
            fields.insert("moddedmc:last_tick".into(), Value::Long(time));
        }
        fields
    }

    fn read(mut fields: Compound) -> Option<Self> {
        fn take_int(fields: &mut Compound, key: &str) -> Option<i32> {
            match fields.remove(key)? {
                Value::Int(value) => Some(value),
                _ => None,
            }
        }
        let ticks = take_int(&mut fields, "ticksInPipe")?;
        if ticks < 0 {
            return None;
        }
        let incoming = Face::from_ordinal(take_int(&mut fields, "incomingFace")?)?;
        let outgoing = Face::from_ordinal(take_int(&mut fields, "outgoingFace")?)?;
        let backlog = match take_int(&mut fields, "backloggedFace")? {
            -1 => None,
            ordinal => Some(Face::from_ordinal(ordinal)?),
        };
        let Value::Long(seed) = fields.remove("rngSeed")? else {
            return None;
        };
        let age = take_int(&mut fields, "timeInWorld")?;
        let last_tick = match fields.remove("moddedmc:last_tick") {
            None => None,
            Some(Value::Long(time)) => Some(time),
            _ => return None,
        };
        let mut transit = Self::new(fields, incoming, seed, 0)?;
        transit.ticks = ticks;
        transit.outgoing = outgoing;
        transit.backlog = backlog;
        transit.age = age;
        transit.last_tick = last_tick;
        Some(transit)
    }
}

/// A complete saved pipe image; malformed data fails closed instead of erasing
/// the remaining contents. Preserve any metadata outside the released list.
#[derive(Clone, Debug, PartialEq)]
struct PipeState {
    root: Compound,
    items: Vec<Transit>,
}

impl PipeState {
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut root: Compound = fastnbt::from_bytes(bytes).ok()?;
        let items = match root.remove("pipeItems") {
            None => Vec::new(),
            Some(Value::List(items)) => items
                .into_iter()
                .map(|entry| {
                    let Value::Compound(fields) = entry else {
                        return None;
                    };
                    Transit::read(fields)
                })
                .collect::<Option<Vec<_>>>()?,
            _ => return None,
        };
        Some(Self { root, items })
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        let mut root = self.root.clone();
        root.insert(
            "pipeItems".into(),
            Value::List(
                self.items
                    .iter()
                    .map(|item| Value::Compound(item.write()))
                    .collect(),
            ),
        );
        fastnbt::to_bytes(&root).ok()
    }

    fn comparator(&self) -> u8 {
        self.items.len().min(15) as u8
    }

    fn overloaded(&self, max_items: usize) -> bool {
        max_items != 0 && self.items.len() > max_items
    }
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

#[cfg(test)]
fn marked_stack(count: i32) -> Compound {
    fastnbt::from_bytes(
        &fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:diamond", "count": count,
            "components": {"minecraft:custom_data": {"marker": 91i32}}
        }))
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn exact_transit_ticks_route_then_hop_without_double_advance() {
    let stack = marked_stack(7);
    let mut item = Transit::new(stack.clone(), Face::West, 42, 100).unwrap();
    assert_eq!(
        item.advance(100, 10, |_| panic!("same tick")),
        Progress::Waiting
    );
    for tick in 101..104 {
        assert_eq!(
            item.advance(tick, 10, |_| panic!("early route")),
            Progress::Waiting
        );
    }
    assert_eq!(
        item.advance(104, 10, |face| face == Face::East),
        Progress::Waiting
    );
    assert_eq!(item.outgoing, Face::East);
    for tick in 105..110 {
        assert_eq!(
            item.advance(tick, 10, |_| panic!("second route")),
            Progress::Waiting
        );
    }
    assert_eq!(
        item.advance(110, 10, |_| false),
        Progress::Transfer(Face::East)
    );
    let mut next = item.hop(110);
    assert_eq!(next.stack, stack);
    assert_eq!(next.age, 10);
    assert_eq!(next.incoming, Face::West);
    assert_eq!(next.advance(110, 10, |_| false), Progress::Waiting);
    assert_eq!(next.ticks, 0);
    assert_eq!(next.advance(111, 10, |_| false), Progress::Waiting);
    assert_eq!(next.ticks, 1);
}

#[test]
fn blocked_route_ejects_at_midpoint_and_partial_remainder_bounces() {
    let mut item = Transit::new(marked_stack(7), Face::West, 42, 0).unwrap();
    for tick in 1..4 {
        assert_eq!(item.advance(tick, 10, |_| false), Progress::Waiting);
    }
    assert_eq!(item.advance(4, 10, |_| false), Progress::Eject(Face::West));
    item.outgoing = Face::East;
    let bounced = item.bounce(marked_stack(3), 4).unwrap();
    assert_eq!(bounced.incoming, Face::East);
    assert_eq!(bounced.backlog, Some(Face::West));
    assert_eq!(bounced.stack, marked_stack(3));
    assert_eq!(bounced.age, 4);
    assert_eq!(bounced.ticks, 0);
}

#[test]
fn container_plan_accepts_largest_prefix_and_bounces_exact_remainder() {
    let stack = marked_stack(7);
    let (accepted, image) = accepted_prefix(&stack, |offered| {
        let candidate: Compound = fastnbt::from_bytes(offered).unwrap();
        let Value::Int(count) = candidate["count"] else {
            panic!("count")
        };
        assert_eq!(candidate, marked_stack(count));
        (count <= 3).then(|| offered.to_vec())
    })
    .unwrap();
    assert_eq!(accepted, 3);
    assert_eq!(
        fastnbt::from_bytes::<Compound>(&image).unwrap(),
        marked_stack(3)
    );
    let remaining = stack_remainder(&stack, accepted).unwrap().unwrap();
    let mut item = Transit::new(stack.clone(), Face::West, 42, 0).unwrap();
    item.outgoing = Face::East;
    assert_eq!(item.bounce(remaining, 10).unwrap().stack, marked_stack(4));
    assert_eq!(stack_remainder(&stack, 7), Some(None));
    assert!(stack_remainder(&stack, 8).is_none());
    assert!(accepted_prefix(&stack, |_| None).is_none());
}

#[test]
fn saved_image_preserves_components_and_rejects_corrupt_faces() {
    let mut state =
        PipeState::read(&fastnbt::to_bytes(&fastnbt::nbt!({"name": "pipe"})).unwrap()).unwrap();
    let mut item = Transit::new(marked_stack(2), Face::Down, -12, 7).unwrap();
    item.advance(8, 10, |_| false);
    state.items.resize(17, item.clone());
    assert_eq!(state.comparator(), 15);
    assert!(state.overloaded(16));
    assert!(!state.overloaded(0));
    assert!(!state.overloaded(17));
    assert_eq!(PipeState::read(&state.bytes().unwrap()), Some(state));
    let mut corrupt = item.write();
    corrupt.insert("incomingFace".into(), Value::Int(6));
    assert!(Transit::read(corrupt).is_none());
}

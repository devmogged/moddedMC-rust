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

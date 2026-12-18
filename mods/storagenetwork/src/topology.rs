//! Loaded-only Simple Storage Network graph. A cable carries connectivity, while link cables
//! expose only their facing inventory. Never scan arbitrary neighboring chests: that would
//! bypass the link-cable contract and double-count inventories.

use crate::receiver::Address;
use moddedmc_api::{
    Pos,
    content::{Content, World, loaded_worlds},
};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

pub const MAX_NODES: usize = 4096;
pub const FACES: [(i32, i32, i32); 6] = [
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
    (-1, 0, 0),
    (1, 0, 0),
];

/// All chest-family blocks handled by Pumpkin's vanilla double-inventory
/// combiner in Java 26.3. Different copper oxidation/wax variants cannot pair.
const PAIRED_CHESTS: [&str; 10] = [
    "minecraft:chest",
    "minecraft:trapped_chest",
    "minecraft:copper_chest",
    "minecraft:exposed_copper_chest",
    "minecraft:weathered_copper_chest",
    "minecraft:oxidized_copper_chest",
    "minecraft:waxed_copper_chest",
    "minecraft:waxed_exposed_copper_chest",
    "minecraft:waxed_weathered_copper_chest",
    "minecraft:waxed_oxidized_copper_chest",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Root,
    Cable,
    Request,
    Link,
    Import,
    Export,
    Process,
    Collector,
    Cradle,
    Receiver,
}

impl Role {
    pub const fn endpoint(self) -> bool {
        matches!(
            self,
            Self::Link | Self::Import | Self::Export | Self::Process
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub role: Role,
    /// In NeoForge direction order: down, up, north, south, west, east.
    pub face: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub cable: Pos,
    /// Actual adjacent block whose sided handler was admitted.
    pub target: Pos,
    /// Canonical backing inventory identity, not a handler address.
    pub backing: Pos,
    /// Which side of the target inventory the cable touches.
    pub face: u8,
    pub role: Role,
}

impl Endpoint {
    /// External links always point to a neighbor. A Cradle owns its own storage.
    pub fn is_cradle(self) -> bool {
        self.role == Role::Link && self.cable == self.target
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    MissingTerminal,
    MissingRoot,
    MultipleRoots,
    TooLarge,
}

pub struct Network {
    /// Dimension in which the graph walk started. A remote menu can be
    /// open in a different world, including one with a Receiver of its own.
    pub origin: String,
    pub root: Address,
    pub local: Segment,
    pub remote: BTreeMap<String, Segment>,
}

/// A borrowed link keeps its storage dimension with the endpoint. Equal
/// coordinates in two worlds must never alias one another.
#[derive(Clone, Copy)]
pub struct Link<'a> {
    pub dimension: Option<&'a str>,
    pub endpoint: Endpoint,
    pub filter: Option<&'a crate::filter::Filter>,
}

pub fn with_storage<R>(
    world: World<'_>,
    dimension: Option<&str>,
    visit: impl FnOnce(World<'_>) -> R,
) -> Option<R> {
    match dimension {
        None => Some(visit(world)),
        Some(id) => loaded_worlds::require().ok()?.with_world(id, visit),
    }
}

impl Network {
    pub fn links(&self, viewer: World<'_>) -> Vec<Link<'_>> {
        let here = viewer.dimension_id();
        let mut links: Vec<_> = self
            .local
            .links((here != Some(self.origin.as_str())).then_some(self.origin.as_str()))
            .collect();
        if !self.remote.is_empty() {
            for (dimension, segment) in &self.remote {
                links.extend(
                    segment.links((here != Some(dimension.as_str())).then_some(dimension.as_str())),
                );
            }
            // Stable ties keep local storage first, then dimensions by ID.
            links.sort_by_key(|link| std::cmp::Reverse(link.filter.map_or(0, |f| f.priority)));
        }
        links
    }
}

#[derive(Default)]
pub struct Segment {
    pub nodes: HashMap<Pos, Node>,
    pub endpoints: Vec<Endpoint>,
    pub filters: HashMap<Pos, crate::filter::Filter>,
    /// An attached link could not be read. Other links can still accept
    /// items, but callers must not assume the network has no space.
    pub missing_link: bool,
}

impl Segment {
    pub fn links<'a>(&'a self, dimension: Option<&'a str>) -> impl Iterator<Item = Link<'a>> {
        self.endpoints
            .iter()
            .filter(|e| e.role == Role::Link)
            .map(move |endpoint| Link {
                dimension,
                endpoint: *endpoint,
                filter: self.filters.get(&endpoint.cable),
            })
    }

    /// Higher-priority linked inventories are offered requests and deposits
    /// first. Stable coordinates break ties across process restarts.
    pub fn order_endpoints(&mut self) {
        let filters = &self.filters;
        self.endpoints.sort_by(|a, b| {
            let priority = |endpoint: &Endpoint| {
                filters
                    .get(&endpoint.cable)
                    .map_or(0, |filter| filter.priority)
            };
            priority(b)
                .cmp(&priority(a))
                .then_with(|| {
                    (a.cable.x, a.cable.y, a.cable.z).cmp(&(b.cable.x, b.cable.y, b.cable.z))
                })
                .then_with(|| {
                    (a.target.x, a.target.y, a.target.z).cmp(&(b.target.x, b.target.y, b.target.z))
                })
        });
        // Several cables may access the same logical inventory (including
        // opposite halves of one double chest). Keep its best-priority linked
        // view, while retaining distinct import/export automation endpoints.
        let mut linked = HashSet::new();
        self.endpoints
            .retain(|endpoint| endpoint.role != Role::Link || linked.insert(endpoint.backing));
    }
}

pub fn neighbor(pos: Pos, face: u8) -> Option<Pos> {
    let (x, y, z) = *FACES.get(usize::from(face))?;
    Some(Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    })
}

/// Vanilla double chests expose a single 54-slot inventory from either half.
/// A link cable on each half must identify that shared inventory once. The
/// other half is valid only when the block kind, facing and opposite chest type
/// agree, exactly as vanilla's double-block combiner requires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChestHalf {
    kind: u8,
    facing: u8,
    left: bool,
}

impl ChestHalf {
    fn parse(selector: &str) -> Option<Self> {
        let (block, properties) = selector.split_once('[')?;
        let kind = PAIRED_CHESTS
            .iter()
            .position(|candidate| *candidate == block)? as u8;
        let mut facing = None;
        let mut left = None;
        for property in properties.strip_suffix(']')?.split(',') {
            let (key, value) = property.split_once('=')?;
            match key {
                "facing" => {
                    facing = Some(match value {
                        "north" => 2,
                        "south" => 3,
                        "west" => 4,
                        "east" => 5,
                        _ => return None,
                    });
                }
                "type" => {
                    left = Some(match value {
                        "left" => true,
                        "right" => false,
                        "single" => return None,
                        _ => return None,
                    });
                }
                _ => {}
            }
        }
        Some(Self {
            kind,
            facing: facing?,
            left: left?,
        })
    }

    fn mate(self, pos: Pos) -> Option<Pos> {
        let clockwise = match self.facing {
            2 => 5, // north -> east
            5 => 3, // east -> south
            3 => 4, // south -> west
            4 => 2, // west -> north
            _ => return None,
        };
        let counter_clockwise = match self.facing {
            2 => 4,
            4 => 3,
            3 => 5,
            5 => 2,
            _ => return None,
        };
        neighbor(
            pos,
            if self.left {
                clockwise
            } else {
                counter_clockwise
            },
        )
    }
}

fn canonical_chest_halves(
    pos: Pos,
    first: ChestHalf,
    read_other: impl FnOnce(Pos) -> Option<ChestHalf>,
) -> Pos {
    let Some(other_pos) = first.mate(pos) else {
        return pos;
    };
    let Some(other) = read_other(other_pos) else {
        return pos;
    };
    if first.kind != other.kind
        || first.facing != other.facing
        || first.left == other.left
        || other.mate(other_pos) != Some(pos)
    {
        return pos;
    }
    if (pos.x, pos.y, pos.z) <= (other_pos.x, other_pos.y, other_pos.z) {
        pos
    } else {
        other_pos
    }
}

/// Resolve the vanilla state IDs only once when this mod starts serving a
/// loaded network. A hot-path graph scan then compares integers without
/// describing every chest state or allocating strings on each tick.
fn chest_states(content: Content) -> &'static HashMap<u32, ChestHalf> {
    static STATES: OnceLock<HashMap<u32, ChestHalf>> = OnceLock::new();
    STATES.get_or_init(|| {
        let mut states = HashMap::new();
        for block in PAIRED_CHESTS {
            for facing in ["north", "south", "west", "east"] {
                for half in ["left", "right"] {
                    for waterlogged in [false, true] {
                        let selector = format!(
                            "{block}[facing={facing},type={half},waterlogged={waterlogged}]"
                        );
                        if let (Some(state), Some(description)) =
                            (content.state(&selector), ChestHalf::parse(&selector))
                        {
                            states.insert(state, description);
                        }
                    }
                }
            }
        }
        states
    })
}

pub fn canonical_chest_state(
    content: Content,
    pos: Pos,
    state: u32,
    read_other: impl FnOnce(Pos) -> Option<u32>,
) -> Pos {
    let states = chest_states(content);
    let Some(first) = states.get(&state).copied() else {
        return pos;
    };
    canonical_chest_halves(pos, first, |other| {
        read_other(other).and_then(|state| states.get(&state).copied())
    })
}

/// Add a physical cable component to this dimension. Several receivers may
/// enter the same component. A node counts just once against the shared limit.
pub fn extend(
    segment: &mut Segment,
    mut probe: impl FnMut(Pos) -> Option<Node>,
    start: Pos,
    remaining: &mut usize,
) -> Result<(), Error> {
    if segment.nodes.contains_key(&start) {
        return Ok(());
    }
    let first = probe(start).ok_or(Error::MissingTerminal)?;
    *remaining = remaining.checked_sub(1).ok_or(Error::TooLarge)?;
    segment.nodes.insert(start, first);
    let mut queue = VecDeque::from([start]);
    while let Some(pos) = queue.pop_front() {
        for face in 0..6 {
            let Some(next) = neighbor(pos, face) else {
                continue;
            };
            if !segment.nodes.contains_key(&next)
                && let Some(node) = probe(next)
            {
                *remaining = remaining.checked_sub(1).ok_or(Error::TooLarge)?;
                segment.nodes.insert(next, node);
                queue.push_back(next);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod endpoint_identity_tests {
    use super::*;

    #[test]
    fn duplicate_links_keep_the_admitted_block_and_face() {
        let canonical = Pos { x: 3, y: 64, z: 0 };
        let other_half = Pos { x: 4, y: 64, z: 0 };
        let winner = Endpoint {
            cable: Pos { x: 2, y: 64, z: 0 },
            target: other_half,
            backing: canonical,
            face: 4,
            role: Role::Link,
        };
        let alias = Endpoint {
            cable: Pos { x: 5, y: 64, z: 0 },
            target: canonical,
            backing: canonical,
            face: 5,
            role: Role::Link,
        };
        let mut segment = Segment {
            endpoints: vec![alias, winner],
            ..Segment::default()
        };
        segment.order_endpoints();
        assert_eq!(segment.endpoints, [winner]);
    }
}

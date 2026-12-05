//! Loaded-only Simple Storage Network graph. A cable carries connectivity, while link cables
//! expose only their facing inventory. Never scan arbitrary neighboring chests: that would
//! bypass the link-cable contract and double-count inventories.

use moddedmc_api::{Pos, content::Content};
use std::collections::{HashMap, HashSet, VecDeque};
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
    pub target: Pos,
    /// Which side of the target inventory the cable touches.
    pub face: u8,
    pub role: Role,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    MissingTerminal,
    MissingRoot,
    MultipleRoots,
    TooLarge,
}

pub struct Network {
    pub root: Pos,
    pub nodes: HashMap<Pos, Node>,
    pub endpoints: Vec<Endpoint>,
    pub filters: HashMap<Pos, crate::filter::Filter>,
}

impl Network {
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
            .retain(|endpoint| endpoint.role != Role::Link || linked.insert(endpoint.target));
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

/// Use the same canonical half for either cable endpoint, but only when the
/// second half is actually present with the reciprocal properties. With an
/// unloaded, malformed or unrelated neighbor, retain the original position.
#[cfg(test)]
fn canonical_chest(
    pos: Pos,
    selector: &str,
    read_other: impl FnOnce(Pos) -> Option<String>,
) -> Pos {
    let Some(first) = ChestHalf::parse(selector) else {
        return pos;
    };
    canonical_chest_halves(pos, first, |other| {
        read_other(other).as_deref().and_then(ChestHalf::parse)
    })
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

/// Scan the cable component containing `start`. `probe` returns None for non-network blocks
/// and unloaded locations. Only a component with exactly one root permits network operations.
/// If the component is oversized, fail closed instead of silently exposing an incomplete view.
pub fn discover(mut probe: impl FnMut(Pos) -> Option<Node>, start: Pos) -> Result<Network, Error> {
    let first = probe(start).ok_or(Error::MissingTerminal)?;
    let mut nodes = HashMap::from([(start, first)]);
    let mut queue = VecDeque::from([start]);
    let mut roots = Vec::new();
    while let Some(pos) = queue.pop_front() {
        let node = nodes[&pos];
        if node.role == Role::Root {
            roots.push(pos);
            if roots.len() > 1 {
                return Err(Error::MultipleRoots);
            }
        }
        for face in 0..6 {
            let Some(next) = neighbor(pos, face) else {
                continue;
            };
            if nodes.contains_key(&next) {
                continue;
            }
            if let Some(next_node) = probe(next) {
                if nodes.len() == MAX_NODES {
                    return Err(Error::TooLarge);
                }
                nodes.insert(next, next_node);
                queue.push_back(next);
            }
        }
    }
    let root = roots.into_iter().next().ok_or(Error::MissingRoot)?;
    let mut endpoints = Vec::new();
    let mut occupied = HashSet::new();
    let mut positions: Vec<_> = nodes.keys().copied().collect();
    positions.sort_by_key(|p| (p.x, p.y, p.z));
    for cable in positions {
        let node = nodes[&cable];
        if !node.role.endpoint() {
            continue;
        }
        let Some(target) = neighbor(cable, node.face) else {
            continue;
        };
        // Link views of one inventory must be deduplicated, but an import or export
        // cable against that inventory is a separate automation endpoint.
        if !nodes.contains_key(&target) && (node.role != Role::Link || occupied.insert(target)) {
            endpoints.push(Endpoint {
                cable,
                target,
                face: node.face ^ 1,
                role: node.role,
            });
        }
    }
    Ok(Network {
        root,
        nodes,
        endpoints,
        filters: HashMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i32, z: i32) -> Pos {
        Pos { x, y: 64, z }
    }
    fn scan(nodes: &[(Pos, Node)], start: Pos) -> Result<Network, Error> {
        let map: HashMap<_, _> = nodes.iter().copied().collect();
        discover(|at| map.get(&at).copied(), start)
    }
    fn n(role: Role, face: u8) -> Node {
        Node { role, face }
    }

    #[test]
    fn request_can_find_root_across_loop_and_only_linked_inventory_is_exposed() {
        let nodes = [
            (p(0, 0), n(Role::Root, 1)),
            (p(1, 0), n(Role::Cable, 1)),
            (p(1, 1), n(Role::Cable, 1)),
            (p(0, 1), n(Role::Request, 1)),
            (p(2, 1), n(Role::Link, 5)),
            (p(2, 0), n(Role::Link, 2)),
        ];
        let found = scan(&nodes, p(0, 1)).unwrap();
        assert_eq!(found.root, p(0, 0));
        assert_eq!(found.nodes.len(), 6);
        assert_eq!(found.endpoints.len(), 2);
        assert!(found.endpoints.iter().any(|e| e.target == p(3, 1)));
        // A link facing another cable does not expose that cable as a container.
        assert!(!found.endpoints.iter().any(|e| e.target == p(2, 1)));
    }

    #[test]
    fn disconnect_and_multi_root_never_reroute_across_components() {
        let nodes = [
            (p(0, 0), n(Role::Root, 1)),
            (p(1, 0), n(Role::Cable, 1)),
            (p(2, 0), n(Role::Request, 1)),
        ];
        assert!(matches!(
            scan(&nodes[..1], p(2, 0)),
            Err(Error::MissingTerminal)
        ));
        assert!(matches!(
            scan(&nodes[1..], p(2, 0)),
            Err(Error::MissingRoot)
        ));
        let mut doubled = nodes.to_vec();
        doubled.push((p(1, 1), n(Role::Root, 1)));
        assert!(matches!(scan(&doubled, p(2, 0)), Err(Error::MultipleRoots)));
    }

    #[test]
    fn two_links_to_one_container_are_deduplicated() {
        let nodes = [
            (p(0, 0), n(Role::Root, 1)),
            (p(1, 0), n(Role::Link, 3)),
            (p(0, 1), n(Role::Link, 5)),
        ];
        let result = scan(&nodes, p(0, 0)).unwrap();
        assert_eq!(result.endpoints.len(), 1);
        assert_eq!(result.endpoints[0].target, p(1, 1));
    }

    #[test]
    fn link_and_import_on_same_inventory_remain_distinct_automation_endpoints() {
        let nodes = [
            (p(0, 0), n(Role::Root, 1)),
            (p(1, 0), n(Role::Link, 3)),
            (p(0, 1), n(Role::Import, 5)),
        ];
        let net = scan(&nodes, p(0, 0)).unwrap();
        assert_eq!(net.endpoints.len(), 2);
        assert!(net.endpoints.iter().any(|e| e.role == Role::Link));
        assert!(net.endpoints.iter().any(|e| e.role == Role::Import));
        assert_eq!(net.endpoints[0].target, net.endpoints[1].target);
    }

    #[test]
    fn priority_orders_storage_links_stably_with_negative_weights() {
        let nodes = [
            (p(0, 0), n(Role::Root, 1)),
            (p(1, 0), n(Role::Link, 5)),
            (p(0, 1), n(Role::Link, 3)),
            (p(-1, 0), n(Role::Link, 4)),
        ];
        let mut net = scan(&nodes, p(0, 0)).unwrap();
        for (site, value) in [(p(1, 0), -1), (p(0, 1), 9), (p(-1, 0), 9)] {
            let mut policy = crate::filter::Filter::defaults("storagenetwork:storage_kabel");
            policy.priority = value;
            net.filters.insert(site, policy);
        }
        net.order_endpoints();
        assert_eq!(
            net.endpoints.iter().map(|e| e.cable).collect::<Vec<_>>(),
            vec![p(-1, 0), p(0, 1), p(1, 0)]
        );
        net.order_endpoints();
        assert_eq!(net.endpoints[0].cable, p(-1, 0));
    }

    #[test]
    fn shared_storage_views_choose_highest_priority_filter_before_deduplication() {
        let mut net = scan(
            &[
                (p(0, 0), n(Role::Root, 1)),
                (p(1, 0), n(Role::Link, 5)),
                (p(0, 1), n(Role::Link, 5)),
                (p(-1, 0), n(Role::Import, 4)),
            ],
            p(0, 0),
        )
        .unwrap();
        let same_chest = p(8, 8);
        let first = p(1, 0);
        let second = p(0, 1);
        net.endpoints
            .iter_mut()
            .for_each(|endpoint| endpoint.target = same_chest);
        for (cable, priority) in [(first, 1), (second, 4)] {
            let mut filter = crate::filter::Filter::defaults("storagenetwork:storage_kabel");
            filter.priority = priority;
            net.filters.insert(cable, filter);
        }
        net.order_endpoints();
        assert_eq!(
            net.endpoints
                .iter()
                .filter(|endpoint| endpoint.role == Role::Link)
                .count(),
            1
        );
        assert_eq!(
            net.endpoints
                .iter()
                .find(|endpoint| endpoint.role == Role::Link)
                .unwrap()
                .cable,
            second
        );
        assert_eq!(
            net.endpoints
                .iter()
                .filter(|endpoint| endpoint.role == Role::Import)
                .count(),
            1
        );
    }

    #[test]
    fn coordinates_cannot_overflow_and_network_growth_is_bounded() {
        assert!(
            neighbor(
                Pos {
                    x: i32::MAX,
                    y: 1,
                    z: 0
                },
                5
            )
            .is_none()
        );
        let big: HashMap<_, _> = (0..=MAX_NODES)
            .map(|i| {
                (
                    p(i as i32, 0),
                    n(if i == 0 { Role::Root } else { Role::Cable }, 1),
                )
            })
            .collect();
        assert!(matches!(
            discover(|at| big.get(&at).copied(), p(0, 0)),
            Err(Error::TooLarge)
        ));
    }

    #[test]
    fn two_links_to_opposite_halves_share_one_double_chest_identity() {
        let left = p(0, 0);
        let right = p(1, 0);
        let left_selector = "minecraft:chest[facing=north,type=left,waterlogged=false]";
        let right_selector = "minecraft:chest[facing=north,type=right,waterlogged=false]";
        assert_eq!(
            canonical_chest(left, left_selector, |mate| {
                (mate == right).then(|| right_selector.into())
            }),
            left
        );
        assert_eq!(
            canonical_chest(right, right_selector, |mate| {
                (mate == left).then(|| left_selector.into())
            }),
            left
        );
    }

    #[test]
    fn every_vanilla_chest_facing_resolves_both_halves_and_trapped_variants() {
        for (facing, x, z) in [
            ("north", 1, 0),
            ("east", 0, 1),
            ("south", -1, 0),
            ("west", 0, -1),
        ] {
            for block in PAIRED_CHESTS {
                let left = p(0, 0);
                let right = p(x, z);
                let left_selector = format!("{block}[type=left,waterlogged=false,facing={facing}]");
                let right_selector =
                    format!("{block}[type=right,waterlogged=true,facing={facing}]");
                let from_left = canonical_chest(left, &left_selector, |mate| {
                    (mate == right).then(|| right_selector.clone())
                });
                let from_right = canonical_chest(right, &right_selector, |mate| {
                    (mate == left).then(|| left_selector.clone())
                });
                assert_eq!(from_left, from_right, "{block} {facing}");
                assert!(
                    from_left == left || from_left == right,
                    "canonical half must be one of the two real chest locations"
                );
            }
        }
    }

    #[test]
    fn unrelated_single_unloaded_and_mismatched_chests_stay_independent() {
        let site = p(0, 0);
        let left = "minecraft:chest[facing=north,type=left,waterlogged=false]";
        let wrong_kind = "minecraft:trapped_chest[facing=north,type=right,waterlogged=false]";
        let wrong_face = "minecraft:chest[facing=south,type=right,waterlogged=false]";
        let single = "minecraft:chest[facing=north,type=single,waterlogged=false]";
        assert_eq!(canonical_chest(site, single, |_| panic!("single")), site);
        assert_eq!(canonical_chest(site, left, |_| None), site);
        assert_eq!(
            canonical_chest(site, left, |_| Some(wrong_kind.into())),
            site
        );
        assert_eq!(
            canonical_chest(site, left, |_| Some(wrong_face.into())),
            site
        );
        assert_eq!(
            canonical_chest(site, "minecraft:barrel[facing=north]", |_| panic!("barrel")),
            site
        );
        assert_eq!(
            canonical_chest(
                Pos {
                    x: i32::MAX,
                    y: 64,
                    z: 0,
                },
                left,
                |_| panic!("overflow"),
            ),
            Pos {
                x: i32::MAX,
                y: 64,
                z: 0,
            }
        );
    }
}

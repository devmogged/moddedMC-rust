//! Stationary reciprocal wire projection for stock clients.
//! Source: 1.7.2 WireNodeRenderer and the four connector block entities.
use crate::wire_graph::{BlockPos, Port, WireType};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{UNLOADED_STATE, World},
    entities::{self, Entities, EntitiesExtension},
    stacks::{self, Displays, ItemDisplay},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

type Point = [f64; 3];
type Edge = (Port, Port);
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
type WorldVisuals = HashMap<Edge, Visual>;
static VISUALS: LazyLock<Mutex<HashMap<usize, WorldVisuals>>> = LazyLock::new(Mutex::default);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    let _ = ENTITIES.set(entities);
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

pub(crate) fn endpoint(p: BlockPos, block: u8, face: u8, vertical: bool, slot: u8) -> Point {
    let dirs = [
        [0., -1., 0.],
        [0., 1., 0.],
        [0., 0., -1.],
        [0., 0., 1.],
        [-1., 0., 0.],
        [1., 0., 0.],
    ];
    let offset = if block == 3 {
        let output = slot >= 4;
        if vertical {
            match (face, output) {
                (2, false) => [5., 0., -1.],
                (2, true) => [-5., 0., -1.],
                (3, false) => [-5., 0., 1.],
                (3, true) => [5., 0., 1.],
                (4, false) => [-1., 0., -5.],
                (4, true) => [-1., 0., 5.],
                (5, false) => [1., 0., 5.],
                (5, true) => [1., 0., -5.],
                _ => [0.; 3],
            }
        } else {
            let sign = if output { 5. } else { -5. };
            [
                dirs[face as usize][0] * sign,
                -1.,
                dirs[face as usize][2] * sign,
            ]
        }
    } else {
        dirs[face as usize].map(|v| v * [3., 5.5, 1.][block as usize])
    };
    [
        f64::from(p.0) + 0.5 + offset[0] / 16.,
        f64::from(p.1) + 0.5 + offset[1] / 16.,
        f64::from(p.2) + 0.5 + offset[2] / 16.,
    ]
}

fn length(p: Point) -> f64 {
    p.into_iter().map(|v| v * v).sum::<f64>().sqrt()
}

// Release wireVert: parabolic vertical term and sinusoidal hang. Distance is
// between block centers, not the offset connector tips. Default small limit 16.
fn point(a: Point, b: Point, distance: f64, t: f64) -> Point {
    let [x, y, z]: Point = std::array::from_fn(|i| b[i] - a[i]);
    let vertical = if y > 0. {
        y * t * t
    } else {
        y - y * (1. - t) * (1. - t)
    };
    [
        a[0] + x * t,
        a[1] + vertical - (std::f64::consts::PI * t).sin() * 0.5 * distance / 16.,
        a[2] + z * t,
    ]
}

/// Stock clients cannot run the original local wire renderer. Sample the same
/// curve for a viewer-only particle preview, with a bounded packet budget.
/// The source runs from player position + 0.5 to the selected connector tip.
pub(crate) fn preview_points(
    node: BlockPos,
    tip: Point,
    player: Point,
    wire: WireType,
) -> Vec<(Point, [u8; 3])> {
    let origin = player.map(|v| v + 0.5);
    let distance = length([
        player[0] - f64::from(node.0),
        player[1] - f64::from(node.1),
        player[2] - f64::from(node.2),
    ]);
    // Bound the stock-client approximation even if a selected spool is carried
    // far from its original connector. Do not force-load or change selection.
    if !distance.is_finite() || distance > 32.0 {
        return Vec::new();
    }
    let rgb = match wire {
        WireType::Copper => [78, 37, 30],
        WireType::Gold => [98, 83, 29],
        WireType::Electrum => [88, 66, 37],
        WireType::Festive => [26, 94, 12],
    };
    let count = ((distance * 8.0).ceil() as usize).clamp(2, 64);
    let mut samples: Vec<_> = (0..=count)
        .map(|i| (point(origin, tip, distance, i as f64 / count as f64), rgb))
        .collect();
    if wire == WireType::Festive {
        let delta: Point = std::array::from_fn(|i| tip[i] - origin[i]);
        let main = delta.iter().sum::<f64>() > 0.0;
        for i in 1..8 {
            let mut p = point(origin, tip, distance, i as f64 / 8.0);
            p[1] -= 0.03;
            let color = if main { 2 - i % 3 } else { i % 3 };
            samples.push((p, [[255, 0, 0], [0, 255, 0], [0, 0, 255]][color]));
        }
    }
    samples
}

fn segment(a: Point, b: Point) -> Option<ItemDisplay> {
    let delta: Point = std::array::from_fn(|i| b[i] - a[i]);
    let distance = length(delta);
    if !distance.is_finite() || distance < 1e-6 {
        return None;
    }
    let [x, y, z] = delta.map(|v| v / distance);
    let rotation = if z < -0.999999 {
        [0., 1., 0., 0.]
    } else {
        let norm = (2. * (1. + z)).sqrt();
        [
            (-y / norm) as f32,
            (x / norm) as f32,
            0.,
            (norm * 0.5) as f32,
        ]
    };
    Some(ItemDisplay {
        position: std::array::from_fn(|i| (a[i] + b[i]) * 0.5),
        rotation,
        scale: (distance * 2.) as f32,
        context: 0,
        interpolation: 0,
    })
}

fn stack(model: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {"minecraft:item_model": model}
    }))
    .ok()
}

struct Part {
    transform: ItemDisplay,
    stack: Vec<u8>,
    id: Option<i32>,
}
struct Visual {
    wire: WireType,
    endpoints: [Point; 2],
    parts: Vec<Part>,
}
impl Visual {
    fn new(edge: Edge, wire: WireType, endpoints: [Point; 2]) -> Option<Self> {
        let [a, b] = endpoints;
        let (p, q) = (edge.0.0, edge.1.0);
        let distance = length([
            f64::from(q.0) - f64::from(p.0),
            f64::from(q.1) - f64::from(p.1),
            f64::from(q.2) - f64::from(p.2),
        ]);
        // Bound entity cost. The Java renderer uses 24 sections; here the
        // geometry is sampled at ~2 sections/m, up to 64 for long wires.
        let count = ((distance * 2.).ceil() as usize).clamp(2, 64);
        let model = match wire {
            WireType::Copper => "createaddition:moddedmc/parts/wire/copper",
            WireType::Gold => "createaddition:moddedmc/parts/wire/gold",
            WireType::Electrum => "createaddition:moddedmc/parts/wire/electrum",
            WireType::Festive => "createaddition:moddedmc/parts/wire/festive",
        };
        let wire_stack = stack(model)?;
        let mut parts: Vec<_> = (0..count)
            .filter_map(|i| {
                let transform = segment(
                    point(a, b, distance, i as f64 / count as f64),
                    point(a, b, distance, (i + 1) as f64 / count as f64),
                )?;
                Some(Part {
                    transform,
                    stack: wire_stack.clone(),
                    id: None,
                })
            })
            .collect();
        if wire == WireType::Festive {
            for i in 1..8 {
                let mut position = point(a, b, distance, i as f64 / 8.);
                position[1] -= 0.03;
                let model = [
                    "createaddition:moddedmc/parts/wire/light_red",
                    "createaddition:moddedmc/parts/wire/light_green",
                    "createaddition:moddedmc/parts/wire/light_blue",
                ][i % 3];
                parts.push(Part {
                    transform: ItemDisplay {
                        position,
                        rotation: [0., 0., 0., 1.],
                        scale: 1.,
                        context: 0,
                        interpolation: 0,
                    },
                    stack: stack(model)?,
                    id: None,
                });
            }
        }
        Some(Self {
            wire,
            endpoints,
            parts,
        })
    }
    fn clear(&mut self, world: World<'_>, displays: Displays) {
        for part in &mut self.parts {
            if let Some(id) = part.id.take() {
                displays.remove(world, id);
            }
        }
    }
    fn refresh(&mut self, world: World<'_>, displays: Displays, entities: Entities) {
        for part in &mut self.parts {
            let [x, y, z] = part.transform.position.map(|v| v.floor() as i32);
            let mut state = [UNLOADED_STATE];
            let loaded = world.read(&[Pos { x, y, z }], &mut state) && state[0] != UNLOADED_STATE;
            if !loaded {
                if let Some(id) = part.id.take() {
                    displays.remove(world, id);
                }
                continue;
            }
            if part
                .id
                .is_some_and(|id| entities.with_entity(world, id, |_| ()).is_none())
            {
                part.id = None;
            }
            if part.id.is_none() {
                part.id = displays.spawn_item(world, &part.stack, &part.transform);
            }
        }
    }
}

pub(crate) fn tick(world: World<'_>, edges: Vec<(Edge, WireType, [Point; 2])>) {
    let (Some(&displays), Some(&entities)) = (DISPLAYS.get(), ENTITIES.get()) else {
        return;
    };
    let mut worlds = VISUALS.lock().unwrap_or_else(PoisonError::into_inner);
    let visuals = worlds.entry(world.id()).or_default();
    let mut seen = HashSet::with_capacity(edges.len());
    for (edge, wire, endpoints) in edges {
        seen.insert(edge);
        if visuals
            .get(&edge)
            .is_some_and(|v| v.wire != wire || v.endpoints != endpoints)
            && let Some(mut visual) = visuals.remove(&edge)
        {
            visual.clear(world, displays);
        }
        if let Some(visual) = visuals.get_mut(&edge) {
            visual.refresh(world, displays, entities);
        } else if let Some(mut visual) = Visual::new(edge, wire, endpoints) {
            visual.refresh(world, displays, entities);
            visuals.insert(edge, visual);
        }
    }
    visuals.retain(|edge, visual| {
        let keep = seen.contains(edge);
        if !keep {
            visual.clear(world, displays);
        }
        keep
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_offsets_and_hang() {
        let p = BlockPos(0, 0, 0);
        assert_eq!(endpoint(p, 0, 1, false, 0), [0.5, 0.6875, 0.5]);
        assert_eq!(endpoint(p, 1, 3, false, 0), [0.5, 0.5, 0.84375]);
        assert_eq!(endpoint(p, 2, 4, false, 5), [0.4375, 0.5, 0.5]);
        assert_eq!(endpoint(p, 3, 2, true, 0), [0.8125, 0.5, 0.4375]);
        assert_eq!(endpoint(p, 3, 2, true, 4), [0.1875, 0.5, 0.4375]);
        assert_eq!(endpoint(p, 3, 2, false, 0), [0.5, 0.4375, 0.8125]);
        assert_eq!(endpoint(p, 3, 2, false, 4), [0.5, 0.4375, 0.1875]);
        assert_eq!(point([0.; 3], [16., 0., 0.], 16., 0.5), [8., -0.5, 0.]);
        assert_eq!(point([0.; 3], [0., 4., 0.], 4., 0.5), [0., 0.875, 0.]);
        assert!((point([0.; 3], [0., 4., 0.], 4., 1.)[1] - 4.).abs() < 1e-9);
        assert!(segment([0.; 3], [0.; 3]).is_none());
        let s = segment([0.; 3], [0., 0., -0.5]).unwrap();
        assert_eq!(s.rotation, [0., 1., 0., 0.]);
        assert_eq!(s.scale, 1.);
    }
    #[test]
    fn festive_parts_bounded_and_distinct() {
        let edge = (Port(BlockPos(0, 0, 0), 0), Port(BlockPos(4, 0, 0), 0));
        let ends = [[0.5; 3], [4.5, 0.5, 0.5]];
        assert_eq!(
            Visual::new(edge, WireType::Copper, ends)
                .unwrap()
                .parts
                .len(),
            8
        );
        assert_eq!(
            Visual::new(edge, WireType::Festive, ends)
                .unwrap()
                .parts
                .len(),
            15
        );
    }

    #[test]
    fn preview_uses_release_anchors_colors_and_bounded_samples() {
        let node = BlockPos(0, 0, 0);
        let tip = endpoint(node, 0, 1, false, 0);
        let player = [4.0, 0.0, 0.0];
        let copper = preview_points(node, tip, player, WireType::Copper);
        assert_eq!(copper.len(), 33);
        assert_eq!(copper[0], ([4.5, 0.5, 0.5], [78, 37, 30]));
        assert_eq!(copper.last().unwrap().0, tip);
        let festive = preview_points(node, tip, player, WireType::Festive);
        assert_eq!(festive.len(), copper.len() + 7);
        assert_eq!(festive[33].1, [0, 255, 0]);
        assert_eq!(
            preview_points(node, tip, [32., 0., 0.], WireType::Gold).len(),
            65
        );
        assert!(preview_points(node, tip, [33., 0., 0.], WireType::Gold).is_empty());
        assert!(preview_points(node, tip, [f64::NAN, 0., 0.], WireType::Gold).is_empty());
    }
}

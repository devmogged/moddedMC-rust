//! Stationary reciprocal wire projection for stock clients.
//! Source: 1.7.2 WireNodeRenderer and the four connector block entities.
use crate::wire_graph::{BlockPos, Port, WireType};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{UNLOADED_STATE, World},
    entities::{self, Entities, EntitiesExtension},
    private_mesh::Quad,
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
// between block centers, not the offset connector tips.
fn point(a: Point, b: Point, distance: f64, small_length: i32, t: f64) -> Point {
    let [x, y, z]: Point = std::array::from_fn(|i| b[i] - a[i]);
    let vertical = if y > 0. {
        y * t * t
    } else {
        y - y * (1. - t) * (1. - t)
    };
    [
        a[0] + x * t,
        a[1] + vertical
            - (std::f64::consts::PI * t).sin() * 0.5 * distance / f64::from(small_length.max(1)),
        a[2] + z * t,
    ]
}

pub(crate) struct WireGeometry {
    pub origin: Point,
    pub wire: Vec<Quad>,
    pub lights: [Vec<Quad>; 3],
}

fn vertex(p: Point, u: f32, v: f32) -> [f32; 5] {
    [p[0] as f32, p[1] as f32, p[2] as f32, u, v]
}

fn cube(quads: &mut Vec<Quad>, p: Point) {
    let corners: [Point; 8] = std::array::from_fn(|i| {
        std::array::from_fn(|axis| {
            p[axis]
                + if i & (1 << axis) == 0 {
                    -1. / 32.
                } else {
                    1. / 32.
                }
        })
    });
    for face in [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
    ] {
        quads.push(Quad {
            vertices: std::array::from_fn(|i| {
                vertex(
                    corners[face[i]],
                    if i == 1 || i == 2 { 1. } else { 0. },
                    if i >= 2 { 1. } else { 0. },
                )
            }),
        });
    }
}

pub(crate) fn preview_geometry(
    node: BlockPos,
    tip: Point,
    player: Point,
    wire: WireType,
    small_length: i32,
) -> Option<WireGeometry> {
    let origin = player.map(|v| v + 0.5);
    let distance = length([
        player[0] - f64::from(node.0),
        player[1] - f64::from(node.1),
        player[2] - f64::from(node.2),
    ]);
    // A private mesh uses finite origin-relative coordinates bounded by 256.
    // Do not load chunks or create entities to extend the preview.
    if !distance.is_finite() || distance > 128.0 {
        return None;
    }
    wire_geometry(origin, tip, distance, wire, small_length)
}

/// WireNodeRenderer: two crossed strips, 24 sections, alternating 0.7/1
/// vertex colors, and seven festive lights. Texture halves contain the
/// corresponding release colors. Both preview and placed wires start at a
/// world-space tip and use the distance between their unoffset block centers.
/// The renderer must provide the released endpoint light interpolation.
pub(crate) fn wire_geometry(
    origin: Point,
    tip: Point,
    distance: f64,
    wire: WireType,
    small_length: i32,
) -> Option<WireGeometry> {
    let delta: Point = std::array::from_fn(|i| tip[i] - origin[i]);
    if !distance.is_finite() || distance < 0. || length(delta) < 1e-6 {
        return None;
    }
    let [x, y, z] = delta;
    let vertical = x.abs() + z.abs() < y.abs();
    let horizontal = x.hypot(z);
    let (o1, o2) = if horizontal > 1e-9 {
        (z / horizontal * 0.0125, x / horizontal * 0.0125)
    } else {
        (0., 0.)
    };
    let center = |i: usize| point([0.; 3], delta, distance, small_length, i as f64 / 24.);
    let ends = |i: usize, first: bool| {
        let [px, py, pz] = center(i);
        if vertical {
            let zoff = if first { -0.015 } else { 0.015 };
            [[px - 0.015, py, pz + zoff], [px + 0.015, py, pz - zoff]]
        } else {
            let b = if first { 0.025 } else { 0. };
            [
                [px + o1, py + 0.025 - b, pz - o2],
                [px - o1, py + b, pz + o2],
            ]
        }
    };
    let mut geometry = WireGeometry {
        origin,
        wire: Vec::with_capacity(48),
        lights: std::array::from_fn(|_| Vec::new()),
    };
    let shade = |i: usize| if i.is_multiple_of(2) { 0.75 } else { 0.25 };
    for first in [true, false] {
        for i in 0..24 {
            let [a, b] = ends(i, first);
            let [c, d] = ends(i + 1, first);
            let ab: Point = std::array::from_fn(|axis| b[axis] - a[axis]);
            let ad: Point = std::array::from_fn(|axis| d[axis] - a[axis]);
            let cross = [
                ab[1] * ad[2] - ab[2] * ad[1],
                ab[2] * ad[0] - ab[0] * ad[2],
                ab[0] * ad[1] - ab[1] * ad[0],
            ];
            if length(cross) < 1e-6 {
                continue;
            }
            geometry.wire.push(Quad {
                vertices: [
                    vertex(a, shade(i), 0.),
                    vertex(b, shade(i), 1.),
                    vertex(d, shade(i + 1), 1.),
                    vertex(c, shade(i + 1), 0.),
                ],
            });
        }
    }
    if wire == WireType::Festive {
        let main = delta.iter().sum::<f64>() > 0.0;
        for i in 1..8 {
            let mut p = center(i * 3);
            p[1] -= 0.03;
            let color = if main { 2 - i % 3 } else { i % 3 };
            cube(&mut geometry.lights[color], p);
        }
    }
    (!geometry.wire.is_empty()
        && geometry
            .wire
            .iter()
            .chain(geometry.lights.iter().flatten())
            .flat_map(|q| q.vertices.iter().flatten())
            .all(|v| v.is_finite() && v.abs() <= 256.))
    .then_some(geometry)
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
        let small_length = crate::config::get().small_connector_wire_length;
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
                    point(a, b, distance, small_length, i as f64 / count as f64),
                    point(a, b, distance, small_length, (i + 1) as f64 / count as f64),
                )?;
                Some(Part {
                    transform,
                    stack: wire_stack.clone(),
                    id: None,
                })
            })
            .collect();
        if wire == WireType::Festive {
            let main = (0..3).map(|axis| b[axis] - a[axis]).sum::<f64>() > 0.;
            for i in 1..8 {
                let mut position = point(a, b, distance, small_length, i as f64 / 8.);
                position[1] -= 0.03;
                let model = [
                    "createaddition:moddedmc/parts/wire/light_red",
                    "createaddition:moddedmc/parts/wire/light_green",
                    "createaddition:moddedmc/parts/wire/light_blue",
                ][if main { 2 - i % 3 } else { i % 3 }];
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
        assert_eq!(point([0.; 3], [16., 0., 0.], 16., 16, 0.5), [8., -0.5, 0.]);
        assert_eq!(point([0.; 3], [16., 0., 0.], 16., 32, 0.5), [8., -0.25, 0.]);
        assert_eq!(point([0.; 3], [0., 4., 0.], 4., 16, 0.5), [0., 0.875, 0.]);
        assert!((point([0.; 3], [0., 4., 0.], 4., 16, 1.)[1] - 4.).abs() < 1e-9);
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
    fn preview_uses_release_strips_shades_and_festive_cubes() {
        let node = BlockPos(0, 0, 0);
        let tip = endpoint(node, 0, 1, false, 0);
        let player = [4.0, 0.0, 0.0];
        let copper = preview_geometry(node, tip, player, WireType::Copper, 16).unwrap();
        assert_eq!(copper.origin, [4.5, 0.5, 0.5]);
        assert_eq!(copper.wire.len(), 48);
        assert_eq!(
            copper.wire[0].vertices.map(|v| v[3]),
            [0.75, 0.75, 0.25, 0.25]
        );
        assert!(copper.lights.iter().all(Vec::is_empty));
        let festive = preview_geometry(node, tip, player, WireType::Festive, 16).unwrap();
        assert_eq!(festive.lights.iter().map(Vec::len).sum::<usize>(), 42);
        assert_eq!(festive.lights[1].len(), 18);
        assert!(preview_geometry(node, tip, [129., 0., 0.], WireType::Gold, 16).is_none());
        assert!(preview_geometry(node, tip, [f64::NAN, 0., 0.], WireType::Gold, 16).is_none());
        let vertical = preview_geometry(node, tip, [0., 4., 0.], WireType::Gold, 16).unwrap();
        assert_eq!(vertical.wire.len(), 48);
    }

    #[test]
    fn placed_strip_geometry_keeps_tip_offsets_and_configured_sag() {
        let a = endpoint(BlockPos(0, 0, 0), 0, 5, false, 0);
        let b = endpoint(BlockPos(8, 0, 0), 1, 4, false, 0);
        let mesh = wire_geometry(a, b, 8., WireType::Copper, 32).unwrap();
        assert_eq!(mesh.origin, a);
        assert_eq!(mesh.wire.len(), 48);
        // Strip 0 starts at the first connector tip, not its block center.
        assert_eq!(mesh.wire[0].vertices[0][0], 0.);
        assert_eq!(mesh.wire[23].vertices[2][0], (b[0] - a[0]) as f32);
        // At t=1/2 the lower side of the crossed strips hangs 0.125 blocks.
        assert_eq!(mesh.wire[12].vertices[0][1], -0.125);
        assert_eq!(mesh.wire[12].vertices[1][1], -0.1);
        assert_eq!(mesh.wire[36].vertices[0][1], -0.1);
        assert_eq!(mesh.wire[36].vertices[1][1], -0.125);
        assert_eq!(mesh.wire[12].vertices[0][2], -0.0125);
        assert_eq!(mesh.wire[12].vertices[1][2], 0.0125);
    }

    #[test]
    fn festive_color_order_is_independent_of_which_tip_draws() {
        let a = [0.5, 10.5, 0.5];
        let b = [8.5, 14.5, 0.5];
        let distance = 8_f64.hypot(4.);
        let forward = wire_geometry(a, b, distance, WireType::Festive, 16).unwrap();
        let reverse = wire_geometry(b, a, distance, WireType::Festive, 16).unwrap();
        for color in 0..3 {
            let mut left = forward.lights[color]
                .chunks_exact(6)
                .map(|cube| f64::from(cube[0].vertices[0][0]) + forward.origin[0])
                .collect::<Vec<_>>();
            let mut right = reverse.lights[color]
                .chunks_exact(6)
                .map(|cube| f64::from(cube[0].vertices[0][0]) + reverse.origin[0])
                .collect::<Vec<_>>();
            left.sort_by(f64::total_cmp);
            right.sort_by(f64::total_cmp);
            assert_eq!(left, right);
        }
    }
}

//! Stationary reciprocal wire projection through tracked companion meshes.
//! Source: 1.7.2 WireNodeRenderer and the four connector block entities.
use crate::wire_graph::{BlockPos, Port, WireType};
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    private_mesh::Quad,
    world_mesh::{self, WorldMeshes},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

type Point = [f64; 3];
type Edge = (Port, Port);
static MESHES: OnceLock<WorldMeshes> = OnceLock::new();
type WorldVisuals = HashMap<Edge, Visual>;
static VISUALS: LazyLock<Mutex<HashMap<usize, WorldVisuals>>> = LazyLock::new(Mutex::default);
static HAS_VISUALS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = MESHES.set(world_mesh::require()?);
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
    wire_light: Vec<[f32; 4]>,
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
        wire_light: Vec::with_capacity(48),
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
            // Java wirePart packs one light for both ends of section i,
            // using i / 23 (not the geometry fraction i / 24).
            geometry.wire_light.push([i as f32 / 23.; 4]);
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

struct Part {
    key: String,
    texture: &'static str,
    lighting: u8,
    quads: Vec<world_mesh::Quad>,
}
struct Visual {
    wire: WireType,
    endpoints: [Point; 2],
    small_length: i32,
    anchors: [Pos; 2],
    parts: Vec<Part>,
}

pub(crate) fn texture(wire: WireType) -> &'static str {
    match wire {
        WireType::Copper => "createaddition:textures/wire/copper.png",
        WireType::Gold => "createaddition:textures/wire/gold.png",
        WireType::Electrum => "createaddition:textures/wire/electrum.png",
        WireType::Festive => "createaddition:textures/wire/festive.png",
    }
}

fn mesh_key(edge: Edge, part: &str) -> String {
    let (Port(BlockPos(ax, ay, az), a), Port(BlockPos(bx, by, bz), b)) = edge;
    format!("createaddition:wire/{ax}_{ay}_{az}_{a}/{bx}_{by}_{bz}_{b}/{part}")
}

impl Visual {
    fn new(edge: Edge, wire: WireType, endpoints: [Point; 2], small_length: i32) -> Option<Self> {
        let [a, b] = endpoints;
        let (p, q) = (edge.0.0, edge.1.0);
        let distance = length([
            f64::from(q.0) - f64::from(p.0),
            f64::from(q.1) - f64::from(p.1),
            f64::from(q.2) - f64::from(p.2),
        ]);
        let geometry = wire_geometry(a, b, distance, wire, small_length)?;
        let mut parts = vec![Part {
            key: mesh_key(edge, "strip"),
            texture: texture(wire),
            lighting: world_mesh::ANCHOR_LIGHT,
            quads: geometry
                .wire
                .into_iter()
                .zip(geometry.wire_light)
                .map(|(quad, light_weights)| world_mesh::Quad {
                    quad,
                    light_weights,
                })
                .collect(),
        }];
        for ((name, texture), quads) in [
            ("red", "createaddition:textures/wire/light_red.png"),
            ("green", "createaddition:textures/wire/light_green.png"),
            ("blue", "createaddition:textures/wire/light_blue.png"),
        ]
        .into_iter()
        .zip(geometry.lights)
        {
            if !quads.is_empty() {
                parts.push(Part {
                    key: mesh_key(edge, name),
                    texture,
                    lighting: world_mesh::BLOCK_FULLBRIGHT,
                    quads: quads
                        .into_iter()
                        .map(|quad| world_mesh::Quad {
                            quad,
                            light_weights: [0.; 4],
                        })
                        .collect(),
                });
            }
        }
        Some(Self {
            wire,
            endpoints,
            small_length,
            anchors: [p, q].map(|BlockPos(x, y, z)| Pos { x, y, z }),
            parts,
        })
    }
    fn clear(&self, world: World<'_>, meshes: WorldMeshes) {
        for part in &self.parts {
            meshes.clear(world, &part.key);
        }
    }
    fn refresh(&self, world: World<'_>, meshes: WorldMeshes) {
        for part in &self.parts {
            meshes.publish(
                world,
                &part.key,
                &world_mesh::Mesh {
                    anchors: self.anchors,
                    distance: 64,
                    texture: part.texture,
                    origin: self.endpoints[0],
                    color: 0xffffffff,
                    lighting: part.lighting,
                    quads: &part.quads,
                },
            );
        }
    }
}

pub(crate) fn tick(world: World<'_>, edges: Vec<(Edge, WireType, [Point; 2])>) {
    if edges.is_empty() && !HAS_VISUALS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(&meshes) = MESHES.get() else {
        return;
    };
    let mut worlds = VISUALS.lock().unwrap_or_else(PoisonError::into_inner);
    let visuals = worlds.entry(world.id()).or_default();
    let mut seen = HashSet::with_capacity(edges.len());
    let small_length = crate::config::get().small_connector_wire_length;
    for (edge, wire, endpoints) in edges {
        seen.insert(edge);
        if visuals.get(&edge).is_some_and(|v| {
            v.wire != wire || v.endpoints != endpoints || v.small_length != small_length
        }) && let Some(visual) = visuals.remove(&edge)
        {
            visual.clear(world, meshes);
        }
        // Refresh the cached descriptor to recover even if a chunk unload and
        // reload occurred between reconciliations. Host coalesces identical packets.
        if let Some(visual) = visuals.get(&edge) {
            visual.refresh(world, meshes);
        } else if let Some(visual) = Visual::new(edge, wire, endpoints, small_length) {
            visual.refresh(world, meshes);
            visuals.insert(edge, visual);
        }
    }
    visuals.retain(|edge, visual| {
        let keep = seen.contains(edge);
        if !keep {
            visual.clear(world, meshes);
        }
        keep
    });
    HAS_VISUALS.store(
        worlds.values().any(|v| !v.is_empty()),
        std::sync::atomic::Ordering::Relaxed,
    );
}

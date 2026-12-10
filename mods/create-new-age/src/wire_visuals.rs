//! Released catenary strips for both placed and held wires. Placed geometry
//! is tracked by the companion without entities or viewer-local leases.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{UNLOADED_STATE, World},
    entities::{self, Entities, EntitiesExtension},
    private_mesh::Quad,
    stacks::{self, Displays, ItemDisplay},
    world_mesh::{self, WorldMeshesV2},
};

use crate::wiring::{WireType, connector_kind};

type Edge = (Pos, Pos);
type Point = [f64; 3];
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static MESHES: OnceLock<WorldMeshesV2> = OnceLock::new();
type WorldVisuals = HashMap<Edge, Visual>;
static VISUALS: LazyLock<Mutex<HashMap<usize, WorldVisuals>>> = LazyLock::new(Mutex::default);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    let _ = ENTITIES.set(entities);
    let _ = DISPLAYS.set(stacks::require_displays()?);
    let _ = MESHES.set(world_mesh::require_v2()?);
    Ok(())
}

fn canonical(a: Pos, b: Pos) -> Edge {
    // Java Vec3i.compareTo orders by Y, then Z, then X.
    if (a.y, a.z, a.x) <= (b.y, b.z, b.x) {
        (a, b)
    } else {
        (b, a)
    }
}

pub(crate) fn endpoint(pos: Pos, kind: &str) -> Point {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y)
            + if kind == "create_new_age:street_light" {
                1.0 / 16.0
            } else {
                0.5
            },
        f64::from(pos.z) + 0.5,
    ]
}

fn length(p: Point) -> f64 {
    p.into_iter().map(|v| v * v).sum::<f64>().sqrt()
}

/// Retain the former bounded projection for custom wire lengths outside
/// the public mesh ABI's origin-relative coordinate range.
fn curve(start: Point, end: Point, max_length: i32) -> Vec<Point> {
    sample_curve(start, end, max_length, 2.0, 128)
}

fn sample_curve(
    start: Point,
    end: Point,
    max_length: i32,
    density: f64,
    limit: usize,
) -> Vec<Point> {
    let delta: Point = std::array::from_fn(|i| end[i] - start[i]);
    let distance = length(delta);
    if !distance.is_finite() || distance < 1e-6 || max_length <= 0 {
        return Vec::new();
    }
    let direction = delta.map(|v| v / distance);
    let horizontal = direction[0].hypot(direction[2]);
    let up = if direction[0].abs() <= 0.01 && direction[2].abs() <= 0.01 {
        [1.0, 0.0, 0.0]
    } else {
        [
            -direction[0] * direction[1] / horizontal,
            horizontal,
            -direction[2] * direction[1] / horizontal,
        ]
    };
    let sections = ((distance * density).ceil() as usize).clamp(1, limit);
    (0..=sections)
        .map(|i| {
            let t = i as f64 / sections as f64;
            let sag = ((2.0 * t - 1.0).cosh() - 1.0_f64.cosh()) * distance / f64::from(max_length)
                * f64::from(0.9_f32)
                * up[1].abs();
            std::array::from_fn(|j| start[j] + delta[j] * t + up[j] * sag)
        })
        .collect()
}

/// Local light-sample position shared by both crossed quads of a released
/// section. Wire.render advances along the direction before computing the
/// new catenary offset; its sample therefore retains the preceding sag.
fn section_light_sample(dir: Point, up: Point, offset: f64, preceding_sag: f64) -> Point {
    std::array::from_fn(|axis| dir[axis] * offset + up[axis] * preceding_sag)
}

pub(crate) struct PreviewMesh {
    pub texture: &'static str,
    pub quads: Vec<Quad>,
    pub light_samples: Vec<Point>,
}

fn texture(wire: WireType) -> &'static str {
    match wire {
        WireType::Copper => "create_new_age:textures/wire/copper.png",
        WireType::Iron => "create_new_age:textures/wire/overcharged_iron.png",
        WireType::Gold => "create_new_age:textures/wire/overcharged_gold.png",
        WireType::Diamond => "create_new_age:textures/wire/overcharged_diamond.png",
    }
}

/// Released Wire.render crossed strips, using the default 10 sections/metre
/// and 0.03 block thickness. At most five private leases (128 quads each)
/// cover the complete default twice-length preview range.
pub(crate) fn preview_mesh(
    start: Point,
    end: Point,
    max: i32,
    wire: WireType,
) -> Option<PreviewMesh> {
    let delta: Point = std::array::from_fn(|i| end[i] - start[i]);
    let distance = length(delta);
    let max_distance = f64::from(max);
    if !distance.is_finite()
        || distance < 1e-6
        || distance > max_distance * 2.0
        || distance > 255.0
        || max <= 0
    {
        return None;
    }
    let texture = if distance >= max_distance {
        "create_new_age:textures/wire/red.png"
    } else {
        texture(wire)
    };
    let sections = ((distance * 10.).ceil() as usize).clamp(1, 320);
    let step = 0.1_f64.max(distance / sections as f64);
    Some(strip_mesh(
        delta,
        distance,
        max_distance,
        texture,
        sections,
        step,
    ))
}

/// The released placed-wire renderer always uses the material texture,
/// including a wire linked exactly at the configured length limit.
fn placed_mesh(start: Point, end: Point, max: i32, wire: WireType) -> Option<PreviewMesh> {
    let delta: Point = std::array::from_fn(|i| end[i] - start[i]);
    let distance = length(delta);
    if !distance.is_finite() || !(1e-6..=255.).contains(&distance) || max <= 0 {
        return None;
    }
    // Wire.render bounds the number of sections by the configured maximum
    // times sqrt(3), and advances a fixed tenth of a block each section.
    let limit = ((max as f32 * 3.0_f32.sqrt()) * 10.).ceil() as usize;
    let sections = ((distance * 10.).ceil() as usize).clamp(1, limit);
    Some(strip_mesh(
        delta,
        distance,
        f64::from(max),
        texture(wire),
        sections,
        0.1,
    ))
}

fn strip_mesh(
    delta: Point,
    distance: f64,
    max_distance: f64,
    texture: &'static str,
    sections: usize,
    step: f64,
) -> PreviewMesh {
    let dir = delta.map(|v| v / distance);
    let horizontal = dir[0].hypot(dir[2]);
    let up = if dir[0].abs() <= 0.01 && dir[2].abs() <= 0.01 {
        [1., 0., 0.]
    } else {
        [
            -dir[0] * dir[1] / horizontal,
            horizontal,
            -dir[2] * dir[1] / horizontal,
        ]
    };
    let right = [
        up[1] * dir[2] - up[2] * dir[1],
        up[2] * dir[0] - up[0] * dir[2],
        up[0] * dir[1] - up[1] * dir[0],
    ];
    let sag = |section: usize| {
        let t = section as f64 / sections as f64;
        ((2. * t - 1.).cosh() - 1.0_f64.cosh()) * distance / max_distance
            * f64::from(0.9_f32)
            * up[1].abs()
    };
    let mut quads = Vec::with_capacity(sections * 2);
    let mut light_samples = Vec::with_capacity(sections * 2);
    for section in 1..=sections {
        let offset = if section % 2 == 0 { 0.5 } else { 0. };
        let preceding_sag = sag(section - 1);
        let sample = section_light_sample(dir, up, section as f64 * step, preceding_sag);
        let first: Point = std::array::from_fn(|axis| sample[axis] - dir[axis] * step);
        let last: Point =
            std::array::from_fn(|axis| sample[axis] + up[axis] * (sag(section) - preceding_sag));
        for sign in [-1., 1.] {
            light_samples.push(sample);
            let vertex = |center: Point, side: f64, u: f32, v: f32| {
                let local: Point = std::array::from_fn(|axis| {
                    center[axis] + up[axis] * side * sign * 0.015 + right[axis] * side * 0.015
                });
                [
                    local[0] as f32,
                    local[1] as f32,
                    local[2] as f32,
                    u,
                    v + offset,
                ]
            };
            quads.push(Quad {
                vertices: [
                    vertex(first, 1., 0., 0.5),
                    vertex(first, -1., 0., 0.),
                    vertex(last, -1., 1., 0.),
                    vertex(last, 1., 1., 0.5),
                ],
            });
        }
    }
    PreviewMesh {
        texture,
        quads,
        light_samples,
    }
}

pub(crate) fn view_direction(yaw: f32, pitch: f32) -> Point {
    let yaw = f64::from(yaw).to_radians();
    let pitch = f64::from(pitch).to_radians();
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}

/// Java uses the effective attribute in every game mode since #394.
pub(crate) fn preview_reach(creative: bool, attribute: Option<f64>) -> f64 {
    attribute
        .filter(|value| value.is_finite() && (0.0..=64.0).contains(value))
        .unwrap_or(if creative { 5.0 } else { 4.5 })
}

fn segment(a: Point, b: Point) -> ItemDisplay {
    let delta: Point = std::array::from_fn(|i| b[i] - a[i]);
    let distance = length(delta);
    let [x, y, z] = delta.map(|v| v / distance);
    // Quaternion rotating +Z to the chord direction, including antiparallel.
    let rotation = if z < -0.999999 {
        [0.0, 1.0, 0.0, 0.0]
    } else {
        let norm = (2.0 * (1.0 + z)).sqrt();
        [
            (-y / norm) as f32,
            (x / norm) as f32,
            0.0,
            (norm * 0.5) as f32,
        ]
    };
    ItemDisplay {
        position: std::array::from_fn(|i| (a[i] + b[i]) * 0.5),
        rotation,
        // Models are half a block long and 0.03 blocks thick at unit scale.
        scale: (distance * 2.0) as f32,
        context: 0,
        interpolation: 0,
    }
}

fn model(wire: WireType) -> &'static str {
    match wire {
        WireType::Copper => "create_new_age:moddedmc/parts/wire/copper",
        WireType::Iron => "create_new_age:moddedmc/parts/wire/overcharged_iron",
        WireType::Gold => "create_new_age:moddedmc/parts/wire/overcharged_gold",
        WireType::Diamond => "create_new_age:moddedmc/parts/wire/overcharged_diamond",
    }
}

struct LegacyVisual {
    segments: Vec<(ItemDisplay, Option<i32>)>,
    stack: Vec<u8>,
}

impl LegacyVisual {
    fn new(wire: WireType, endpoints: [Point; 2], max: i32) -> Option<Self> {
        let points = curve(endpoints[0], endpoints[1], max);
        let segments = points
            .windows(2)
            .map(|p| (segment(p[0], p[1]), None))
            .collect();
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components": {"minecraft:item_model": model(wire)}
        }))
        .ok()?;
        Some(Self { segments, stack })
    }

    fn clear(&mut self, world: World<'_>, displays: Displays) {
        for (_, id) in &mut self.segments {
            if let Some(id) = id.take() {
                displays.remove(world, id);
            }
        }
    }

    fn refresh(&mut self, world: World<'_>, displays: Displays, entities: Entities) {
        for (transform, id) in &mut self.segments {
            let [x, y, z] = transform.position.map(|v| v.floor() as i32);
            let mut state = [UNLOADED_STATE];
            let loaded = world.read(&[Pos { x, y, z }], &mut state) && state[0] != UNLOADED_STATE;
            if !loaded {
                if let Some(old) = id.take() {
                    displays.remove(world, old);
                }
                continue;
            }
            // No metadata updates for stationary wires. Recreate only when
            // the host actually unloaded or removed the transient entity.
            if id.is_some_and(|old| entities.with_entity(world, old, |_| ()).is_none())
                && let Some(old) = id.take()
            {
                displays.remove(world, old);
            }
            if id.is_none() {
                *id = displays.spawn_item(world, &self.stack, transform);
            }
        }
    }
}

enum Geometry {
    Sampled {
        mesh: PreviewMesh,
        keys: Vec<String>,
    },
    Legacy(LegacyVisual),
}

struct Visual {
    wire: WireType,
    endpoints: [Point; 2],
    anchors: [Pos; 2],
    max: i32,
    geometry: Geometry,
}

fn mesh_key((a, b): Edge, part: usize) -> String {
    format!(
        "create_new_age:wire/{}_{}_{}/{}_{}_{}/{part}",
        a.x, a.y, a.z, b.x, b.y, b.z
    )
}

impl Visual {
    fn new(edge: Edge, wire: WireType, endpoints: [Point; 2], max: i32) -> Option<Self> {
        let geometry = if let Some(mesh) = placed_mesh(endpoints[0], endpoints[1], max, wire) {
            let keys = (0..mesh.quads.len().div_ceil(128))
                .map(|part| mesh_key(edge, part))
                .collect();
            Geometry::Sampled { mesh, keys }
        } else {
            Geometry::Legacy(LegacyVisual::new(wire, endpoints, max)?)
        };
        Some(Self {
            wire,
            endpoints,
            anchors: [edge.0, edge.1],
            max,
            geometry,
        })
    }

    fn clear(&mut self, world: World<'_>, meshes: WorldMeshesV2, displays: Displays) {
        match &mut self.geometry {
            Geometry::Sampled { keys, .. } => {
                for key in keys {
                    meshes.clear(world, key);
                }
            }
            Geometry::Legacy(visual) => visual.clear(world, displays),
        }
    }

    fn refresh(
        &mut self,
        world: World<'_>,
        meshes: WorldMeshesV2,
        displays: Displays,
        entities: Entities,
    ) {
        match &mut self.geometry {
            Geometry::Sampled { mesh, keys } => {
                // Each part contains whole pairs (128 is even). Refresh
                // cached geometry once per reconciliation to cover an
                // unload/reload between graph ticks; the host deduplicates.
                for (key, (quads, light_samples)) in keys
                    .iter()
                    .zip(mesh.quads.chunks(128).zip(mesh.light_samples.chunks(128)))
                {
                    meshes.publish(
                        world,
                        key,
                        &world_mesh::SampledMesh {
                            anchors: self.anchors,
                            distance: 64,
                            texture: mesh.texture,
                            origin: self.endpoints[0],
                            color: 0xffffffff,
                            quads,
                            light_samples,
                        },
                    );
                }
            }
            Geometry::Legacy(visual) => visual.refresh(world, displays, entities),
        }
    }
}

pub(crate) fn tick(world: World<'_>, edges: Vec<(Pos, Pos, WireType)>) {
    let (Some(&meshes), Some(&displays), Some(&entities)) =
        (MESHES.get(), DISPLAYS.get(), ENTITIES.get())
    else {
        return;
    };
    let mut worlds = VISUALS.lock().unwrap_or_else(PoisonError::into_inner);
    let visuals = worlds.entry(world.id()).or_default();
    let mut seen = HashSet::with_capacity(edges.len());
    let max = crate::config::get().wire_length;
    for (a, b, wire) in edges {
        let edge = canonical(a, b);
        let mut states = [UNLOADED_STATE; 2];
        if !world.read(&[edge.0, edge.1], &mut states) {
            continue;
        }
        let (Some(a_kind), Some(b_kind)) = (connector_kind(states[0]), connector_kind(states[1]))
        else {
            continue;
        };
        let endpoints = [endpoint(edge.0, a_kind), endpoint(edge.1, b_kind)];
        seen.insert(edge);
        if visuals
            .get(&edge)
            .is_some_and(|v| v.wire != wire || v.endpoints != endpoints || v.max != max)
            && let Some(mut visual) = visuals.remove(&edge)
        {
            visual.clear(world, meshes, displays);
        }
        if let Some(visual) = visuals.get_mut(&edge) {
            visual.refresh(world, meshes, displays, entities);
        } else if let Some(mut visual) = Visual::new(edge, wire, endpoints, max) {
            visual.refresh(world, meshes, displays, entities);
            visuals.insert(edge, visual);
        }
    }
    visuals.retain(|edge, visual| {
        let keep = seen.contains(edge);
        if !keep {
            visual.clear(world, meshes, displays);
        }
        keep
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placed_wire_uses_material_at_max_length_and_preserves_section_pairs() {
        let start = [0.5, 100.5, 4.5];
        let end = [16.5, 100.5, 4.5];
        for wire in [WireType::Copper, WireType::Iron, WireType::Gold, WireType::Diamond] {
            let Some(mesh) = placed_mesh(start, end, 16, wire) else {
                panic!("valid maximum-length connection");
            };
            assert_eq!(mesh.texture, texture(wire));
            assert_eq!(mesh.quads.len(), 320);
            assert_eq!(mesh.light_samples.len(), 320);
            assert!(
                mesh.light_samples
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|pair| pair[0] == pair[1])
            );
            assert_eq!(
                mesh.quads.chunks(128).map(<[_]>::len).collect::<Vec<_>>(),
                [128, 128, 64],
            );
            assert_eq!(mesh.light_samples[0], [0.1, 0., 0.]);
            assert!((mesh.light_samples[28][0] - 1.5).abs() < 1e-10);
            assert!(mesh.light_samples[28][1] < 0.);
            assert_eq!(mesh.quads[0].vertices[0][4], 0.5);
            assert_eq!(mesh.quads[2].vertices[0][4], 1.);
        }
    }

    #[test]
    fn street_light_anchor_and_vertical_wire_keep_released_geometry() {
        let connector = Pos { x: 0, y: 100, z: 0 };
        let lamp = Pos { x: 2, y: 100, z: 2 };
        let start = endpoint(connector, "create_new_age:electrical_connector");
        let end = endpoint(lamp, "create_new_age:street_light");
        assert_eq!(end, [2.5, 100.0625, 2.5]);
        let Some(diagonal) = placed_mesh(start, end, 16, WireType::Diamond) else {
            panic!("valid connector-to-lamp connection");
        };
        assert_eq!(diagonal.quads.len(), 58);
        let Some(vertical) = placed_mesh(start, [0.5, 103.5, 0.5], 16, WireType::Copper) else {
            panic!("valid vertical connection");
        };
        assert_eq!(vertical.quads.len(), 60);
        assert!(
            vertical
                .light_samples
                .iter()
                .all(|p| p[0] == 0. && p[2] == 0.)
        );
        assert!(placed_mesh(start, start, 16, WireType::Copper).is_none());
    }
}

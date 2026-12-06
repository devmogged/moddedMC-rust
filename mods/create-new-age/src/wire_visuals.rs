//! Stock-client projection of the released catenary wire. A bounded number
//! of transient, textured item displays replace the original client mesh.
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
};

use crate::wiring::{WireType, connector_kind};

type Edge = (Pos, Pos);
type Point = [f64; 3];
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

/// Native Wire.catenary sag projected onto the local up vector. Use two
/// sections per metre (rather than ten client mesh sections) to avoid
/// creating hundreds of networked entities per ordinary connection.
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
        match wire {
            WireType::Copper => "create_new_age:textures/wire/copper.png",
            WireType::Iron => "create_new_age:textures/wire/overcharged_iron.png",
            WireType::Gold => "create_new_age:textures/wire/overcharged_gold.png",
            WireType::Diamond => "create_new_age:textures/wire/overcharged_diamond.png",
        }
    };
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
    let sections = ((distance * 10.).ceil() as usize).clamp(1, 320);
    let step = 0.1_f64.max(distance / sections as f64);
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
    Some(PreviewMesh {
        texture,
        quads,
        light_samples,
    })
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

struct Visual {
    wire: WireType,
    endpoints: [Point; 2],
    segments: Vec<(ItemDisplay, Option<i32>)>,
    stack: Vec<u8>,
}

impl Visual {
    fn new(wire: WireType, endpoints: [Point; 2]) -> Option<Self> {
        let points = curve(endpoints[0], endpoints[1], crate::config::get().wire_length);
        let segments = points
            .windows(2)
            .map(|p| (segment(p[0], p[1]), None))
            .collect();
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components": {"minecraft:item_model": model(wire)}
        }))
        .ok()?;
        Some(Self {
            wire,
            endpoints,
            segments,
            stack,
        })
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

pub(crate) fn tick(world: World<'_>, edges: Vec<(Pos, Pos, WireType)>) {
    let (Some(&displays), Some(&entities)) = (DISPLAYS.get(), ENTITIES.get()) else {
        return;
    };
    let mut worlds = VISUALS.lock().unwrap_or_else(PoisonError::into_inner);
    let visuals = worlds.entry(world.id()).or_default();
    let mut seen = HashSet::with_capacity(edges.len());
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
            .is_some_and(|v| v.wire != wire || v.endpoints != endpoints)
            && let Some(mut visual) = visuals.remove(&edge)
        {
            visual.clear(world, displays);
        }
        if let Some(visual) = visuals.get_mut(&edge) {
            visual.refresh(world, displays, entities);
        } else if let Some(mut visual) = Visual::new(wire, endpoints) {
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
    fn preview_reach_uses_live_survival_attribute_and_host_creative_policy() {
        assert_eq!(preview_reach(false, Some(9.0)), 9.0);
        assert_eq!(preview_reach(false, Some(2.0)), 2.0);
        assert_eq!(preview_reach(false, Some(0.0)), 0.0);
        assert_eq!(preview_reach(false, Some(64.0)), 64.0);
        assert_eq!(preview_reach(false, Some(f64::NAN)), 4.5);
        assert_eq!(preview_reach(false, Some(65.0)), 4.5);
        assert_eq!(preview_reach(false, None), 4.5);
        assert_eq!(preview_reach(true, Some(4.5)), 4.5);
        assert_eq!(preview_reach(true, Some(9.0)), 9.0);
        assert_eq!(preview_reach(true, None), 5.0);
    }

    #[test]
    fn preview_distance_colors_and_packet_budget() {
        let start = [0.0; 3];
        let PreviewMesh { texture, quads, .. } =
            preview_mesh(start, [15.0, 0.0, 0.0], 16, WireType::Copper).unwrap();
        assert_eq!(texture, "create_new_age:textures/wire/copper.png");
        assert_eq!(quads.len(), 300);
        assert_eq!(quads[0].vertices[0][0], 0.);
        assert_eq!(quads.last().unwrap().vertices[3][0], 15.);
        assert_eq!(quads[0].vertices[0][4], 0.5);
        assert_eq!(quads[2].vertices[0][4], 1.);
        assert_eq!(
            preview_mesh(start, [16.0, 0.0, 0.0], 16, WireType::Gold)
                .unwrap()
                .texture,
            "create_new_age:textures/wire/red.png"
        );
        assert_eq!(
            preview_mesh(start, [32.0, 0.0, 0.0], 16, WireType::Iron)
                .unwrap()
                .quads
                .len(),
            640
        );
        assert!(preview_mesh(start, [32.01, 0.0, 0.0], 16, WireType::Iron).is_none());
        assert!(preview_mesh(start, [f64::NAN, 0.0, 0.0], 16, WireType::Iron).is_none());
    }

    #[test]
    fn section_light_sample_retains_preceding_sag_at_block_boundary() {
        let origin = [0.5, 100.1, 0.5];
        let dir = [1., 0., 0.];
        let up = [0., 1., 0.];
        let sag = |section: usize| {
            let t = section as f64 / 40.;
            ((2. * t - 1.).cosh() - 1.0_f64.cosh()) * 4. / 16. * f64::from(0.9_f32)
        };
        let mesh = preview_mesh(origin, [4.5, 100.1, 0.5], 16, WireType::Copper).unwrap();
        let section = (1..=40)
            .find(|&s| origin[1] + sag(s - 1) >= 100. && origin[1] + sag(s) < 100.)
            .expect("released catenary crosses the integer Y boundary");
        let sample = section_light_sample(dir, up, section as f64 * 0.1, sag(section - 1));
        assert_eq!((origin[1] + sample[1]).floor(), 100.);
        let pair = (section - 1) * 2..section * 2;
        assert_eq!(mesh.light_samples[pair.clone()], [sample, sample]);
        for quad in &mesh.quads[pair] {
            let end_y = (f64::from(quad.vertices[2][1]) + f64::from(quad.vertices[3][1])) / 2.;
            assert_eq!((origin[1] + end_y).floor(), 99.);
            let start_y = (f64::from(quad.vertices[0][1]) + f64::from(quad.vertices[1][1])) / 2.;
            assert!((start_y - sample[1]).abs() < 1e-6);
        }
    }

    #[test]
    fn view_direction_matches_java_yaw_and_pitch() {
        assert_eq!(view_direction(0.0, 0.0), [0., 0., 1.]);
        assert!((view_direction(90.0, 0.0)[0] + 1.0).abs() < 1e-12);
        assert!((view_direction(0.0, 90.0)[1] + 1.0).abs() < 1e-12);
    }

    #[test]
    fn catenary_matches_release_sag_and_endpoint_geometry() {
        let points = curve([0.5, 10.5, 0.5], [16.5, 10.5, 0.5], 16);
        assert_eq!(points.len(), 33);
        assert_eq!(points[0], [0.5, 10.5, 0.5]);
        assert_eq!(points[32], [16.5, 10.5, 0.5]);
        assert!(
            (points[16][1] - (10.5 + (1.0 - 1.0_f64.cosh()) * f64::from(0.9_f32))).abs() < 1e-9
        );
        let vertical = curve([0.0; 3], [0.0, 4.0, 0.0], 16);
        assert_eq!(vertical[4], [0.0, 2.0, 0.0]);
        assert!(curve([0.0; 3], [0.0; 3], 16).is_empty());
        assert_eq!(curve([0.0; 3], [1000.0, 0.0, 0.0], 1000).len(), 129);
        let p = Pos { x: 0, y: 10, z: 0 };
        assert_eq!(
            endpoint(p, "create_new_age:street_light"),
            [0.5, 10.0625, 0.5]
        );
        assert_eq!(
            endpoint(p, "create_new_age:electrical_connector"),
            [0.5, 10.5, 0.5]
        );
    }

    #[test]
    fn segment_transforms_are_normalized_and_finite() {
        for b in [[0.0, 0.0, -0.5], [0.0, 0.5, 0.0], [0.3, 0.4, 0.0]] {
            let s = segment([0.0; 3], b);
            assert!((s.scale - 1.0).abs() < 1e-6);
            assert!((s.rotation.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-6);
            assert_eq!(s.position, b.map(|v| v * 0.5));
        }
    }
}

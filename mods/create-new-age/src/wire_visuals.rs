//! Stock-client projection of the released catenary wire. A bounded number
//! of transient, textured item displays replace the original client mesh.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::CollisionBox,
    content::{UNLOADED_STATE, World},
    entities::{self, Entities, EntitiesExtension},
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

/// Private particle approximation of the original first-person textured mesh.
/// Preserve the inclusive red threshold and strict twice-length cutoff.
pub(crate) fn preview_points(
    start: Point,
    end: Point,
    max: i32,
    wire: WireType,
) -> (Vec<Point>, [u8; 3]) {
    let distance = length(std::array::from_fn(|i| end[i] - start[i]));
    let max_distance = f64::from(max);
    if !distance.is_finite() || distance > max_distance * 2.0 || max <= 0 {
        return (Vec::new(), [0; 3]);
    }
    // Average opaque pixels of the four released wire textures.
    let color = if distance >= max_distance {
        [255, 0, 0]
    } else {
        match wire {
            WireType::Copper => [206, 107, 86],
            WireType::Iron => [232, 234, 235],
            WireType::Gold => [249, 212, 59],
            WireType::Diamond => [76, 220, 202],
        }
    };
    (sample_curve(start, end, max, 4.0, 64), color)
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

/// Match the current host's Java block interaction range. Survival and
/// adventure use the effective attribute; the host still fixes creative
/// reach at five blocks. Retain the default on older hosts.
pub(crate) fn preview_reach(creative: bool, attribute: Option<f64>) -> f64 {
    if creative {
        5.0
    } else {
        attribute
            .filter(|value| value.is_finite() && (0.0..=64.0).contains(value))
            .unwrap_or(4.5)
    }
}

/// Ray entry distance into the actual collision boxes of the reported block.
/// This approximates nonconnector outline hits until #394 exposes those.
pub(crate) fn collider_distance(
    eye: Point,
    direction: Point,
    range: f64,
    pos: Pos,
    boxes: &[CollisionBox],
) -> Option<f64> {
    let origin = [pos.x, pos.y, pos.z].map(f64::from);
    boxes
        .iter()
        .filter_map(|bounds| {
            let (mut near, mut far) = (0.0_f64, range);
            for i in 0..3 {
                let lo = origin[i] + bounds.min[i] - eye[i];
                let hi = origin[i] + bounds.max[i] - eye[i];
                if direction[i].abs() < 1e-12 {
                    if lo > 0.0 || hi < 0.0 {
                        return None;
                    }
                    continue;
                }
                let a = lo / direction[i];
                let b = hi / direction[i];
                near = near.max(a.min(b));
                far = far.min(a.max(b));
                if near > far {
                    return None;
                }
            }
            Some(near)
        })
        .min_by(f64::total_cmp)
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
        assert_eq!(preview_reach(true, Some(4.5)), 5.0);
        assert_eq!(preview_reach(true, Some(9.0)), 5.0);
    }

    #[test]
    fn preview_distance_colors_and_packet_budget() {
        let start = [0.0; 3];
        let (samples, color) = preview_points(start, [15.0, 0.0, 0.0], 16, WireType::Copper);
        assert_eq!(color, [206, 107, 86]);
        assert_eq!(samples.first(), Some(&start));
        assert_eq!(samples.last(), Some(&[15.0, 0.0, 0.0]));
        assert_eq!(
            preview_points(start, [16.0, 0.0, 0.0], 16, WireType::Gold).1,
            [255, 0, 0]
        );
        assert_eq!(
            preview_points(start, [32.0, 0.0, 0.0], 16, WireType::Iron)
                .0
                .len(),
            65
        );
        assert!(
            preview_points(start, [32.01, 0.0, 0.0], 16, WireType::Iron)
                .0
                .is_empty()
        );
        assert!(
            preview_points(start, [f64::NAN, 0.0, 0.0], 16, WireType::Iron)
                .0
                .is_empty()
        );
    }

    #[test]
    fn view_ray_intersects_partial_collision_and_misses_off_axis() {
        let block = Pos { x: 0, y: 0, z: 2 };
        let shape = [CollisionBox {
            min: [0.25, 0.0, 0.5],
            max: [0.75, 1.0, 1.0],
        }];
        let forward = view_direction(0.0, 0.0);
        assert_eq!(
            collider_distance([0.5, 0.5, 0.0], forward, 4.5, block, &shape),
            Some(2.5)
        );
        assert_eq!(
            collider_distance([0.1, 0.5, 0.0], forward, 4.5, block, &shape),
            None
        );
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

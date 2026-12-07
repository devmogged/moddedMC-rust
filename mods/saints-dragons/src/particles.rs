//! Released dragon particle effects and stock-client fallbacks.
use moddedmc_api::{
    Pos,
    content::{UNLOADED_STATE, World},
    effects::ParticleOption,
    entities::{Entity, EntityView},
    tick_count,
};
use std::{collections::HashMap, sync::Mutex};

use crate::{EFFECTS, flight};

/// DragonEntity.spawnClientEventParticles: seven hearts or smoke across the body.
pub fn tame(world: World<'_>, mob: Entity<'_>, happy: bool) {
    let (Some(effects), Some(view), Some(body)) = (EFFECTS.get(), mob.view(), mob.body()) else {
        return;
    };
    let particle = if happy {
        "minecraft:heart"
    } else {
        "minecraft:smoke"
    };
    let [x, y, z] = view.position;
    let width = body.max[0] - body.min[0];
    let height = body.max[1] - body.min[1];
    for _ in 0..7 {
        let at = [
            x + (unit_random() * 2.0 - 1.0) * width,
            y + unit_random() * height + 0.5,
            z + (unit_random() * 2.0 - 1.0) * width,
        ];
        effects.particles(world, particle, at, [0.0; 3], 0.02, 1);
    }
}

fn unit_random() -> f64 {
    crate::ai::random(1_000_000) as f64 / 1_000_000.0
}

// Vanilla fluid height for an exposed water block: source and falling water
// have eight ninths of a block, and flowing water decreases with LEVEL.
fn water_height(selector: &str) -> f64 {
    let level = selector
        .split(['[', ',', ']'])
        .find_map(|property| property.strip_prefix("level=")?.parse::<u32>().ok())
        .unwrap_or(0);
    f64::from(8 - if level < 8 { level } else { 0 }) / 9.0
}

fn wake_sample(
    water: [f64; 3],
    width: f64,
    direction: [f64; 2],
    random: [f64; 3],
) -> ([f64; 3], f32) {
    let radius = (width * 0.35).max(0.85);
    let lateral = (random[0] - 0.5) * radius * 2.0;
    let trailing = -random[1] * (width * 0.65).max(1.2);
    (
        [
            water[0] - direction[1] * lateral + direction[0] * trailing,
            water[1] + 0.025,
            water[2] + direction[0] * lateral + direction[1] * trailing,
        ],
        (width * (0.45 + random[2] * 0.18)).max(1.1) as f32,
    )
}

#[derive(Clone, Copy, Default)]
struct FlightEffects {
    tick: u64,
    aerial: bool,
    takeoff: bool,
}

static FLIGHT_EFFECTS: Mutex<Option<HashMap<i32, FlightEffects>>> = Mutex::new(None);

pub(crate) fn flight_effects(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    clip: Option<&str>,
) {
    let now = tick_count();
    let combat_flying = match crate::MOBS.get().and_then(|mobs| mobs.kind(mob)) {
        Some("saintsdragons:volitans") => crate::combat_volitans::rescue_state(mob).1,
        Some("saintsdragons:raevyx") => crate::combat_raevyx::rescue_state(mob).1,
        Some("saintsdragons:ignivorus") => crate::combat_ignivorus::rescue_state(mob).1,
        _ => false,
    };
    let aerial =
        flight::active(mob.id()) || crate::rider_flight::airborne(mob.id(), now) || combat_flying;
    let rider_clip = crate::rider_flight::visual_clip(mob.id(), now);
    let takeoff = flight::autonomous_takeoff(mob.id())
        || rider_clip == Some("takeoff")
        || clip == Some("takeoff");
    let landing = flight::landing(mob.id()) == Some(true)
        || matches!(rider_clip, Some("landing" | "landed"))
        || matches!(clip, Some("landing" | "landed"));
    let previous = {
        let mut lock = FLIGHT_EFFECTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let states = lock.get_or_insert_default();
        if now.is_multiple_of(100) {
            states.retain(|_, state| now.saturating_sub(state.tick) <= 2);
        }
        states
            .insert(
                mob.id(),
                FlightEffects {
                    tick: now,
                    aerial: (aerial || takeoff) && (!view.on_ground || takeoff),
                    takeoff,
                },
            )
            .filter(|state| now.saturating_sub(state.tick) <= 1)
            .unwrap_or_default()
    };
    if mob
        .water_contact()
        .is_some_and(|(water, _, lava)| water || lava)
    {
        return;
    }
    if takeoff && !previous.takeoff {
        ground_dust_burst(world, mob, view, 48, 0.65);
    } else if previous.aerial && !previous.takeoff && view.on_ground && !takeoff {
        ground_dust_burst(world, mob, view, 56, 0.78);
    }
    if !aerial
        || view.on_ground
        || takeoff
        || landing
        || !(now.wrapping_add(mob.id() as u64)).is_multiple_of(3)
    {
        return;
    }
    flight_dust(world, mob, view);
    flight_wake(world, mob, view);
}

/// RideableFlyingDragon.tickNearWaterFlightSplash: sample exposed water under
/// the nine body probes and emit the released four-frame wake behind the dragon.
fn flight_wake(world: World<'_>, mob: Entity<'_>, view: EntityView) {
    let (Some(body), Some(effects), Some(content)) =
        (mob.body(), EFFECTS.get(), crate::CONTENT.get())
    else {
        return;
    };
    let [x, _, z] = view.position;
    let mut best: Option<[f64; 3]> = None;
    for x in [x, body.min[0] + 0.35, body.max[0] - 0.35] {
        for z in [z, body.min[2] + 0.35, body.max[2] - 0.35] {
            let start = flight::cell([x, body.min[1], z]);
            for y in (start.y - 10..=start.y).rev() {
                let pos = Pos { y, ..start };
                if !crate::eggs::water_at(world, pos)
                    || crate::eggs::water_at(world, Pos { y: y + 1, ..pos })
                {
                    continue;
                }
                let mut state = [UNLOADED_STATE];
                if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
                    break;
                }
                let height = content
                    .describe_state(state[0])
                    .map_or(8.0 / 9.0, |selector| water_height(&selector));
                let surface = f64::from(y) + height;
                if body.min[1] - surface >= -0.25 && best.is_none_or(|point| surface > point[1]) {
                    best = Some([x, surface, z]);
                }
                break;
            }
        }
    }
    let Some(water) = best else {
        return;
    };
    let speed = view.motion[0].hypot(view.motion[2]);
    let direction = if speed * speed > 1.0e-5 {
        [view.motion[0] / speed, view.motion[2] / speed]
    } else {
        let yaw = f64::from(view.yaw).to_radians();
        [-yaw.sin(), yaw.cos()]
    };
    let yaw = (-direction[0]).atan2(direction[1]).to_degrees() as f32;
    let width = body.max[0] - body.min[0];
    let count = (width * 0.45).ceil().clamp(1.0, 3.0) as u32;
    for _ in 0..count {
        let (at, scale) = wake_sample(
            water,
            width,
            direction,
            std::array::from_fn(|_| unit_random()),
        );
        if !cfg!(feature = "original-assets") || !crate::vfx::water_wake(world, at, yaw, scale) {
            effects.particles(
                world,
                "minecraft:splash",
                at,
                [f64::from(scale) * 0.35, 0.02, f64::from(scale) * 0.35],
                0.0,
                6,
            );
        }
    }
}

#[test]
fn wake_samples_released_water_heights_and_trailing_geometry() {
    assert_eq!(water_height("minecraft:water[level=0]"), 8.0 / 9.0);
    assert_eq!(water_height("minecraft:water[level=7]"), 1.0 / 9.0);
    assert_eq!(water_height("minecraft:water[level=12]"), 8.0 / 9.0);
    let (at, scale) = wake_sample([0.0, 64.0, 0.0], 4.0, [0.0, 1.0], [1.0, 1.0, 0.0]);
    assert!((at[0] + 1.4).abs() < 1e-9);
    assert!((at[1] - 64.025).abs() < 1e-9);
    assert!((at[2] + 2.6).abs() < 1e-9);
    assert!((scale - 1.8).abs() < 1e-6);
}

/// The released oriented 16-tick SonicRingData cue.
pub fn dive_sonic_ring(world: World<'_>, mob: Entity<'_>, view: EntityView, direction: [f64; 3]) {
    let (Some(effects), Some(body)) = (EFFECTS.get(), mob.body()) else {
        return;
    };
    let width = body.max[0] - body.min[0];
    let height = body.max[1] - body.min[1];
    let origin = flight::add(
        [
            view.position[0],
            view.position[1] + height * 0.52,
            view.position[2],
        ],
        direction.map(|d| d * (width * 0.6).max(1.6)),
    );
    let yaw = direction[0].atan2(direction[2]);
    let pitch = (-direction[1]).asin();
    let scale = 5.0 + unit_random() * 1.1;
    if crate::vfx::sonic_ring(world, origin, yaw, pitch, scale) {
        return;
    }
    // Stock particle fallback when display allocation fails.
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let radius = scale * 0.5;
    for i in 0..24 {
        let angle = std::f64::consts::TAU * f64::from(i) / 24.0;
        let (s, c) = angle.sin_cos();
        let offset = [
            radius * (c * cy + s * sy * sp),
            radius * s * cp,
            radius * (-c * sy + s * cy * sp),
        ];
        effects.particles(
            world,
            "minecraft:cloud",
            flight::add(origin, offset),
            [0.0; 3],
            0.0,
            1,
        );
    }
}

fn emit_dust(world: World<'_>, at: [f64; 3], velocity: [f64; 3]) {
    dragon_dust(world, at, velocity, 1.0, 0, 128.0);
}

pub(crate) fn dragon_dust(
    world: World<'_>,
    at: [f64; 3],
    spread: [f64; 3],
    speed: f32,
    count: u32,
    range: f32,
) {
    let Some(effects) = EFFECTS.get() else { return };
    if !cfg!(feature = "original-assets")
        || !effects.custom_particles(
            world,
            "saintsdragons:dragon_dust",
            at,
            spread,
            speed,
            count,
            range,
        )
    {
        effects.particles(world, "minecraft:cloud", at, spread, speed, count);
    }
}

fn dust_viewers(world: World<'_>) -> Vec<(i32, [f64; 3])> {
    let Some(entities) = crate::ENTITIES.get() else {
        return Vec::new();
    };
    entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |player| player.view().map(|v| (id, v.position)))
                .flatten()
        })
        .collect()
}

fn receives_dust(player: [f64; 3], origin: [f64; 3], at: [f64; 3], radius: f64) -> bool {
    flight::length_squared(flight::offset(player, at)) <= radius * radius
        || flight::length_squared(flight::offset(player, origin)) <= radius * radius
}

/// RaevyxGroundRendAbility and StegonautGroundSlamAbility send forced dust
/// to each viewer within range of either the particle or the dragon.
fn targeted_dust(
    world: World<'_>,
    origin: [f64; 3],
    at: [f64; 3],
    velocity: [f64; 3],
    viewers: &[(i32, [f64; 3])],
    radius: f64,
) {
    let (Some(effects), Some(entities)) = (EFFECTS.get(), crate::ENTITIES.get()) else {
        return;
    };
    for &(id, player) in viewers {
        if !receives_dust(player, origin, at, radius) {
            continue;
        }
        if !cfg!(feature = "original-assets")
            || entities.with_entity(world, id, |player| {
                effects.private_custom_particle(player, "saintsdragons:dragon_dust", at, velocity)
            }) != Some(true)
        {
            effects.particles_with_options(
                world,
                "minecraft:cloud",
                at,
                velocity,
                1.0,
                0,
                ParticleOption::None,
                Some(id),
            );
        }
    }
}

fn ground_dust_burst(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    count: usize,
    radius_scale: f64,
) {
    let Some(body) = mob.body() else { return };
    let radius = ((body.max[0] - body.min[0]) * radius_scale).max(1.35);
    for _ in 0..count {
        let (sin, cos) = (unit_random() * std::f64::consts::TAU).sin_cos();
        let distance = radius * (0.3 + unit_random());
        let speed = 0.28 + unit_random() * 0.34;
        emit_dust(
            world,
            [
                view.position[0] + cos * distance,
                body.min[1] + 0.08,
                view.position[2] + sin * distance,
            ],
            [cos * speed, 0.08 + unit_random() * 0.14, sin * speed],
        );
    }
}

/// RideableFlyingDragon.tickNearGroundFlightDust.
fn flight_dust(world: World<'_>, mob: Entity<'_>, view: EntityView) {
    let Some(body) = mob.body() else {
        return;
    };
    let [x, _, z] = view.position;
    let mut best: Option<[f64; 3]> = None;
    for x in [x, body.min[0] + 0.35, body.max[0] - 0.35] {
        for z in [z, body.min[2] + 0.35, body.max[2] - 0.35] {
            let start = flight::cell([x, body.min[1], z]);
            for y in (start.y - 10..=start.y).rev() {
                let pos = Pos { y, ..start };
                if world.fluid_id(pos).as_deref() != Some("minecraft:empty") {
                    return;
                }
                let Some(shape) = world.collision_shape(pos) else {
                    return;
                };
                let Some(top) = shape.iter().map(|b| b.max[1]).reduce(f64::max) else {
                    continue;
                };
                let ground = f64::from(y) + top;
                if body.min[1] - ground >= -0.25 && best.is_none_or(|p| ground > p[1]) {
                    best = Some([x, ground, z]);
                }
                break;
            }
        }
    }
    let Some([x, y, z]) = best else { return };
    let radius = ((body.max[0] - body.min[0]) * 0.42).max(0.9);
    let speed = view.motion[0].hypot(view.motion[2]);
    let drift = if speed > 0.003 {
        [
            -0.08 * view.motion[0] / speed,
            -0.08 * view.motion[2] / speed,
        ]
    } else {
        [0.0; 2]
    };
    for _ in 0..9 {
        let angle = unit_random() * std::f64::consts::TAU;
        let distance = radius * unit_random();
        let (sin, cos) = angle.sin_cos();
        let radial_speed = 0.04 + unit_random() * 0.07;
        emit_dust(
            world,
            [x + cos * distance, y + 0.08, z + sin * distance],
            [
                drift[0] + cos * radial_speed,
                0.03 + unit_random() * 0.06,
                drift[1] + sin * radial_speed,
            ],
        );
    }
}

/// RaevyxGroundRendAbility: start/end dust and the initial falling blocks.
pub fn rend(world: World<'_>, mob: Entity<'_>, view: EntityView, age: i32, direction: [f64; 3]) {
    let Some(body) = mob.body() else {
        return;
    };
    let width = body.max[0] - body.min[0];
    let [x, _, z] = view.position;
    let y = body.min[1] + 0.08;
    let burst = match age {
        1 => Some((32, 0.95, 0.28)),
        62 => Some((42, 1.15, 0.34)),
        _ => None,
    };
    if age == 1 {
        crate::vfx::impact_ring(world, [x, body.min[1], z], 0.35);
    }
    if let Some((count, radius_scale, speed)) = burst
        && !matches!(
            world.fluid_id(flight::cell(view.position)).as_deref(),
            Some(
                "minecraft:water"
                    | "minecraft:flowing_water"
                    | "minecraft:lava"
                    | "minecraft:flowing_lava"
            )
        )
    {
        let radius = (width * radius_scale).max(1.4);
        let viewers = dust_viewers(world);
        for _ in 0..count {
            let (sin, cos) = (unit_random() * std::f64::consts::TAU).sin_cos();
            let distance = radius * (0.2 + unit_random() * 0.9);
            targeted_dust(
                world,
                view.position,
                [x + cos * distance, y, z + sin * distance],
                [
                    direction[0] * (0.12 + unit_random() * speed)
                        + cos * (0.05 + unit_random() * 0.08),
                    0.06 + unit_random() * 0.12,
                    direction[2] * (0.12 + unit_random() * speed)
                        + sin * (0.05 + unit_random() * 0.08),
                ],
                &viewers,
                128.0,
            );
        }
    }
    let right = [-direction[2], 0.0, direction[0]];
    if age == 23 {
        let radius = (width * 0.55).max(1.15);
        for _ in 0..7 {
            let forward = (unit_random() * 1.35 - 0.25) * radius;
            let lateral = (unit_random() - 0.5) * radius * 1.4;
            let offset = flight::add(direction.map(|d| d * forward), right.map(|d| d * lateral));
            let start = flight::cell([x + offset[0], body.min[1] + 0.5, z + offset[2]]);
            for dy in 0..=5 {
                let pos = Pos {
                    y: start.y - dy,
                    ..start
                };
                if world.block_solid(pos) != Some(true) {
                    continue;
                }
                let mut state = [moddedmc_api::content::UNLOADED_STATE];
                if !world.read(&[pos], &mut state)
                    || state[0] == moddedmc_api::content::UNLOADED_STATE
                {
                    break;
                }
                if crate::CONTENT
                    .get()
                    .and_then(|c| c.describe_state(state[0]))
                    .as_deref()
                    == Some("minecraft:bedrock")
                {
                    break;
                }
                let norm = flight::length_squared(offset).sqrt();
                let outward = if norm < 0.01 {
                    direction
                } else {
                    offset.map(|v| v / norm)
                };
                let side = 0.08 + unit_random() * 0.16;
                crate::combat_volitans::timed_slam_debris(
                    world,
                    state[0],
                    [
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.55,
                        f64::from(pos.z) + 0.5,
                    ],
                    [
                        outward[0] * side,
                        0.42 + unit_random() * 0.28,
                        outward[2] * side,
                    ],
                    34,
                );
                break;
            }
        }
    }
}

fn rend_ground_block(selector: &str) -> bool {
    !matches!(
        selector.split('[').next().unwrap_or(selector),
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:lava"
    )
}

fn rend_ground(world: World<'_>, at: [f64; 3]) -> Option<([f64; 3], u32)> {
    let content = crate::CONTENT.get()?;
    let mut pos = flight::cell(at);
    let mut state = [UNLOADED_STATE];
    for _ in 0..2 {
        if !world.read(&[pos], &mut state) {
            return None;
        }
        if rend_ground_block(&content.describe_state(state[0])?) {
            return Some(([at[0], f64::from(pos.y) + 1.02, at[2]], state[0]));
        }
        pos.y -= 1;
    }
    None
}

fn rend_link(
    previous: Option<[f64; 3]>,
    current: [f64; 3],
    fallback: impl FnOnce() -> Option<[f64; 3]>,
) -> Option<[f64; 3]> {
    let distance = |from| flight::length_squared(flight::offset(current, from));
    previous
        .filter(|&from| distance(from) <= 16.0)
        .or_else(fallback)
        .filter(|&from| distance(from) >= 0.04)
}

/// Raevyx.spawnGroundRendTrailParticles samples the actual surface behind each foot.
pub fn rend_trail(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    direction: [f64; 3],
    speed: f64,
    anchors: &mut [Option<[f64; 3]>; 2],
) {
    let length_squared = direction[0].powi(2) + direction[2].powi(2);
    let (Some(effects), Some(body)) = (EFFECTS.get(), mob.body()) else {
        *anchors = [None; 2];
        return;
    };
    if !view.on_ground || speed <= 0.0 || length_squared < 1.0e-6 {
        *anchors = [None; 2];
        return;
    }
    let length = length_squared.sqrt();
    let dir = [direction[0] / length, 0.0, direction[2] / length];
    let right = [-dir[2], 0.0, dir[0]];
    let width = body.max[0] - body.min[0];
    let spread = width * 0.26;
    let at = |lateral: f64| {
        [
            view.position[0] - dir[0] * width * 0.42 + right[0] * lateral,
            body.min[1] - 0.2,
            view.position[2] - dir[2] * width * 0.42 + right[2] * lateral,
        ]
    };
    for i in -2..=2 {
        let sample = at(f64::from(i) * spread * 0.6 + (unit_random() - 0.5) * 0.14);
        if let Some((point, state)) = rend_ground(world, sample) {
            effects.particles_with_options(
                world,
                "minecraft:block",
                point,
                [
                    -dir[0] * 0.12 + (unit_random() - 0.5) * 0.08,
                    0.08 + unit_random() * 0.10,
                    -dir[2] * 0.12 + (unit_random() - 0.5) * 0.08,
                ],
                1.0,
                0,
                ParticleOption::Block(state),
                None,
            );
        }
    }
    for (anchor, side) in anchors.iter_mut().zip([-0.85, 0.85]) {
        let sample = at(spread * side);
        let previous = anchor.take();
        let Some((current, _)) = rend_ground(world, sample) else {
            continue;
        };
        *anchor = Some(current);
        if let Some(start) = rend_link(previous, current, || {
            rend_ground(world, flight::add(sample, dir.map(|v| -1.1 * v))).map(|(point, _)| point)
        }) {
            crate::vfx::arc(
                world,
                start,
                current,
                false,
                5,
                0.56 + unit_random() as f32 * 0.14,
            );
            effects.particles(
                world,
                "minecraft:electric_spark",
                std::array::from_fn(|i| (start[i] + current[i]) * 0.5),
                [0.03, 0.02, 0.03],
                0.0,
                1,
            );
        }
    }
}

#[test]
fn rend_trail_links_nearby_anchors_and_uses_fallback_after_a_gap() {
    let current = [0.0; 3];
    let fallback = || Some([-1.1, 0.0, 0.0]);
    let near = [-4.0, 0.0, 0.0];
    assert_eq!(rend_link(Some(near), current, fallback), Some(near));
    assert_eq!(
        rend_link(Some([-4.1, 0.0, 0.0]), current, fallback),
        fallback()
    );
    assert_eq!(rend_link(Some([-0.19, 0.0, 0.0]), current, fallback), None);
    assert_eq!(rend_link(None, current, || None), None);
}

#[test]
fn rend_trail_accepts_waterlogged_blocks_and_ignores_liquid_and_air() {
    assert!(rend_ground_block(
        "minecraft:oak_trapdoor[waterlogged=true]"
    ));
    assert!(!rend_ground_block("minecraft:water[level=3]"));
    assert!(!rend_ground_block("minecraft:lava[level=0]"));
    assert!(!rend_ground_block("minecraft:cave_air"));
}

/// RaevyxDiveImpactAbility.spawnGroundDust: radial dust with released speed/count.
pub fn dive_impact(world: World<'_>, at: [f64; 3], power: f64, yaw: f32) {
    crate::vfx::ground_crack(world, at, yaw);
    crate::vfx::impact_ring(world, at, (0.8 + power * 0.55) as f32);
    let Some(effects) = EFFECTS.get() else { return };
    let count = dive_dust_count(power);
    let speed = 0.18 + power * 0.22;
    for i in 0..count {
        let angle = std::f64::consts::TAU * f64::from(i) / f64::from(count);
        effects.particles(
            world,
            "minecraft:cloud",
            [at[0], at[1] + 0.08, at[2]],
            [
                angle.cos() * speed,
                0.08 + power * 0.08,
                angle.sin() * speed,
            ],
            1.0,
            0,
        );
    }
    if let Some(content) = crate::CONTENT.get()
        && let Some((position, state)) = dive_ground_sample(at, |pos| {
            let mut state = [UNLOADED_STATE];
            if !world.read(&[pos], &mut state) {
                return None;
            }
            rend_ground_block(&content.describe_state(state[0])?).then_some(state[0])
        })
    {
        effects.particles_with_options(
            world,
            "minecraft:block",
            position,
            [2.0 + power * 2.0, 0.25, 2.0 + power * 2.0],
            (0.22 + power * 0.15) as f32,
            35 + (power * 35.0) as u32,
            ParticleOption::Block(state),
            None,
        );
    }
}

// RaevyxDiveImpactAbility.java:194-207: sample just below the feet,
// fall back one block for air/liquid, and emit at the selected block's top.
fn dive_ground_sample(
    at: [f64; 3],
    mut sample: impl FnMut(Pos) -> Option<u32>,
) -> Option<([f64; 3], u32)> {
    let mut pos = flight::cell([at[0], at[1] - 0.1, at[2]]);
    for _ in 0..2 {
        if let Some(state) = sample(pos) {
            return Some(([at[0], f64::from(pos.y) + 1.05, at[2]], state));
        }
        pos.y -= 1;
    }
    None
}

fn dive_dust_count(power: f64) -> u32 {
    18 + (power * 18.0) as u32
}

fn slam_dust(second: bool) -> (f64, u32, u32, f64) {
    if second {
        (7.0, 70, 38, 0.36)
    } else {
        (5.0, 42, 0, 0.24)
    }
}

fn slam_dust_sample(radius: f64, base_speed: f64, random: [f64; 4]) -> ([f64; 3], [f64; 3]) {
    let (sin, cos) = (random[0] * std::f64::consts::TAU).sin_cos();
    let distance = radius * (0.25 + random[1] * 0.85);
    let speed = base_speed + random[2] * 0.28;
    (
        [cos * distance, 0.08, sin * distance],
        [cos * speed, 0.08 + random[3] * 0.16, sin * speed],
    )
}

/// GroundSlamAbility.spawnDustBurst: radial dust, targeted to nearby viewers,
/// plus actual dirt block particles on the second impact.
pub fn stegonaut_slam(world: World<'_>, origin: [f64; 3], ground_y: f64, second: bool) {
    let Some(effects) = EFFECTS.get() else {
        return;
    };
    let (radius, dust_count, dirt_count, base_speed) = slam_dust(second);
    let center = [origin[0], ground_y, origin[2]];
    let viewers = dust_viewers(world);
    for _ in 0..dust_count {
        let (offset, velocity) =
            slam_dust_sample(radius, base_speed, std::array::from_fn(|_| unit_random()));
        let at = flight::add(center, offset);
        targeted_dust(world, origin, at, velocity, &viewers, 56.0);
    }
    if let Some(dirt) = crate::CONTENT
        .get()
        .and_then(|content| content.state("minecraft:dirt"))
    {
        for _ in 0..dirt_count {
            let (sin, cos) = (unit_random() * std::f64::consts::TAU).sin_cos();
            let distance = radius * unit_random();
            effects.particles_with_options(
                world,
                "minecraft:block",
                [
                    center[0] + cos * distance,
                    ground_y + 0.2,
                    center[2] + sin * distance,
                ],
                [0.0; 3],
                (0.18 + unit_random() * 0.12) as f32,
                1,
                ParticleOption::Block(dirt),
                None,
            );
        }
    }
}

/// AtroxiiaHelheimQuakeAbility.performQuakeImpact: one forced ice burst.
fn quake_particle(position: [f64; 3], min_y: f64) -> ([f64; 3], [f64; 3], f32, u32, f32) {
    (
        [position[0], min_y + 0.12, position[2]],
        [0.0; 3],
        0.0,
        0,
        256.0,
    )
}

pub fn quake(world: World<'_>, mob: Entity<'_>, age: i64) {
    if !matches!(age, 18 | 36) {
        return;
    }
    if let (Some(effects), Some(view), Some(body)) = (EFFECTS.get(), mob.view(), mob.body()) {
        let (position, spread, speed, count, radius) = quake_particle(view.position, body.min[1]);
        effects.custom_particles(
            world,
            "saintsdragons:atroxiia_ice_burst",
            position,
            spread,
            speed,
            count,
            radius,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quake_uses_java_forced_particle_parameters() {
        let (position, spread, speed, count, radius) = quake_particle([7.0, 81.0, -2.0], 80.0);
        for (actual, expected) in position.into_iter().zip([7.0, 80.12, -2.0]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        assert!(spread.iter().all(|value| value.abs() < 1e-9));
        assert!(speed.abs() < f32::EPSILON);
        assert_eq!(count, 0);
        assert!((radius - 256.0).abs() < f32::EPSILON);
    }

    #[test]
    fn dive_dust_scales_with_impact_power() {
        assert_eq!(dive_dust_count(0.0), 18);
        assert_eq!(dive_dust_count(0.5), 27);
        assert_eq!(dive_dust_count(1.0), 36);
    }

    #[test]
    fn dive_ground_debris_uses_first_valid_ground_and_its_height() {
        let at = [2.5, 64.0, -3.5];
        for (ground_y, expected_y) in [(63, 64.05), (62, 63.05)] {
            let (position, state) =
                dive_ground_sample(at, |pos| (pos.y == ground_y).then_some(42)).unwrap();
            assert_eq!(state, 42);
            for (actual, expected) in position.into_iter().zip([2.5, expected_y, -3.5]) {
                assert!((actual - expected).abs() < 1e-9);
            }
        }
        assert!(dive_ground_sample(at, |pos| (pos.y == 61).then_some(42)).is_none());
    }

    #[test]
    fn dust_reaches_viewers_near_either_dragon_or_particle() {
        let origin = [0.0, 64.0, 0.0];
        let particle = [7.0, 64.0, 0.0];
        for radius in [56.0, 128.0] {
            assert!(receives_dust(
                [-radius, 64.0, 0.0],
                origin,
                particle,
                radius
            ));
            assert!(receives_dust(
                [7.0 + radius, 64.0, 0.0],
                origin,
                particle,
                radius
            ));
            assert!(!receives_dust(
                [8.0 + radius, 64.0, 0.0],
                origin,
                particle,
                radius
            ));
        }
    }

    #[test]
    fn slam_dust_uses_released_radial_geometry_and_counts() {
        assert_eq!(slam_dust(false), (5.0, 42, 0, 0.24));
        assert_eq!(slam_dust(true), (7.0, 70, 38, 0.36));
        let (offset, motion) = slam_dust_sample(7.0, 0.36, [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(offset, [1.75, 0.08, 0.0]);
        assert_eq!(motion, [0.36, 0.08, 0.0]);
        let (offset, motion) = slam_dust_sample(5.0, 0.24, [0.25, 1.0, 1.0, 1.0]);
        assert!((offset[2] - 5.5).abs() < 1e-9);
        assert!((motion[2] - 0.52).abs() < 1e-9);
        assert!((motion[1] - 0.24).abs() < 1e-9);
    }
}

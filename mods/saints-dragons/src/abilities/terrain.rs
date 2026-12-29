//! Terrain effects from CindervaneFireBodyAbility, CindervaneFireballEntity and Cindervane.

use moddedmc_api::{
    Pos,
    content::{BlockUpdate, UNLOADED_STATE, UPDATE_ALL, UPDATE_KNOWN_SHAPE, World},
};

use crate::{
    CONTENT, EFFECTS, ENTITIES, MOBS,
    ai::random,
    flight::{add, cell},
};
use moddedmc_api::entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity};

const IMPRINT_RADIUS: i32 = 9;

// Protection is an exclusion list for the existing game effect. Never drop
// a living actor just because the first query page was full.
fn protected_crash_candidates(
    min: [f64; 3],
    max: [f64; 3],
    source: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
    mut eligible: impl FnMut(i32) -> bool,
) -> Option<Vec<i32>> {
    if min
        .into_iter()
        .zip(max)
        .any(|(lo, hi)| !lo.is_finite() || !hi.is_finite() || lo > hi)
    {
        return None;
    }
    Some(
        query(min, max, source, moddedmc_api::abi::ENTITY_NON_LIVING)
            .into_iter()
            .filter(|&id| eligible(id))
            .collect(),
    )
}

pub(super) fn crash_explosion(world: World<'_>, mob: Entity<'_>, position: [f64; 3]) {
    let (Some(content), Some(effects), Some(entities)) =
        (CONTENT.get(), EFFECTS.get(), ENTITIES.get())
    else {
        return;
    };
    let immune: Vec<_> = ["minecraft:bedrock", "minecraft:obsidian"]
        .into_iter()
        .filter_map(|name| content.state(name))
        .collect();
    let Some(protected) = protected_crash_candidates(
        add(position, [-19.0; 3]),
        add(position, [19.0; 3]),
        mob.id(),
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude),
        |id| {
            entities
                .with_entity(world, id, |target| {
                    crash_protects(target.view().map_or(0, |v| v.kind), target.flags())
                })
                .unwrap_or(false)
        },
    ) else {
        return;
    };
    let destroy = griefing(world);
    let _ = effects.custom_explosion_with_fire(
        mob,
        add(position, [0.0, 0.2, 0.0]),
        15.0,
        moddedmc_api::effects::CustomExplosionOptions {
            destroy,
            fire: destroy && crate::config::gameplay("fireDragonBlockIgnitionEnabled"),
        },
        &immune,
        &protected,
    );
}

fn crash_protects(kind: u8, flags: u32) -> bool {
    kind & ENTITY_LIVING != 0 && flags & ENTITY_ALIVE != 0
}

fn griefing(world: World<'_>) -> bool {
    crate::config::gameplay("dragonGriefingEnabled")
        && MOBS.get().is_some_and(|mobs| {
            mobs.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
        })
}

fn block(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [UNLOADED_STATE];
    (world.read(&[pos], &mut state) && state[0] != UNLOADED_STATE).then_some(state[0])
}

fn is_air(state: u32) -> bool {
    CONTENT.get().is_some_and(|content| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .iter()
            .any(|name| content.state(name) == Some(state))
    })
}

fn offset(pos: Pos, x: i32, y: i32, z: i32) -> Pos {
    pos.offset(x, y, z)
}

fn ignite(world: World<'_>, pos: Pos, sturdy: bool) {
    if !crate::config::gameplay("fireDragonBlockIgnitionEnabled") {
        return;
    }
    let Some(fire) = CONTENT.get().and_then(|c| c.state("minecraft:fire")) else {
        return;
    };
    let below = offset(pos, 0, -1, 0);
    if block(world, pos).is_some_and(is_air)
        && block(world, below).is_some_and(|state| !is_air(state))
        && (!sturdy || world.face_sturdy(below, 1))
        && world.can_survive(pos, fire) == Some(true)
    {
        world.write(&[BlockUpdate {
            position: pos,
            state: fire,
            flags: UPDATE_ALL | UPDATE_KNOWN_SHAPE,
        }]);
    }
}

fn unit_random() -> f64 {
    random(1 << 24) as f64 / f64::from(1 << 24)
}

/// CindervaneFireBodyAbility.applyFireAura: six samples each tick, with 12% ignition chance.
pub(super) fn aura(world: World<'_>, center: [f64; 3]) {
    if !griefing(world) {
        return;
    }
    for _ in 0..6 {
        let angle = unit_random() * std::f64::consts::TAU;
        let radius = 0.5 + unit_random() * 3.0;
        let height = unit_random() * 2.5;
        if unit_random() <= 0.12 {
            let pos = aura_sample(center, angle, radius, height);
            ignite(world, pos, true);
        }
    }
}

fn aura_sample(center: [f64; 3], angle: f64, radius: f64, height: f64) -> Pos {
    cell([
        center[0] + angle.cos() * radius,
        center[1] - 1.25 + height - 0.5,
        center[2] + angle.sin() * radius,
    ])
}

fn cooking_positions(position: [f64; 3]) -> impl Iterator<Item = Pos> {
    let center = cell(position);
    (-4..=4).flat_map(move |x| {
        (-4..=4).flat_map(move |y| {
            (-4..=4).filter_map(move |z| {
                let p = offset(center, x, y, z);
                let delta = [p.x, p.y, p.z].map(f64::from);
                ((0..3)
                    .map(|i| (delta[i] + 0.5 - position[i]).powi(2))
                    .sum::<f64>()
                    <= 3.5 * 3.5)
                    .then_some(p)
            })
        })
    })
}

/// DragonUtilities.accelerateCooking: each loaded block center in a 3.5 block sphere,
/// independent of griefing. Vanilla finishes the recipe on its own next tick.
pub(super) fn cook(world: World<'_>, position: [f64; 3]) -> bool {
    let Some(containers) = crate::CONTAINERS.get() else {
        return false;
    };
    let mut completed = false;
    for pos in cooking_positions(position) {
        let Some(state) = containers.furnace_heat(world, pos, 0, 0) else {
            continue;
        };
        if state.total == 0 {
            continue;
        }
        let boost = match state.kind {
            1 => 4,
            2 | 3 => 6,
            _ => continue,
        };
        completed |= containers
            .furnace_heat(world, pos, boost, 20)
            .is_some_and(|result| result.reached_end);
    }
    completed
}

/// CindervaneFireballEntity.igniteArea: the 3 by 3 impact layer.
pub(crate) fn volley(world: World<'_>, position: [f64; 3]) {
    if !griefing(world) {
        return;
    }
    let center = cell(position);
    for dx in -1..=1 {
        for dz in -1..=1 {
            ignite(world, offset(center, dx, 0, dz), false);
        }
    }
}

/// IgnivorusFireballEntity.destroyBlocks and igniteArea: nested radius 6/12
/// destruction and one eligible fire placement attempt per vertical column.
pub(crate) fn ignivorus_destroy(world: World<'_>, position: [f64; 3], scale: f32) {
    if !griefing(world) {
        return;
    }
    let Some(content) = CONTENT.get() else { return };
    let Some(air) = content.state("minecraft:air") else {
        return;
    };
    let center = cell(position);
    for (radius, max_power) in [(6_i32, false), (12, true)] {
        if scale < if max_power { 8.0 } else { 6.0 } {
            continue;
        }
        let core = f64::from(radius) * if max_power { 0.6 } else { 0.5 };
        for dx in -radius..=radius {
            for dy in -radius..=radius {
                for dz in -radius..=radius {
                    let dist = f64::from(dx * dx + dy * dy + dz * dz).sqrt();
                    if dist > f64::from(radius) {
                        continue;
                    }
                    let pos = offset(center, dx, dy, dz);
                    if !block(world, pos).is_some_and(|state| !is_air(state)) {
                        continue;
                    }
                    let Some(hardness) = world.destroy_speed(pos) else {
                        continue;
                    };
                    if hardness < 0.0 || hardness > 100.0 || (!max_power && hardness > 50.0) {
                        continue;
                    }
                    let chance = (1.0 - (dist - core) / (f64::from(radius) - core))
                        * if max_power {
                            0.9
                        } else if hardness > 3.0 {
                            0.8
                        } else {
                            1.0
                        };
                    if dist <= core || unit_random() < chance {
                        world.write(&[BlockUpdate {
                            position: pos,
                            state: air,
                            flags: UPDATE_ALL | UPDATE_KNOWN_SHAPE,
                        }]);
                    }
                }
            }
        }
    }
}

pub(crate) fn ignivorus_ignite(world: World<'_>, position: [f64; 3], scale: f32) {
    if !griefing(world) || !crate::config::gameplay("fireDragonBlockIgnitionEnabled") {
        return;
    }
    let Some(content) = CONTENT.get() else { return };
    let center = cell(position);
    let Some(fire) = content.state("minecraft:fire") else {
        return;
    };
    let radius = scale.ceil() as i32 + 1;
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            let dist_sq = dx * dx + dz * dz;
            if dist_sq > (radius + 1) * (radius + 1) {
                continue;
            }
            for dy in (-radius..=radius).rev() {
                let pos = offset(center, dx, dy, dz);
                if block(world, pos).is_some_and(is_air)
                    && world.block_solid(offset(pos, 0, -1, 0)) == Some(true)
                    && world.can_survive(pos, fire) == Some(true)
                {
                    let chance = 1.0 - f64::from(dist_sq).sqrt() / f64::from(radius + 1) * 0.5;
                    if unit_random() < chance {
                        ignite(world, pos, false);
                    }
                    break;
                }
            }
        }
    }
}

/// Legacy IgnivorusFlameEntity only applies ignition and furnace acceleration.
pub(crate) fn legacy_flame_impact(world: World<'_>, point: [f64; 3], radius: f64) {
    let center = cell(point);
    let r = radius.ceil() as i32;
    let fire = CONTENT
        .get()
        .and_then(|content| content.state("minecraft:fire"));
    let ignition = griefing(world) && crate::config::gameplay("fireDragonBlockIgnitionEnabled");
    for x in -r..=r {
        for y in -r..=r {
            for z in -r..=r {
                let pos = offset(center, x, y, z);
                let distance_sq: f64 = [pos.x, pos.y, pos.z]
                    .into_iter()
                    .zip(point)
                    .map(|(coordinate, impact)| (f64::from(coordinate) + 0.5 - impact).powi(2))
                    .sum();
                if distance_sq > radius * radius {
                    continue;
                }
                if ignition
                    && unit_random() <= 0.6
                    && let Some(fire) = fire
                    && let Some(state) = block(world, pos)
                {
                    let candidate = if is_air(state) {
                        Some(pos)
                    } else if unit_random() < 0.35 {
                        Some(offset(pos, 0, 1, 0))
                    } else {
                        None
                    };
                    if let Some(candidate) = candidate
                        && block(world, candidate).is_some_and(is_air)
                        && world.can_survive(candidate, fire) == Some(true)
                    {
                        world.write(&[BlockUpdate {
                            position: candidate,
                            state: fire,
                            flags: UPDATE_ALL | UPDATE_KNOWN_SHAPE,
                        }]);
                    }
                }
                // Cooking is independent of mob griefing.
                if let Some(containers) = crate::CONTAINERS.get()
                    && let Some(state) = containers.furnace_heat(world, pos, 0, 0)
                    && state.total > 0
                {
                    let boost = match state.kind {
                        1 => 10,
                        2 | 3 => 20,
                        _ => continue,
                    };
                    containers.furnace_heat(world, pos, boost, 40);
                }
            }
        }
    }
}

fn imprint_depth(dx: i32, dz: i32) -> Option<i32> {
    let radius = f64::from(IMPRINT_RADIUS);
    let distance_sq = f64::from(dx * dx + dz * dz);
    (distance_sq <= radius * radius)
        .then(|| ((1.0 - distance_sq / (radius * radius)) * radius * 0.6).floor() as i32)
}

/// Cindervane.carveFireBodyImprint.
pub(super) fn crash_imprint(world: World<'_>, mob: Entity<'_>, position: [f64; 3]) {
    if !griefing(world) {
        return;
    }
    let Some(content) = CONTENT.get() else { return };
    let immune = [
        content.state("minecraft:bedrock"),
        content.state("minecraft:obsidian"),
    ];
    let center = cell(position);
    for dx in -IMPRINT_RADIUS..=IMPRINT_RADIUS {
        for dz in -IMPRINT_RADIUS..=IMPRINT_RADIUS {
            let Some(depth) = imprint_depth(dx, dz) else {
                continue;
            };
            for dy in 0..=depth {
                let pos = offset(center, dx, -dy, dz);
                if let Some(state) = block(world, pos)
                    && !is_air(state)
                    && !immune.contains(&Some(state))
                {
                    world.break_block_as_entity(mob, pos, state, true);
                }
            }
        }
    }
}

/// Final fire placement runs after the impact effects have sampled the ground.
pub(super) fn crash_ignite(world: World<'_>, position: [f64; 3]) {
    crash_fire_positions(
        position,
        griefing(world) && crate::config::gameplay("fireDragonBlockIgnitionEnabled"),
        || unit_random() as f32,
        |pos| ignite(world, pos, false),
    );
}

fn crash_fire_positions(
    position: [f64; 3],
    allowed: bool,
    mut sample: impl FnMut() -> f32,
    mut place: impl FnMut(Pos),
) {
    if !allowed {
        return;
    }
    let center = cell(position);
    for dx in -3..=3 {
        for dz in -3..=3 {
            if sample() <= 0.45_f32 {
                place(offset(center, dx, 0, dz));
            }
        }
    }
}

#[cfg(test)]
mod protected_crash_candidate_tests {
    use super::{crash_protects, protected_crash_candidates};
    use moddedmc_api::entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER};

    #[test]
    fn complete_protection_census_includes_late_live_actors_only() {
        let ids: Vec<_> = (1000..1300).collect();
        let protected = protected_crash_candidates(
            [-19.0, 61.0, -19.0],
            [19.0, 99.0, 19.0],
            42,
            |min, max, except, exclude| {
                assert_eq!(min, [-19.0, 61.0, -19.0]);
                assert_eq!(max, [19.0, 99.0, 19.0]);
                assert_eq!(except, 42);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                assert_eq!(exclude & moddedmc_api::abi::ENTITY_IS_PLAYER, 0);
                ids.clone()
            },
            |id| {
                let (kind, flags) = match id {
                    1298 => (ENTITY_LIVING, ENTITY_ALIVE),
                    1299 => (ENTITY_LIVING | ENTITY_PLAYER, ENTITY_ALIVE),
                    1297 => (ENTITY_LIVING, 0),
                    _ => (0, ENTITY_ALIVE),
                };
                crash_protects(kind, flags)
            },
        );
        assert_eq!(protected, Some(vec![1298, 1299]));
    }

    #[test]
    fn invalid_protection_bounds_do_not_query_or_produce_an_empty_receipt() {
        for (min, max) in [
            ([0.0, f64::NAN, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([2.0, 0.0, 0.0], [1.0; 3]),
        ] {
            assert_eq!(
                protected_crash_candidates(
                    min,
                    max,
                    42,
                    |_, _, _, _| panic!("invalid protection body"),
                    |_| panic!("no candidates"),
                ),
                None
            );
        }
    }
}

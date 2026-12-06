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
    let protected: Vec<_> = entities
        .entities_in(
            world,
            add(position, [-19.0; 3]),
            add(position, [19.0; 3]),
            mob.id(),
        )
        .into_iter()
        .filter(|id| {
            entities
                .with_entity(world, *id, |target| {
                    crash_protects(target.view().map_or(0, |v| v.kind), target.flags())
                })
                .unwrap_or(false)
        })
        .collect();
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

#[test]
fn native_crash_protects_only_living_entities_that_are_alive() {
    assert!(crash_protects(ENTITY_LIVING, ENTITY_ALIVE));
    assert!(!crash_protects(ENTITY_LIVING, 0));
    assert!(!crash_protects(0, ENTITY_ALIVE));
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
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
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

#[test]
fn cooking_radius_uses_block_centers_in_three_dimensions() {
    let positions: Vec<_> = cooking_positions([0.5, 0.5, 0.5]).collect();
    assert!(positions.contains(&Pos { x: 3, y: 1, z: 1 }));
    assert!(!positions.contains(&Pos { x: 3, y: 2, z: 0 }));
    assert!(!positions.contains(&Pos { x: 0, y: 4, z: 0 }));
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
mod tests {
    use super::*;

    #[test]
    fn crash_fire_samples_only_when_allowed_and_uses_impact_floor() {
        crash_fire_positions(
            [0.0; 3],
            false,
            || panic!("sampled disabled fire"),
            |_| panic!("placed disabled fire"),
        );
        let mut samples = 0;
        let mut placed = Vec::new();
        crash_fire_positions(
            [-0.5, 7.9, 2.1],
            true,
            || {
                samples += 1;
                if samples == 1 || samples == 49 {
                    0.45
                } else {
                    0.46
                }
            },
            |p| placed.push((p.x, p.y, p.z)),
        );
        assert_eq!(samples, 49);
        assert_eq!(placed, [(-4, 7, -1), (2, 7, 5)]);
    }

    #[test]
    fn aura_ignition_samples_follow_the_actual_body_center() {
        let low = aura_sample([0.0, 11.0, 0.0], 0.0, 2.0, 0.5);
        let high = aura_sample([0.0, 14.0, 0.0], 0.0, 2.0, 0.5);
        assert_eq!((low.x, low.y, low.z), (2, 9, 0));
        assert_eq!((high.x, high.y, high.z), (2, 12, 0));
    }

    #[test]
    fn crash_imprint_is_a_shallow_parabolic_bowl() {
        assert_eq!(imprint_depth(0, 0), Some(5));
        assert_eq!(imprint_depth(3, 4), Some(3));
        assert_eq!(imprint_depth(-3, -4), Some(3));
        assert_eq!(imprint_depth(9, 0), Some(0));
        assert_eq!(imprint_depth(9, 1), None);
    }
}

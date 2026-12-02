//! EntityEmuEgg and ItemAnimalEgg: a leased native egg with custom hatch logic.
use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    effects::{self, ParticleOption},
    entities,
    interaction::{UseItem, UseResult},
    mobs::{self, ProjectileStep},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const ITEM: &str = "alexsmobs:emu_egg";

struct Flight {
    id: i32,
    uuid: [u8; 16],
    owner: i32,
    owner_uuid: [u8; 16],
    velocity: [f64; 3],
}

static FLIGHTS: LazyLock<Mutex<HashMap<&'static str, Vec<Flight>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn require() -> Result<(), InterfaceUnavailable> {
    let effects = effects::require()?;
    effects.require_particle_options()?;
    effects.require_game_events()
}

fn hatch_count(roll: impl Fn(u64) -> u64) -> u8 {
    if roll(8) != 0 {
        0
    } else if roll(32) == 0 {
        4
    } else {
        1
    }
}

fn hatch_variant(roll: impl Fn(u64) -> u64) -> i32 {
    if roll(50) == 0 {
        2
    } else if roll(3) == 0 {
        1
    } else {
        0
    }
}

fn launch(yaw: f32, pitch: f32, motion: [f64; 3], ground: bool, spread: [f64; 3]) -> [f64; 3] {
    let yaw = f64::from(yaw).to_radians();
    let pitch = f64::from(pitch).to_radians();
    let unit = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    std::array::from_fn(|i| {
        (unit[i] + spread[i] * 0.0172275) * 1.5 + if i == 1 && ground { 0. } else { motion[i] }
    })
}

pub fn use_egg(context: &mut UseItem<'_>) -> UseResult {
    let (Some(player), Ok(mobs), Ok(entities), Ok(effects), Some(dimension)) = (
        context.player,
        mobs::require(),
        entities::require(),
        effects::require(),
        context.world.dimension_id(),
    ) else {
        return UseResult::Fail;
    };
    let (Some(view), Some(owner_uuid), Some(eye)) =
        (player.view(), mobs.uuid(player), player.eye_height())
    else {
        return UseResult::Fail;
    };
    if context.stack.count() == 0 {
        return UseResult::Fail;
    }
    let mut from = view.position;
    from[1] += eye - 0.1;
    let spread = std::array::from_fn(|_| {
        let uniform = || super::random(1 << 24) as f64 / (1 << 24) as f64;
        // Vanilla's triangular projectile spread.
        uniform() - uniform()
    });
    let velocity = launch(
        context.yaw,
        context.pitch,
        view.motion,
        view.on_ground,
        spread,
    );
    let Some(id) = mobs.spawn_controlled_projectile(
        context.world,
        "minecraft:egg",
        player.id(),
        from,
        velocity,
    ) else {
        return UseResult::Fail;
    };
    let Some(uuid) = entities
        .with_entity(context.world, id, |entity| mobs.uuid(entity))
        .flatten()
    else {
        return UseResult::Fail;
    };
    FLIGHTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(dimension)
        .or_default()
        .push(Flight {
            id,
            uuid,
            owner: player.id(),
            owner_uuid,
            velocity,
        });
    effects.emit_game_event(
        context.world,
        "minecraft:item_interact_start",
        view.position,
        Some(player.id()),
    );
    effects.play_sound(
        context.world,
        view.position,
        "minecraft:entity.egg.throw",
        effects::SOUND_PLAYERS,
        0.5,
        0.4 / (0.8 + super::random(1 << 24) as f32 / (1 << 24) as f32 * 0.4),
    );
    if mobs.game_mode(player) != Some(1) {
        context.stack.shrink(1);
    }
    UseResult::Success
}

fn impact(world: World<'_>, at: [f64; 3]) {
    let (Ok(mobs), Ok(entities), Ok(effects)) =
        (mobs::require(), entities::require(), effects::require())
    else {
        return;
    };
    for _ in 0..hatch_count(super::random) {
        let variant = hatch_variant(super::random);
        if let Some(id) = mobs.spawn(world, "alexsmobs:emu", at) {
            entities.with_entity(world, id, |baby| {
                mobs.set_age(baby, -24000);
                super::pack3::set_variant(baby, "Variant", fastnbt::Value::Int(variant));
            });
        }
    }
    effects.particles_with_options(
        world,
        "minecraft:item",
        at,
        [0.04; 3],
        0.08,
        8,
        ParticleOption::Item(ITEM),
        None,
    );
}

pub fn tick(world: World<'_>) {
    let (Ok(mobs), Ok(entities), Some(dimension)) =
        (mobs::require(), entities::require(), world.dimension_id())
    else {
        return;
    };
    let mut shots = FLIGHTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(dimension)
        .unwrap_or_default();
    shots.retain_mut(|shot| {
        entities
            .with_entity(world, shot.id, |actor| {
                if mobs.uuid(actor) != Some(shot.uuid) {
                    return false;
                }
                let Some(view) = actor.view() else {
                    return false;
                };
                if !super::pack3_capuchin_combat::segment_loaded(
                    world,
                    view.position,
                    shot.velocity,
                ) {
                    actor.discard();
                    return false;
                }
                match mobs.step_controlled_projectile(actor, shot.velocity, |candidate| {
                    candidate.id() != shot.owner || mobs.uuid(candidate) != Some(shot.owner_uuid)
                }) {
                    Some(ProjectileStep::Miss(_)) => {
                        let drag = if actor.water_contact().is_some_and(|(wet, _, _)| wet) {
                            0.8
                        } else {
                            0.99
                        };
                        shot.velocity = shot.velocity.map(|v| v * drag);
                        shot.velocity[1] -= 0.03;
                        true
                    }
                    Some(ProjectileStep::Block(at) | ProjectileStep::Entity(at)) => {
                        impact(world, at);
                        actor.discard();
                        false
                    }
                    None => {
                        actor.discard();
                        false
                    }
                }
            })
            .unwrap_or(false)
    });
    if !shots.is_empty() {
        FLIGHTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(dimension)
            .or_default()
            .extend(shots);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_hatching_and_variant_rolls_are_conditional() {
        assert_eq!(hatch_count(|_| 1), 0);
        assert_eq!(hatch_count(|n| if n == 8 { 0 } else { 1 }), 1);
        assert_eq!(hatch_count(|_| 0), 4);
        assert_eq!(hatch_variant(|_| 0), 2);
        assert_eq!(hatch_variant(|n| if n == 50 { 1 } else { 0 }), 1);
        assert_eq!(hatch_variant(|_| 1), 0);
    }

    #[test]
    fn launch_uses_released_speed_and_inherits_player_motion() {
        assert_eq!(launch(0., 0., [0.; 3], true, [0.; 3]), [0., 0., 1.5]);
        assert_eq!(
            launch(0., 0., [0.2, 0.3, 0.4], true, [0.; 3]),
            [0.2, 0., 1.9]
        );
        assert_eq!(
            launch(0., 0., [0.2, 0.3, 0.4], false, [0.; 3]),
            [0.2, 0.3, 1.9]
        );
    }
}

//! EntityEmuEgg and ItemAnimalEgg: a persistent projectile actor with custom hatch logic.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::{self, ParticleOption},
    entities,
    interaction::{UseItem, UseResult},
    mobs::{self, ProjectileStep},
    native_entity::{self, ActorKind, Event, Phase, Spawn},
    stacks::{self, ItemDisplay},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    hash::{BuildHasher, Hasher, RandomState},
    sync::{LazyLock, Mutex, OnceLock},
};

pub const ITEM: &str = "alexsmobs:emu_egg";

#[derive(Serialize, Deserialize)]
struct Flight {
    owner: [u8; 16],
    velocity: [f64; 3],
    spent: bool,
}

static KIND: OnceLock<ActorKind> = OnceLock::new();
static DISPLAYS: LazyLock<Mutex<HashMap<[u8; 16], i32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn require() -> Result<(), InterfaceUnavailable> {
    let effects = effects::require()?;
    effects.require_particle_options()?;
    effects.require_game_events()?;
    native_entity::require()?;
    stacks::require_displays()?;
    mobs::require()?.require_extension(mobs::MobsExtension::EffectProjectiles)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let kind = native_entity::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, event)?;
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)
}

fn uuid() -> [u8; 16] {
    let mut bytes = [0; 16];
    for chunk in bytes.as_chunks_mut::<8>().0 {
        chunk.copy_from_slice(&RandomState::new().build_hasher().finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes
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
    let (Some(player), Ok(mobs), Ok(actors), Ok(effects), Some(kind)) = (
        context.player,
        mobs::require(),
        native_entity::require(),
        effects::require(),
        KIND.get(),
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
    let Ok(data) = serde_json::to_vec(&Flight {
        owner: owner_uuid,
        velocity,
        spent: false,
    }) else {
        return UseResult::Fail;
    };
    if !actors.spawn(
        &context.world,
        *kind,
        &Spawn {
            uuid: uuid(),
            position: from,
            width: 0.25,
            height: 0.25,
            physics: false,
            data: &data,
        },
    ) {
        return UseResult::Fail;
    }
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

fn event(event: Event<'_>) -> bool {
    if event.phase == Phase::Used {
        return false;
    }
    let Ok(displays) = stacks::require_displays() else {
        return false;
    };
    let mut display = DISPLAYS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&event.actor.uuid);
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        if let Some(id) = display {
            displays.remove(event.world, id);
        }
        return false;
    }
    let actor = event.actor.entity;
    let state = event
        .actor
        .data()
        .and_then(|bytes| serde_json::from_slice::<Flight>(&bytes).ok());
    let mut keep = false;
    if let (Some(mut flight), Some(view), Ok(mobs)) = (state, actor.view(), mobs::require())
        && !flight.spent
        && flight.velocity.iter().all(|v| v.is_finite())
    {
        let mut position = view.position;
        if event.phase == Phase::Loaded {
            keep = true;
        } else if super::pack3_capuchin_combat::segment_loaded(
            event.world,
            position,
            flight.velocity,
        ) {
            match mobs.step_effect_projectile(actor, flight.velocity, 0.3, false, |candidate| {
                mobs.uuid(candidate)
                    .is_some_and(|uuid| uuid != flight.owner)
            }) {
                Some(ProjectileStep::Miss(at)) => {
                    position = at;
                    let drag = if actor.water_contact().is_some_and(|(wet, _, _)| wet) {
                        0.8
                    } else {
                        0.99
                    };
                    flight.velocity = flight.velocity.map(|v| v * drag);
                    flight.velocity[1] -= 0.03;
                    keep =
                        serde_json::to_vec(&flight).is_ok_and(|bytes| event.actor.set_data(&bytes));
                }
                Some(ProjectileStep::Block(at) | ProjectileStep::Entity(at)) => {
                    flight.spent = true;
                    if serde_json::to_vec(&flight).is_ok_and(|bytes| event.actor.set_data(&bytes)) {
                        impact(event.world, at);
                    }
                }
                None => {}
            }
        } else {
            // Preserve the actor at the loaded boundary until the next segment is available.
            keep = true;
        }
        if keep {
            let frame = ItemDisplay {
                position,
                rotation: [0., 0., 0., 1.],
                scale: 0.5,
                context: 0,
                interpolation: 1,
            };
            if !display.is_some_and(|id| displays.update(event.world, id, &frame)) {
                if let Some(id) = display.take() {
                    displays.remove(event.world, id);
                }
                let stack = crate::MobNbt::from([
                    ("id".into(), fastnbt::Value::String(ITEM.into())),
                    ("count".into(), fastnbt::Value::Int(1)),
                ]);
                display = fastnbt::to_bytes(&stack)
                    .ok()
                    .and_then(|bytes| displays.spawn_item(event.world, &bytes, &frame));
            }
        }
    }
    if keep {
        if let Some(id) = display {
            DISPLAYS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(event.actor.uuid, id);
        }
    } else {
        if let Some(id) = display {
            displays.remove(event.world, id);
        }
        actor.discard();
    }
    false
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

    #[test]
    fn flight_payload_preserves_owner_motion_and_spent_state() {
        let flight = Flight {
            owner: [7; 16],
            velocity: [0.1, -0.2, 1.5],
            spent: true,
        };
        let restored: Flight =
            serde_json::from_slice(&serde_json::to_vec(&flight).unwrap()).unwrap();
        assert_eq!(restored.owner, flight.owner);
        assert_eq!(restored.velocity, flight.velocity);
        assert!(restored.spent);
        assert_ne!(uuid(), uuid());
    }
}

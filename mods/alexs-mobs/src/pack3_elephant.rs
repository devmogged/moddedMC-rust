//! Owner riding input and attachment for the elephant.
use super::pack3::{ELEPHANT_ATTACK, ELEPHANT_CHARGE, owner, read_state, tusked, write_state};
use fastnbt::Value;
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    interaction::{PreUseRay, UseMob, UseResult},
    mob_ai, mobs,
    player_transactions::{self, SlotEdit},
};

pub const KIND: &str = "alexsmobs:elephant";
const CHARGE_PREPARE: i64 = 20;
// EntityElephant.tick increments chargingTicks twice each tick.
const RIDDEN_CHARGE_END: i64 = CHARGE_PREPARE + 51;

fn timestamp(state: &super::MobNbt, key: &str) -> Option<i64> {
    match state.get(key) {
        Some(Value::Long(value)) => Some(*value),
        _ => None,
    }
}

fn charge_elapsed(start: i64, now: i64) -> Option<i64> {
    let elapsed = now.checked_sub(start)?;
    (0..RIDDEN_CHARGE_END).contains(&elapsed).then_some(elapsed)
}

fn mounted_charge_elapsed(mob: Entity<'_>, now: i64) -> Option<i64> {
    let state = read_state(mob, ELEPHANT_CHARGE)?;
    if state.get("Ridden") != Some(&Value::Byte(1)) {
        return None;
    }
    charge_elapsed(timestamp(&state, "Prepare")?, now)
}

fn wheat_remainder(mut stack: super::MobNbt) -> Option<Vec<u8>> {
    let Value::Int(count) = stack.get_mut("count")? else {
        return None;
    };
    match *count {
        1 => Some(Vec::new()),
        2.. => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

pub(super) fn use_charge(click: &PreUseRay<'_>, stack: super::MobNbt) -> bool {
    let player = click.player;
    let (Ok(mobs), Ok(entities), Some(now)) = (
        mobs::require(),
        entities::require(),
        click.world.game_time(),
    ) else {
        return false;
    };
    let Some(vehicle) = player.vehicle() else {
        return false;
    };
    entities
        .with_entity(click.world, vehicle, |mob| {
            if mobs.kind(mob) != Some(KIND)
                || !tusked(mob)
                || owner(mob).is_none_or(|uuid| mobs.uuid(player) != Some(uuid))
                || mobs.passengers(mob).first() != Some(&player.id())
            {
                return false;
            }
            let previous = mob.data(ELEPHANT_CHARGE).unwrap_or_default();
            let mut state = if previous.is_empty() {
                super::MobNbt::new()
            } else if let Ok(saved) = fastnbt::from_bytes(&previous) {
                saved
            } else {
                return false;
            };
            let attacking = read_state(mob, ELEPHANT_ATTACK).is_some_and(|attack| {
                timestamp(&attack, "Start").is_some_and(|start| {
                    let duration = if attack.get("Fling") == Some(&Value::Byte(1)) {
                        25
                    } else {
                        20
                    };
                    (0..duration).contains(&now.saturating_sub(start))
                })
            });
            if timestamp(&state, "Prepare").is_some()
                || timestamp(&state, "Cooldown").is_some_and(|until| now < until)
                || attacking
                || super::pack3::has_meal(mob)
            {
                return false;
            }
            let Some(remaining) = wheat_remainder(stack) else {
                return false;
            };
            let slot = if click.main_hand {
                let Some(slot) = player.player_selected_slot() else {
                    return false;
                };
                slot
            } else {
                40
            };
            let Some(mode @ (0..=2)) = mobs.game_mode(player) else {
                return false;
            };
            // The ray lends a snapshot, not a mutable item. Stage the short-lived
            // animation first and undo it if the exact held stack cannot settle.
            // No healing, sound or game event before accepting the debit.
            state.insert("Prepare".into(), Value::Long(now));
            state.insert("Ridden".into(), Value::Byte(1));
            if !write_state(mob, ELEPHANT_CHARGE, &state) {
                return false;
            }
            if mode != 1
                && !player_transactions::require().is_ok_and(|tx| {
                    tx.compare(
                        click.world,
                        player,
                        &[SlotEdit {
                            slot,
                            expected: click.stack_nbt,
                            replacement: &remaining,
                        }],
                        None,
                    )
                })
            {
                mob.set_data(ELEPHANT_CHARGE, &previous);
                return false;
            }
            mobs.heal(mob, 2.);
            if let Some(view) = mob.view() {
                click
                    .world
                    .emit_game_event("minecraft:eat", view.position, Some(mob.id()));
            }
            super::desert::mob_sound(click.world, mob, "minecraft:entity.strider.eat", 1.);
            true
        })
        .unwrap_or(false)
}

fn grounded_launch(world: World<'_>, mob: Entity<'_>, target: i32, huge: bool) {
    let (Ok(entities), Some(view)) = (entities::require(), mob.view()) else {
        return;
    };
    entities.with_entity(world, target, |other| {
        let Some(v) = other.view().filter(|v| v.on_ground) else {
            return;
        };
        let x = v.position[0] - view.position[0];
        let z = v.position[2] - view.position[2];
        let length = (x * x + z * z).max(0.001);
        let f = if huge { 2. } else { 0.5 };
        other.change(&entities::EntityChange {
            mask: entities::SET_MOTION,
            motion: [
                v.motion[0] + x / length * f,
                v.motion[1] + if huge { 0.5 } else { 0.2 },
                v.motion[2] + z / length * f,
            ],
            ..Default::default()
        });
    });
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(api), Ok(ai), Ok(health), Ok(lifecycle), Some(now), Some(view)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mobs::require_health(),
        mobs::require_lifecycle(),
        world.game_time(),
        mob.view(),
    ) else {
        return;
    };
    let passengers = mobs.passengers(mob);
    let rider = passengers.first().and_then(|&id| {
        api.with_entity(world, id, |player| {
            (player.registry_id() == "minecraft:player"
                && owner(mob).is_some_and(|uuid| mobs.uuid(player) == Some(uuid)))
            .then(|| mobs.last_hurt_mob(player))
        })
        .flatten()
    });
    let mounted = rider.is_some();
    let mut state = read_state(mob, ELEPHANT_CHARGE).unwrap_or_default();
    let ridden = state.get("Ridden") == Some(&Value::Byte(1));
    let mut elapsed = timestamp(&state, "Prepare").map(|start| now.saturating_sub(start));
    if ridden && (!mounted || elapsed.is_none_or(|n| !(0..RIDDEN_CHARGE_END).contains(&n))) {
        state.remove("Prepare");
        state.remove("Ridden");
        state.insert("Cooldown".into(), Value::Long(now.saturating_add(200)));
        write_state(mob, ELEPHANT_CHARGE, &state);
        elapsed = None;
    }
    let charging = elapsed.is_some_and(|t| t >= CHARGE_PREPARE);
    // Ordinary melee navigation uses the release's relative speed factor.
    // Mounted travel uses the actual released base movement attribute.
    let speed = if charging && mounted {
        f64::from(0.65_f32)
    } else {
        f64::from(0.35_f32)
    };
    if lifecycle.attribute_base(mob, "minecraft:movement_speed") != Some(speed) {
        health.set_attribute(mob, "minecraft:movement_speed", speed);
    }
    mob.set_step_height(if charging { 2. } else { 1.1 });
    let scale = if tusked(mob) { 1.1 } else { 1. };
    if mounted && let Some(body) = mob.body() {
        let wave = elapsed
            .filter(|t| (0..25).contains(t))
            .map_or(0., |t| (std::f64::consts::PI * t as f64 / 25.).sin() * 0.2);
        mobs.set_seat_offset(
            mob,
            0,
            [0., body.max[1] - body.min[1] - 0.05, (0.5 + wave) * scale],
        );
    }
    if charging && let Some(body) = mob.body() {
        for id in api.entities_in(
            world,
            body.min.map(|v| v - 1.),
            body.max.map(|v| v + 1.),
            mob.id(),
        ) {
            let hit = api
                .with_entity(world, id, |other| {
                    mobs.health(other).is_some_and(|(hp, _)| hp > 0.)
                        && !passengers.contains(&id)
                        && if owner(mob).is_some() {
                            !mobs.allied(mob, other)
                        } else {
                            mobs.kind(other) != Some(KIND)
                        }
                })
                .unwrap_or(false);
            if hit {
                let damage = 8. + super::random(1_000_000) as f32 / 125_000.;
                ai.attack(world, mob, id, damage);
                grounded_launch(world, mob, id, true);
            }
        }
    }
    let Some(Some((target, _))) = rider else {
        return;
    };
    let distance = api
        .with_entity(world, target, |other| {
            if mobs.allied(mob, other) || mobs.health(other).is_none_or(|(hp, _)| hp <= 0.) {
                return None;
            }
            let at = other.view()?.position;
            Some(
                view.position
                    .into_iter()
                    .zip(at)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    .sqrt(),
            )
        })
        .flatten();
    let Some(distance) = distance else { return };
    let base_damage = lifecycle
        .attribute_base(mob, "minecraft:attack_damage")
        .unwrap_or(10.) as f32;
    if charging && super::pack3::charge_hit(distance) {
        super::pack3::launch_target(world, mob, target, 1., 0.7);
        ai.attack(world, mob, target, base_damage * 2.4);
        grounded_launch(world, mob, target, true);
        state.remove("Prepare");
        state.remove("Ridden");
        state.insert("Cooldown".into(), Value::Long(now.saturating_add(400)));
        write_state(mob, ELEPHANT_CHARGE, &state);
        return;
    }
    let mut attack = read_state(mob, ELEPHANT_ATTACK).unwrap_or_default();
    if let Some(start) = timestamp(&attack, "Start")
        && (0..25).contains(&now.saturating_sub(start))
    {
        if now.saturating_sub(start) == 15 && distance < 8.5 {
            super::pack3::launch_target(world, mob, target, 1., 0.3);
            grounded_launch(world, mob, target, false);
            ai.attack(world, mob, target, base_damage);
        }
    } else if charging && distance < 10. {
        attack.insert("Start".into(), Value::Long(now));
        attack.insert("Fling".into(), Value::Byte(1));
        write_state(mob, ELEPHANT_ATTACK, &attack);
    }
}

pub fn mount(click: &UseMob<'_>, item: &str) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(lifecycle)) = (
        click.mob,
        click.player,
        mobs::require(),
        mobs::require_lifecycle(),
    ) else {
        return UseResult::Pass;
    };
    if click.sneaking
        || item == "minecraft:name_tag"
        || super::pack3::owner(mob).is_none_or(|uuid| mobs.uuid(player) != Some(uuid))
        || lifecycle.age(mob).is_none_or(|age| age < 0)
    {
        return UseResult::Pass;
    }
    if !mobs.passengers(mob).is_empty() {
        return UseResult::Fail;
    }
    if let Some(body) = mob.body() {
        mobs.set_seat_offset(mob, 0, [0., body.max[1] - body.min[1] - 0.05, 0.5]);
    }
    if player.start_riding(mob.id(), false) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

pub(super) fn ridden_input(keys: i32) -> [f64; 3] {
    let axis = |positive, negative| {
        f64::from(i32::from(keys & positive != 0) - i32::from(keys & negative != 0))
    };
    let forward = axis(mobs::PLAYER_INPUT_FORWARD, mobs::PLAYER_INPUT_BACKWARD);
    if forward == 0. {
        return [0.; 3];
    }
    let strafe = axis(mobs::PLAYER_INPUT_LEFT, mobs::PLAYER_INPUT_RIGHT);
    [
        strafe * 0.25,
        0.,
        forward * if forward < 0. { 0.25 } else { 0.5 },
    ]
}

pub fn travel(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    let input = rider_movement(world, mob, owner(mob)?, true)?;
    if let Some(elapsed) = world
        .game_time()
        .and_then(|now| mounted_charge_elapsed(mob, now))
    {
        mob.set_step_height(if elapsed >= CHARGE_PREPARE { 2. } else { 1.1 });
        if elapsed < 10 {
            return Some([0.; 3]);
        }
    }
    Some(input)
}

pub(super) fn rider_movement(
    world: World<'_>,
    mob: Entity<'_>,
    owner: [u8; 16],
    sprint: bool,
) -> Option<[f64; 3]> {
    let (mobs, entities, ai) = (
        mobs::require().ok()?,
        entities::require().ok()?,
        mob_ai::require().ok()?,
    );
    let rider = *mobs.passengers(mob).first()?;
    entities
        .with_entity(world, rider, |player| {
            if mobs.uuid(player) != Some(owner) || player.registry_id() != "minecraft:player" {
                return None;
            }
            let keys = mobs.player_input(player)?;
            let input = ridden_input(keys);
            ai.stop(mob);
            if sprint {
                ai.set_sprinting(mob, input[2] != 0.);
            }
            if keys
                & (mobs::PLAYER_INPUT_FORWARD
                    | mobs::PLAYER_INPUT_BACKWARD
                    | mobs::PLAYER_INPUT_LEFT
                    | mobs::PLAYER_INPUT_RIGHT)
                != 0
            {
                let view = player.view()?;
                mob.change(&entities::EntityChange {
                    mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
                    yaw: view.yaw,
                    body_yaw: view.yaw,
                    head_yaw: view.yaw,
                    ..Default::default()
                });
                mob.set_pitch(view.pitch * 0.25);
                mob.set_step_height(1.);
                ai.set_target(world, mob, None);
            }
            Some(input)
        })
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::{Value, wheat_remainder};

    #[test]
    fn mounted_wheat_debits_one_preserving_components_and_rejects_empty_stacks() {
        let mut wheat = crate::MobNbt::from([
            ("id".into(), Value::String("minecraft:wheat".into())),
            ("count".into(), Value::Int(2)),
            (
                "components".into(),
                Value::Compound(crate::MobNbt::from([(
                    "minecraft:custom_name".into(),
                    Value::String("Rider".into()),
                )])),
            ),
        ]);
        let remaining = wheat_remainder(wheat.clone()).unwrap();
        wheat.insert("count".into(), Value::Int(1));
        assert_eq!(
            fastnbt::from_bytes::<crate::MobNbt>(&remaining).unwrap(),
            wheat
        );
        assert_eq!(wheat_remainder(wheat.clone()), Some(Vec::new()));
        wheat.insert("count".into(), Value::Int(0));
        assert_eq!(wheat_remainder(wheat), None);
    }
}

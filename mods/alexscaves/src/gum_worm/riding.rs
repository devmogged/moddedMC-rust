//! Released GumWormRidingGoal, bound to the same live multipart seat and hooks.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, PLAYER_INPUT_JUMP, PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT},
    content::World,
    effects,
    entities::{self, Entity, EntityView},
    mobs, native_entity,
    player_actions::{self, ACTION_PRESSED},
};

const BITE: &str = "alexscaves:gum_worm_bite";
const MOUTH_TICKS: i64 = 40;
const BITE_SOUND_TICKS: i64 = 70;
const RIDE_GRACE: i64 = 10;
static DRIVES: LazyLock<Mutex<HashMap<[u8; 16], Drive>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Default)]
struct Drive {
    rider: Option<[u8; 16]>,
    last: i64,
    hooked_at: i64,
    held_jump: u8,
    leap: Option<Leap>,
    mouth_until: i64,
    sound_until: i64,
}

struct Leap {
    remaining: u8,
    total: u8,
    yaw: f32,
}

struct Rider {
    id: i32,
    uuid: [u8; 16],
    hooks: u8,
    keys: i32,
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    native_entity::require_controls()?;
    player_actions::require()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            reg,
            BITE,
            "key.alexscaves.gum_worm_attack",
            "moddedmc:mounted_attack/alexscaves:gum_worm_segment",
            ACTION_PRESSED,
            bite,
        )
}

fn rider(world: World<'_>, head: Entity<'_>, head_uuid: [u8; 16]) -> Option<Rider> {
    let entities = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let controls = native_entity::require_controls().ok()?;
    super::with_riding_segment(world, head, |seat, _| {
        let id = seat.seat_occupant(0)?;
        entities.with_entity(world, id, |player| {
            if player.as_player().is_none()
                || player.flags() & ENTITY_ALIVE == 0
                || player.vehicle() != Some(seat.id())
            {
                return None;
            }
            let hooks = [true, false]
                .into_iter()
                .filter(|main| crate::candy_cane_hook::attached_to(world, player, head_uuid, *main))
                .count() as u8;
            Some(Rider {
                id,
                uuid: mobs.uuid(player)?,
                hooks,
                keys: controls.input(seat, player).unwrap_or_default(),
            })
        })?
    })
}

fn bite(world: World<'_>, player: Entity<'_>, _: &str, phase: u8) {
    if phase != ACTION_PRESSED {
        return;
    }
    let admitted = || {
        let native = mobs::require().ok()?;
        let entities = entities::require().ok()?;
        let uuid = entities.with_entity(world, player.vehicle()?, |part| {
            super::hooked_head(world, part)
        })??;
        entities.with_entity(world, native.by_uuid(world, &uuid)?, |head| {
            let rider = rider(world, head, uuid)?;
            if rider.id != player.id() || rider.hooks != 2 {
                return None;
            }
            let now = world.game_time()?;
            let mut drives = DRIVES.lock().unwrap_or_else(PoisonError::into_inner);
            let state = drives.get_mut(&uuid)?;
            if state.rider != Some(rider.uuid) {
                return None;
            }
            state.mouth_until = now + MOUTH_TICKS;
            let sound = now >= state.sound_until;
            if sound {
                state.sound_until = now + BITE_SOUND_TICKS;
            }
            drop(drives);
            if sound && let Ok(fx) = effects::require() {
                fx.play_sound(
                    world,
                    head.view()?.position,
                    super::CHEW,
                    super::SOUND_HOSTILE,
                    1.,
                    1.,
                );
            }
            Some(())
        })?
    };
    let _ = admitted();
}

fn charged_ticks(held: u8) -> u8 {
    // The released goal converts the vanilla charge percent to ceil(power*.2)+10.
    let power = if held <= 10 {
        held * 10
    } else {
        (100. * (0.8 + 0.2 / f64::from(held - 9))) as u8
    };
    power.div_ceil(5) + 10
}

fn steer(world: World<'_>, view: EntityView, lateral: f64) -> [f64; 3] {
    let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
    let target = [-sin * 10. + cos * lateral, 0., cos * 10. + sin * lateral];
    let cell = Pos::from_coords(std::array::from_fn(|axis| {
        view.position[axis] + target[axis]
    }));
    let safe = [cell, cell.offset(0, -1, 0)]
        .into_iter()
        .all(|at| super::is_air(world, at) == Some(false) && super::diggable(world, at));
    if safe {
        let unit = super::unit(target);
        std::array::from_fn(|axis| (view.motion[axis] + unit[axis] * 0.75) * f64::from(0.9_f32))
    } else {
        let [x, y, z] = view.motion;
        [x, y + 0.1, z].map(|part| part * f64::from(0.7_f32))
    }
}

fn mouth(world: World<'_>, head: Entity<'_>, rider: i32, view: EntityView, leaping: bool) {
    let (Ok(entities), Ok(mobs), Some(body), Some(damage)) = (
        entities::require(),
        mobs::require(),
        head.body(),
        head.attribute_value("minecraft:attack_damage"),
    ) else {
        return;
    };
    let reach = if leaping { 3. } else { 1. };
    let min = body.min.map(|v| v - reach);
    let max = body.max.map(|v| v + reach);
    for id in entities.entities_in(world, min, max, head.id()) {
        if id == rider {
            continue;
        }
        entities.with_entity(world, id, |target| {
            if target.flags() & ENTITY_ALIVE == 0
                || mobs.health(target).is_none()
                || mobs.kind(target) == Some(super::ID)
                || mobs.allied(head, target)
                || mobs.allied(target, head)
            {
                return;
            }
            if target.hurt_by(head.id(), "minecraft:mob_attack", damage as f32) == Some(true)
                && let Some(pose) = target.view()
            {
                let [x, _, z] = super::delta(view.position, pose.position);
                mobs.projectile_knockback(target, 2., [x, z], None);
            }
        });
    }
}

pub(super) fn advance(world: World<'_>, head: Entity<'_>, view: EntityView) -> Option<[f64; 3]> {
    let uuid = mobs::require().ok()?.uuid(head)?;
    let now = world.game_time()?;
    let rider = rider(world, head, uuid);
    let mut drives = DRIVES.lock().unwrap_or_else(PoisonError::into_inner);
    if drives.len() > 64 {
        drives.retain(|_, state| now.saturating_sub(state.last) < 200);
    }
    let rider = if let Some(rider) = rider {
        rider
    } else {
        // The original rider reference outlives its mounted input for the
        // short riding grace. Only ordinary forward travel continues; a
        // dismounted rider cannot extend, steer or arm that tail of the goal.
        if let Some(state) = drives.get_mut(&uuid)
            && now.saturating_sub(state.hooked_at) < RIDE_GRACE
        {
            state.last = now;
            state.leap = None;
            state.held_jump = 0;
            state.mouth_until = 0;
            drop(drives);
            return Some(steer(world, view, 0.));
        }
        drives.remove(&uuid);
        return None;
    };
    if rider.hooks == 0 && !drives.contains_key(&uuid) {
        return None;
    }
    let state = drives.entry(uuid).or_default();
    if state.rider != Some(rider.uuid) || now.saturating_sub(state.last) > RIDE_GRACE {
        *state = Drive {
            rider: Some(rider.uuid),
            last: now,
            hooked_at: now - RIDE_GRACE,
            ..Drive::default()
        };
    }
    if rider.hooks != 0 {
        state.hooked_at = now;
    }
    if now.saturating_sub(state.hooked_at) >= RIDE_GRACE {
        drives.remove(&uuid);
        return None;
    }
    state.last = now;
    let valid = rider.hooks == 2;
    if valid && rider.keys & PLAYER_INPUT_JUMP != 0 {
        state.held_jump = state.held_jump.saturating_add(1);
    } else if state.held_jump != 0 {
        let held = std::mem::take(&mut state.held_jump);
        if valid && state.leap.is_none() {
            let total = charged_ticks(held);
            state.leap = Some(Leap {
                remaining: total,
                total,
                yaw: view.yaw,
            });
        }
    }
    if !valid {
        state.leap = None;
    }
    let leap = state.leap.as_mut().map(|leap| {
        let progress = 1. - f64::from(leap.remaining) / f64::from(leap.total);
        let (sin, cos) = f64::from(leap.yaw).to_radians().sin_cos();
        leap.remaining -= 1;
        [
            -2. * sin,
            (progress * std::f64::consts::PI * 1.5).sin() * 2.,
            2. * cos,
        ]
    });
    if state.leap.as_ref().is_some_and(|leap| leap.remaining == 0) {
        state.leap = None;
    }
    let opens_mouth = valid && (now < state.mouth_until || leap.is_some());
    drop(drives);
    if opens_mouth {
        mouth(world, head, rider.id, view, leap.is_some());
    }
    let lateral = if valid {
        (f64::from(u8::from(rider.keys & PLAYER_INPUT_LEFT != 0))
            - f64::from(u8::from(rider.keys & PLAYER_INPUT_RIGHT != 0)))
            * 2.5
    } else {
        0.
    };
    Some(leap.unwrap_or_else(|| steer(world, view, lateral)))
}

pub(super) fn leaping(head: Entity<'_>) -> bool {
    let Some(uuid) = mobs::require().ok().and_then(|mobs| mobs.uuid(head)) else {
        return false;
    };
    DRIVES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&uuid)
        .is_some_and(|state| state.leap.is_some())
}

pub(super) fn forget(head: Entity<'_>) {
    if let Some(uuid) = mobs::require().ok().and_then(|mobs| mobs.uuid(head)) {
        DRIVES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&uuid);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn released_leap_duration_uses_actual_charge_percent() {
        assert_eq!(super::charged_ticks(1), 12);
        assert_eq!(super::charged_ticks(5), 20);
        assert_eq!(super::charged_ticks(10), 30);
        assert_eq!(super::charged_ticks(11), 28);
    }
}

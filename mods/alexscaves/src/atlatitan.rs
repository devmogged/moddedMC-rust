//! Paid, temporary Atlatitan riding from the Alex's Caves 2.0.2 release.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, ENTITY_PLAYER, EntityChange, SET_BODY_YAW, SET_YAW},
    content::World,
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    mob_ai, mobs,
};

pub(crate) const ID: &str = "alexscaves:atlatitan";
const SALAD: &str = "alexscaves:serene_salad";
const RIDE_TIME: &str = "alexscaves:atlatitan_rideable_time";
const SALAD_TICKS: u32 = 12_000;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_opaque_data()?;
    for ext in [
        EntitiesExtension::CollisionBox,
        EntitiesExtension::RidingQueries,
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::CombatEffects,
    ] {
        entities.require_extension(ext)?;
    }
    interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
    mobs::require_lifecycle()?;
    let mobs = mobs::require()?;
    for ext in [
        mobs::MobsExtension::Taming,
        mobs::MobsExtension::AgeAndBreeding,
        mobs::MobsExtension::PetsSeats,
    ] {
        mobs.require_extension(ext)?;
    }
    mob_ai::require_steering()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(
            reg,
            ID,
            0,
            Some(crate::mob_catalog::tick),
            Some(crate::mob_catalog::travel),
        )
}

fn rideable(mob: Entity<'_>) -> u32 {
    mob.opaque_data(RIDE_TIME)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes.as_slice()).ok())
        .map_or(0, |bytes| u32::from_le_bytes(bytes).min(SALAD_TICKS))
}

pub(crate) fn tick(mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let ticks = rideable(mob);
    if ticks != 0 {
        mob.set_opaque_data(RIDE_TIME, &(ticks - 1).to_le_bytes());
    }
    if mob.age().is_some_and(|age| age > 0 && age % 100 == 0)
        && let Ok(api) = mobs::require()
        && api.health(mob).is_some_and(|(now, max)| now < max)
    {
        api.heal(mob, 2.0);
    }
}

#[derive(serde::Deserialize)]
struct Held {
    id: String,
}

pub(crate) fn interact(ctx: &mut UseMob<'_>) -> UseResult {
    let (Ok(api), Some(mob), Some(player)) = (mobs::require(), ctx.mob, ctx.player) else {
        return UseResult::Fail;
    };
    if mob.flags() & ENTITY_ALIVE == 0 {
        return UseResult::Fail;
    }
    let held = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Held>(&bytes).ok());
    let item = held.as_ref().map_or("", |held| held.id.as_str());
    let adult = api.age(mob).is_some_and(|age| age >= 0);
    if item == SALAD && adult {
        if ctx.stack.count() == 0 || !mob.set_opaque_data(RIDE_TIME, &SALAD_TICKS.to_le_bytes()) {
            return UseResult::Fail;
        }
        if !ctx.creative {
            // Atlatitan's released direct feeding consumes the stack. The
            // crafting-remainder branch only attempts to spawn an empty stack.
            ctx.stack.shrink(1);
        }
        return UseResult::Success;
    }
    let base = crate::pet_commands::feed(ctx);
    if !matches!(base, UseResult::Pass) || !adult || rideable(mob) == 0 {
        return base;
    }
    // The temporary permission belongs to the mount, not to the person who
    // paid for it. A real occupant always wins over a second click.
    if !api.passengers(mob).is_empty() || player.vehicle().is_some() {
        return UseResult::Fail;
    }
    if set_seat(api, mob) && player.start_riding(mob.id(), false) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

fn set_seat(api: mobs::Mobs, mob: Entity<'_>) -> bool {
    let (Some(body), Some(view)) = (mob.body(), mob.view()) else {
        return false;
    };
    let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
    let height = body.max[1] - view.position[1];
    // The release offsets the seated rider half a block forward and above
    // the base riding surface. Citadel's leg-solver and stomp pose are separate.
    api.set_seat_offset(mob, 0, [-sin * 0.5, height * 0.75 + 0.5, cos * 0.5])
}

pub(crate) fn travel(world: World<'_>, mob: Entity<'_>, _: [f64; 3]) -> Option<[f64; 3]> {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return None;
    }
    let api = mobs::require().ok()?;
    let passenger = *api.passengers(mob).first()?;
    let (input, pose) = entities::require()
        .ok()?
        .with_entity(world, passenger, |rider| {
            let pose = rider.view()?;
            if pose.kind & ENTITY_PLAYER == 0 || rider.vehicle() != Some(mob.id()) {
                return None;
            }
            Some((rider.body()?.input, pose))
        })??;
    let speed = mob.attribute_value("minecraft:movement_speed")? as f32;
    if !mob_ai::require_steering().ok()?.set_speed(mob, speed) {
        return None;
    }
    if let Ok(ai) = mob_ai::require() {
        ai.stop(mob);
        if input[0] != 0. || input[2] != 0. {
            ai.set_target(world, mob, None);
        }
    }
    if input[0] != 0. || input[2] != 0. {
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW,
            yaw: pose.yaw,
            body_yaw: pose.yaw,
            ..Default::default()
        });
        mob.set_pitch(pose.pitch * 0.25);
        set_seat(api, mob);
    }
    // Expiry refuses a new rider. It cannot eject someone already controlling
    // the mount; the release's controlling-passenger method has no timer check.
    Some(steering(input))
}

fn steering(input: [f64; 3]) -> [f64; 3] {
    let sideways = input[0] as f32 * 0.35;
    let mut forward = input[2] as f32 * 0.8;
    if forward < 0. {
        forward *= 0.5;
    }
    [sideways, 0., forward].map(f64::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steering_uses_released_ground_axes_and_halves_reverse() {
        assert_eq!(steering([1., 7., 1.]), [0.35_f32, 0., 0.8].map(f64::from));
        assert_eq!(
            steering([-1., 7., -1.]),
            [-0.35_f32, 0., -0.4].map(f64::from)
        );
        assert_eq!(steering([0.; 3]), [0.; 3]);
    }
}

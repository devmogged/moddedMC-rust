//! The ordinary grown, tamed Tremorsaurus's actual owner mount and native travel.
//! The released G meter, roar, bite and full Citadel seat animation remain separate.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_YAW},
    content::World,
    entities::{self, ENTITY_ALIVE, ENTITY_PLAYER, EntitiesExtension, Entity},
    interaction::{UseMob, UseResult},
    mob_ai,
    mobs::{self, Mobs, MobsExtension},
};

pub(crate) use crate::tremorsaurus_taming::ID;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let api = mobs::require()?;
    api.require_native_pet_state()?;
    for extension in [
        MobsExtension::Taming,
        MobsExtension::PetsSeats,
        MobsExtension::AgeAndBreeding,
    ] {
        api.require_extension(extension)?;
    }
    mobs::require_lifecycle()?;
    let bodies = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::CollisionBox,
        EntitiesExtension::RidingQueries,
    ] {
        bodies.require_extension(extension)?;
    }
    mob_ai::require()?;
    mob_ai::require_steering().map(|_| ())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(
            registry,
            ID,
            0,
            Some(crate::mob_catalog::tick),
            Some(crate::mob_catalog::travel),
        )
}

fn controlling(api: Mobs, mob: Entity<'_>, rider: Entity<'_>) -> Option<EntityView> {
    let view = rider.view()?;
    let owner = api.pet_owner(mob)?;
    if api.kind(mob) != Some(ID)
        || mob.flags() & ENTITY_ALIVE == 0
        || rider.flags() & ENTITY_ALIVE == 0
        || view.kind & ENTITY_PLAYER == 0
        || api.age(mob).is_none_or(|age| age < 0)
        || rider.vehicle() != Some(mob.id())
        || api.passengers(mob).first() != Some(&rider.id())
        || api.uuid(rider) != Some(owner)
    {
        return None;
    }
    Some(view)
}

fn seat(api: Mobs, mob: Entity<'_>) -> bool {
    let (Some(body), Some(view)) = (mob.body(), mob.view()) else {
        return false;
    };
    let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
    let height = body.max[1] - view.position[1];
    // Released flat-ground fixed rider offset on the ordinary riding surface.
    // Citadel's two back-leg solver heights and rider yaw clamp remain open.
    api.set_seat_offset(
        mob,
        0,
        [
            -sin * f64::from(0.6_f32),
            height * 0.75 + f64::from(0.1_f32),
            cos * f64::from(0.6_f32),
        ],
    )
}

pub(crate) fn interact(ctx: &mut UseMob<'_>) -> UseResult {
    if let Some(result) = crate::tremorsaurus_taming::meal(ctx) {
        return result;
    }
    let (Ok(api), Some(mob), Some(player)) = (mobs::require(), ctx.mob, ctx.player) else {
        return UseResult::Fail;
    };
    let base = crate::pet_commands::feed(ctx);
    // This adapter only handles the genuinely empty-hand adult mount.
    // Do not preempt an independently handled non-food item or released skin.
    if !matches!(base, UseResult::Pass) || ctx.sneaking || ctx.stack.count() != 0 {
        return base;
    }
    let Some(owner) = api.pet_owner(mob) else {
        return base;
    };
    if api.age(mob).is_none_or(|age| age < 0) || mob.flags() & ENTITY_ALIVE == 0 {
        return base;
    }
    if api.uuid(player) != Some(owner)
        || player.vehicle().is_some()
        || !api.passengers(mob).is_empty()
    {
        return UseResult::Fail;
    }
    if seat(api, mob) && player.start_riding(mob.id(), false) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

pub(crate) fn tick(_: World<'_>, mob: Entity<'_>) {
    if let Ok(api) = mobs::require()
        && mob.flags() & ENTITY_ALIVE != 0
        && !api.passengers(mob).is_empty()
    {
        seat(api, mob);
    }
}

pub(crate) fn travel(world: World<'_>, mob: Entity<'_>, _: [f64; 3]) -> Option<[f64; 3]> {
    let api = mobs::require().ok()?;
    let mounted = api.passengers(mob).first().and_then(|&id| {
        entities::require().ok()?.with_entity(world, id, |rider| {
            Some((rider.body()?.input, controlling(api, mob, rider)?))
        })?
    });
    let (input, aim) = mounted?;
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
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            yaw: aim.yaw,
            body_yaw: aim.yaw,
            head_yaw: aim.head_yaw,
            ..Default::default()
        });
        mob.set_pitch(aim.pitch * 0.25);
        seat(api, mob);
    }
    let sideways = input[0] as f32 * 0.35;
    let forward = input[2] as f32 * 0.8 * if input[2] < 0. { 0.5 } else { 1. };
    Some([f64::from(sideways), 0., f64::from(forward)])
}

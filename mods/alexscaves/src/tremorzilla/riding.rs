//! Owner-driven ordinary ground and swimming travel from the 2.0.2 ride input.
use moddedmc_api::{
    InterfaceUnavailable,
    abi::{EntityChange, SET_BODY_YAW, SET_YAW},
    content::World,
    entities::{self, ENTITY_ALIVE, ENTITY_PLAYER, EntitiesExtension, Entity},
    mob_ai, mobs,
};

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::FluidDepths)?;
    entities.require_extension(EntitiesExtension::CollisionBox)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    entities.require_extension(EntitiesExtension::RidingQueries)?;
    mob_ai::require_steering()?;
    Ok(())
}

/// Retain native LivingEntity travel and collisions. The Ravager's default
/// controller does not treat a player as its controlling passenger.
pub(crate) fn travel(world: World<'_>, tremorzilla: Entity<'_>, _: [f64; 3]) -> Option<[f64; 3]> {
    if tremorzilla.flags() & ENTITY_ALIVE == 0 {
        return None;
    }
    let api = mobs::require().ok()?;
    let owner = api.pet_owner(tremorzilla)?;
    let rider = *api.passengers(tremorzilla).first()?;
    let bodies = entities::require().ok()?;
    let (input, view) = bodies.with_entity(world, rider, |rider| {
        let view = rider.view()?;
        if view.kind & ENTITY_PLAYER == 0
            || rider.flags() & ENTITY_ALIVE == 0
            || rider.vehicle() != Some(tremorzilla.id())
            || api.uuid(rider) != Some(owner)
        {
            return None;
        }
        Some((rider.body()?.input, view))
    })??;
    let speed = tremorzilla.attribute_value("minecraft:movement_speed")? as f32;
    let water_or_lava = tremorzilla
        .fluid_depths()?
        .into_iter()
        .any(|depth| depth > 0.);
    if let Ok(ai) = mob_ai::require() {
        if ai.target(tremorzilla).is_some() {
            ai.set_target(world, tremorzilla, None);
        }
        ai.stop(tremorzilla);
    }
    if !mob_ai::require_steering()
        .ok()?
        .set_speed(tremorzilla, speed)
    {
        return None;
    }
    if input[0] != 0. || input[2] != 0. {
        tremorzilla.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW,
            yaw: view.yaw,
            body_yaw: view.head_yaw,
            ..Default::default()
        });
        tremorzilla.set_pitch(view.pitch * 0.25);
    }
    Some(ride_input(input, view.pitch, water_or_lava))
}

fn ride_input(raw: [f64; 3], pitch: f32, liquid: bool) -> [f64; 3] {
    let sideways = raw[0] as f32 * if liquid { 0.25 } else { 0.35 };
    let mut forward = raw[2] as f32 * 0.8;
    if forward < 0. {
        forward *= 0.5;
    }
    let vertical = if liquid {
        -pitch.to_radians().sin()
    } else {
        0.
    };
    [sideways, vertical, forward].map(f64::from)
}

#[cfg(test)]
mod tests {
    use super::ride_input;

    #[test]
    fn release_uses_distinct_strafe_and_half_backward_gait() {
        let land = ride_input([1., 0., -1.], -30., false);
        let water = ride_input([1., 0., -1.], -30., true);
        assert_eq!(land, [f64::from(0.35_f32), 0., f64::from(-0.4_f32)]);
        assert_eq!(water, [0.25, 0.5, f64::from(-0.4_f32)]);
        assert_eq!(ride_input([0., 0., 1.], 0., false)[2], f64::from(0.8_f32));
    }
}

//! Alex's Caves 2.0.2's ambient Magnetic Caves Gizmo source.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    effects,
    mobs::{self, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

mod behavior;

pub(crate) const ID: &str = "alexscaves:notor";
const BIOME: &str = "alexscaves:magnetic_caves";
const LIGHT_ROLL: i32 = 4;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    mobs::require()?.require_extension(MobsExtension::NaturalSpawns)?;
    for capability in [
        WorldExtension::MobWorldQueries,
        WorldExtension::RawBrightness,
        WorldExtension::SkyLight,
        WorldExtension::Random,
    ] {
        content.require_extension(capability)?;
    }
    effects::require()?.require_effect_veto()?;
    behavior::require(content)
}

pub(crate) fn register(
    registry: &mut Registry<'_>,
    rule: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mobs::require().map_err(missing)?.add_spawn(
        registry,
        &Spawn {
            kind: ID,
            biomes: BIOME,
            category: SpawnCategory::Ambient,
            weight: 20,
            min_count: 1,
            max_count: 4,
            location: SpawnLocation::OnGroundDefaultMob,
            carrier_rules: false,
        },
        rule,
    )?;
    effects::require().map_err(missing)?.on_effect(
        registry,
        ID,
        crate::mob_catalog::effect_allowed,
    )?;
    behavior::register(registry)
}

pub(crate) fn tick(mob: moddedmc_api::entities::Entity<'_>) {
    behavior::tick(mob)
}

pub(crate) fn move_control(
    world: World<'_>,
    mob: moddedmc_api::entities::Entity<'_>,
    wanted: Option<mobs::MobMoveTarget>,
) -> bool {
    behavior::move_control(world, mob, wanted)
}

pub(crate) fn allows(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // The release exits above sea level before reading light or drawing RNG.
    // Its final Mob placement is the native default ground check, not Allay's.
    if check.biome != BIOME || world.sea_level().is_none_or(|sea| check.position.y >= sea) {
        return false;
    }
    let Some(light) = world
        .sky_darken()
        .and_then(|dark| world.raw_brightness(check.position, dark))
    else {
        return false;
    };
    world
        .random_int(LIGHT_ROLL)
        .is_some_and(|roll| passes_light(light, roll))
}

fn passes_light(light: u8, roll: i32) -> bool {
    i32::from(light) <= roll
}

#[cfg(test)]
mod tests {
    use super::{LIGHT_ROLL, passes_light};

    #[test]
    fn released_ambient_light_draw_is_inclusive_and_refuses_four() {
        assert!(passes_light(0, 0));
        assert!(passes_light(3, LIGHT_ROLL - 1));
        assert!(!passes_light(2, 1));
        assert!(!(0..LIGHT_ROLL).any(|roll| passes_light(4, roll)));
    }
}

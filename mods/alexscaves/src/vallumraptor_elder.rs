//! Ordinary non-group Vallumraptor elder initialization from release 2.0.2.
//! Natural pack group-data admission is a separate path.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::vanilla_spawn_reason,
    content::World,
    entities::{self, Entity},
    equipment::SpawnRandom,
    mobs::{self, MobsExtension},
};

const ID: &str = "alexscaves:vallumraptor";
const ELDER: &str = "alexscaves:vallumraptor_elder";
const MAX_HEALTH: &str = "minecraft:max_health";
const ARMOR: &str = "minecraft:armor";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_opaque_data()?;
    mobs::require()?.require_extension(MobsExtension::SpawnContext)?;
    mobs::require_health()?.require_attributes()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_spawn_context(reg, ID, spawn)
}

fn elder_roll(reason: u32, draw: impl FnOnce() -> Option<u32>) -> Option<bool> {
    // The paid ordinary spawn egg finalizes without group data. A clutch,
    // natural group, command, and structure need their own released authority.
    if reason != vanilla_spawn_reason::SPAWN_ITEM_USE {
        return None;
    }
    draw().map(|roll| roll == 0)
}

fn spawn(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    if let Some(elder) = elder_roll(reason, || random.below(2)) {
        let _ = mob.set_opaque_data(ELDER, &[u8::from(elder)]);
    }
}

pub(crate) fn tick(mob: Entity<'_>) {
    // The release's hasElderAttributes starts false on each new or loaded
    // actor. A nearby ordinary actor's native lifetime starts at zero and
    // increments before its first living tick, including the cold reload.
    // Do not overwrite ordinary attributes on subsequent combat ticks.
    if mob.age() == Some(1)
        && mob.opaque_data(ELDER).as_deref() == Some(&[1][..])
        && let (Ok(health), Ok(mobs)) = (mobs::require_health(), mobs::require())
        && health.set_attribute(mob, MAX_HEALTH, 32.)
        && health.set_attribute(mob, ARMOR, 5.)
    {
        let _ = mobs.heal(mob, 36.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_egg_draws_once_and_other_spawn_reasons_do_not_draw() {
        let mut draws = 0;
        for (roll, expected) in [(0, true), (1, false)] {
            assert_eq!(
                elder_roll(vanilla_spawn_reason::SPAWN_ITEM_USE, || {
                    draws += 1;
                    Some(roll)
                }),
                Some(expected)
            );
        }
        assert_eq!(draws, 2);
        for reason in [
            vanilla_spawn_reason::NATURAL,
            vanilla_spawn_reason::CHUNK_GENERATION,
            vanilla_spawn_reason::BREEDING,
            vanilla_spawn_reason::EVENT,
            vanilla_spawn_reason::LOAD,
            vanilla_spawn_reason::COMMAND,
        ] {
            assert_eq!(
                elder_roll(reason, || panic!("unqualified spawn draw")),
                None
            );
        }
    }
}

//! Ordinary fresh, non-group Vallumraptor Elder state from release 2.0.2.
//! Group leadership and runtime changes of Elder are separate unsupported behavior.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    mobs::{self, MobsExtension},
};

pub(crate) const ID: &str = "alexscaves:vallumraptor";
const ELDER: &str = "alexscaves:vallumraptor_elder";
const MAX_HEALTH: &str = "minecraft:max_health";
const ARMOR: &str = "minecraft:armor";

#[derive(serde::Deserialize)]
struct Saved {
    #[serde(rename = "Elder")]
    elder: i8,
}

fn decode(raw: Option<&[u8]>) -> Option<bool> {
    let Some(raw) = raw else {
        return Some(false);
    };
    match fastnbt::from_bytes::<Saved>(raw).ok()?.elder {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn encode(elder: bool) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&fastnbt::nbt!({"Elder": i8::from(elder)})).ok()
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    let native = mobs::require()?;
    native.require_extension(MobsExtension::SpawnContext)?;
    native.require_extension(MobsExtension::Taming)?;
    mobs::require_health()?.require_attributes()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_spawn_context(registry, ID, spawned)
}

fn spawned(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    // Ordinary non-group item/dispenser spawns take the released one-in-two
    // branch. No group membership or selection is synthesized.
    if matches!(
        reason,
        abi::vanilla_spawn_reason::SPAWN_ITEM_USE | abi::vanilla_spawn_reason::DISPENSER
    ) && let Some(choice) = random.below(2)
        && let Some(data) = encode(choice == 0)
    {
        mob.set_data(ELDER, &data);
    }
}

pub(crate) fn tick(mob: Entity<'_>) {
    // Current owner tickCount starts at zero on reconstruction and advances
    // before the actual native living tick; the embedded callback runs after it.
    // The release's hasElderAttributes is not saved, so an Elder's first live
    // tick applies this transition even on reload. A never-Elder keeps base 28.
    if mob.age() != Some(1) || decode(mob.data(ELDER).as_deref()) != Some(true) {
        return;
    }
    let (Ok(health), Ok(native)) = (mobs::require_health(), mobs::require()) else {
        return;
    };
    if health.set_attribute(mob, MAX_HEALTH, 32.0)
        && health.set_attribute(mob, ARMOR, 5.0)
    {
        native.heal(mob, 36.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_ordinary_elder_is_explicit_and_legacy_defaults_false() {
        assert_eq!(decode(None), Some(false));
        for elder in [false, true] {
            let raw = encode(elder).unwrap();
            assert_eq!(decode(Some(&raw)), Some(elder));
        }
        let invalid = fastnbt::to_bytes(&fastnbt::nbt!({"Elder": 2i8})).unwrap();
        assert_eq!(decode(Some(&invalid)), None);
    }
}

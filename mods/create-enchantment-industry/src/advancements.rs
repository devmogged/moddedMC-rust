//! Fabric's named criteria and persistent machine placer ownership.
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    entities::{self, Entity},
    mobs::{self, Mobs, MobsExtension},
};
use std::{collections::HashMap, sync::OnceLock};

pub const POLISH: &str = "create_enchantment_industry:grind_to_polish";
pub const GRIND: &str = "create_enchantment_industry:gone_with_the_foil";
pub const ENCHANT: &str = "create_enchantment_industry:blazing_enchantment";
pub const SIGIL: &str = "create_enchantment_industry:sigil_forging";
pub const FUSION: &str = "create_enchantment_industry:blazing_fusion";
pub const CASTING: &str = "create_enchantment_industry:sigil_casting";
pub const UNBINDING: &str = "create_enchantment_industry:magic_unbinding";
pub const OSHA: &str = "create_enchantment_industry:osha_violation";
pub const PROBABILITY: &str = "create_enchantment_industry:probability_spike";
pub const TRANSCENDENT: &str = "create_enchantment_industry:transcendent_overclock";
pub const PARADOX: &str = "create_enchantment_industry:paradox_fusion";
pub const BRAND: &str = "create_enchantment_industry:brand_registry";
pub const MASTERPIECE: &str = "create_enchantment_industry:copiable_masterpiece";
pub const MYSTERY: &str = "create_enchantment_industry:copiable_mystery";
pub const AESTHETICS: &str = "create_enchantment_industry:assembly_aesthetics";
pub const SUPPLY_CHAIN: &str = "create_enchantment_industry:supply_chain_refactor";
static MOBS: OnceLock<Mobs> = OnceLock::new();
type Tag = HashMap<String, Value>;

pub fn require() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::CriterionTriggers)?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = MOBS.set(mobs);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = MOBS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for criterion in [
        POLISH,
        GRIND,
        ENCHANT,
        SIGIL,
        FUSION,
        CASTING,
        UNBINDING,
        OSHA,
        PROBABILITY,
        TRANSCENDENT,
        PARADOX,
        BRAND,
        MASTERPIECE,
        MYSTERY,
        AESTHETICS,
        SUPPLY_CHAIN,
    ] {
        mobs.register_criterion_trigger(reg, criterion)?;
    }
    Ok(())
}

pub fn fire(player: Entity<'_>, criterion: &str) {
    if player.as_player().is_some()
        && let Some(mobs) = MOBS.get()
    {
        mobs.fire_criterion_trigger(player, criterion, "{}");
    }
}

fn encode_owner(uuid: [u8; 16]) -> Value {
    Value::IntArray(IntArray::new(
        uuid.as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(i32::from_be_bytes)
            .collect(),
    ))
}

pub(super) fn owner(data: &Tag) -> Option<[u8; 16]> {
    let Value::IntArray(words) = data.get("Owner")? else {
        return None;
    };
    let [a, b, c, d] = &words[..] else {
        return None;
    };
    let words = [a, b, c, d];
    Some(std::array::from_fn(|i| words[i / 4].to_be_bytes()[i % 4]))
}

pub fn placed(world: World<'_>, player: Entity<'_>, pos: Pos, state: u32) {
    if (crate::grindstone_machine::drain_kind(state).is_none()
        && !crate::blaze_fuel::is_state(state)
        && !crate::printer::is_state(state))
        || player.as_player().is_none()
    {
        return;
    }
    let Some(uuid) = MOBS.get().and_then(|m| m.uuid(player)) else {
        return;
    };
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    if snapshot.state != state {
        return;
    }
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
        return;
    };
    data.insert("Owner".into(), encode_owner(uuid));
    if let Ok(bytes) = fastnbt::to_bytes(&data) {
        world.compare_entity(pos, &snapshot, &bytes);
    }
}

/// The release does not queue criteria for offline owners.
pub fn fire_owner(world: World<'_>, data: &Tag, criterion: &str) {
    if let Some(uuid) = owner(data) {
        fire_uuid(world, &uuid, criterion);
    }
}

pub(super) fn fire_uuid(world: World<'_>, uuid: &[u8; 16], criterion: &str) {
    let (Some(mobs), Ok(entities)) = (MOBS.get(), entities::require()) else {
        return;
    };
    if let Some(id) = mobs.by_uuid(world, uuid) {
        entities.with_entity(world, id, |player| fire(player, criterion));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_round_trip_and_malformed_owner() {
        let uuid = [
            0, 1, 2, 3, 128, 129, 130, 131, 4, 5, 6, 7, 252, 253, 254, 255,
        ];
        let mut data = Tag::new();
        assert_eq!(owner(&data), None);
        data.insert("Owner".into(), encode_owner(uuid));
        assert_eq!(owner(&data), Some(uuid));
        data.insert("Owner".into(), Value::IntArray(IntArray::new(vec![1, 2])));
        assert_eq!(owner(&data), None);
    }
}

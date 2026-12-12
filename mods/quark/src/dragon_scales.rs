//! Quark 4.1-490 DragonScalesModule and ElytraDuplicationRecipe.
use moddedmc_api::{
    RegistrationError, Registry,
    crafting::{self, Finished, NativeRecipe},
    resources,
};

const SCALE: &str = "quark:dragon_scale";
const ELYTRA: &str = "minecraft:elytra";

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if !crate::module_enabled("dragon-scales.json") {
        return resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_resource(
                registry,
                "quark:recipe/tweaks/crafting/elytra_duplication.json",
            );
    }
    moddedmc_api::mobs::require_dragon_fight_drops()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(registry, 100, true, SCALE)?;
    crafting::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_native_serializers_exact(
            registry,
            &[("quark:elytra_duplication", Some(SCALE))],
            duplicate,
        )
}

fn duplicate(recipe: &NativeRecipe<'_>) -> Option<Finished> {
    let mut inputs = recipe
        .grid
        .iter()
        .enumerate()
        .filter(|(_, stack)| !stack.is_empty());
    let (Some(first), Some(second), None) = (inputs.next(), inputs.next(), inputs.next()) else {
        return None;
    };
    let (slot, original) = match (
        crate::item_id(first.1)?.as_str(),
        crate::item_id(second.1)?.as_str(),
    ) {
        (ELYTRA, SCALE) => first,
        (SCALE, ELYTRA) => second,
        _ => return None,
    };
    // Only the original retains its wear, enchantments and other components.
    Some(Finished {
        result: fastnbt::to_bytes(&fastnbt::nbt!({"id": ELYTRA, "count": 1i32})).ok()?,
        remainders: vec![(slot, original.to_vec())],
    })
}

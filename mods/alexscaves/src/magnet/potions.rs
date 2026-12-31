//! ACEffectRegistry and MagnetizedEffect from Alex's Caves 2.0.2.

#[path = "../release_effect_definitions.rs"]
mod release_effect_definitions;

use fastnbt::{Value, nbt};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, brewing,
    content::World,
    effects::{self, EffectInstance},
    entities::Entity,
};

pub(crate) const MAGNETIZING: &str = release_effect_definitions::MAGNETIZING_ID;
const COLOR: i32 = release_effect_definitions::MAGNETIZING_COLOR.cast_signed();
const REGULAR: &str = "minecraft:potion";
const SPLASH: &str = "minecraft:splash_potion";
const LINGERING: &str = "minecraft:lingering_potion";
const ORDINARY: &str = "alexscaves.magnetizing";
const EXTENDED: &str = "alexscaves.long_magnetizing";

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    brewing::require()?;
    effects::require()?.require_custom_effects()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    release_effect_definitions::register_magnetizing(
        effects::require().map_err(missing)?,
        reg,
        magnetized,
    )?;
    let brewing = brewing::require().map_err(missing)?;

    let awkward = potion_stack(REGULAR, nbt!({ "potion": "minecraft:awkward" }))?;
    let ordinary = named_stack(REGULAR, ORDINARY)?;
    brewing.add_recipe(reg, &awkward, "alexscaves:ferrouslime_ball", &ordinary)?;
    brewing.add_recipe(
        reg,
        &ordinary,
        "minecraft:redstone",
        &named_stack(REGULAR, EXTENDED)?,
    )?;
    for (name, duration) in [(ORDINARY, 3_600), (EXTENDED, 9_600)] {
        brewing.add_named_effect(reg, name, MAGNETIZING, duration, 0)?;
        // These vanilla container changes retain the registered potion in the original.
        // Named PotionContents carry that identity here rather than a vanilla potion ID.
        let splash = named_stack(SPLASH, name)?;
        brewing.add_recipe(
            reg,
            &named_stack(REGULAR, name)?,
            "minecraft:gunpowder",
            &splash,
        )?;
        brewing.add_recipe(
            reg,
            &splash,
            "minecraft:dragon_breath",
            &named_stack(LINGERING, name)?,
        )?;
    }
    Ok(())
}

fn named_stack(form: &str, name: &str) -> Result<Vec<u8>, RegistrationError> {
    potion_stack(form, nbt!({ "custom_name": name, "custom_color": COLOR }))
}

fn potion_stack(form: &str, contents: Value) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&nbt!({
        "id": form,
        "count": 1,
        "components": { "minecraft:potion_contents": contents },
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

fn magnetized(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    // Dynamics are sampled by each active magnetic field through the same effect ID.
    // The extra Forge arc packets from MagnetizedEffect are presentation-only.
    true
}

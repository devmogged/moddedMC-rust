//! MapWashingModule: replace the entire filled-map stack with blank maps and
//! consume one layer of water, including in creative. The released overlap
//! rule disables washing with Supplementaries unless explicitly overridden.
//! Sneak-use bypasses the cauldron interaction.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{BlockUpdate, UNLOADED_STATE, UPDATE_ALL},
    content::WorldExtension,
    effects,
    interaction::{self, Interaction, InteractionExtension, UseOnBlock, UseResult},
    resources,
};

use crate::CONTENT;

static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static ENABLED: OnceLock<bool> = OnceLock::new();
// Indexed by water level, with the empty cauldron at index zero.
static CAULDRONS: OnceLock<[u32; 4]> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::VanillaItemUse)?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    moddedmc_api::content::require()?.require_extension(WorldExtension::CompareState)?;
    effects::require()?.require_game_events()?;
    resources::require()?.require_packaged_mod_presence()?;
    let _ = INTERACTION.set(interaction);
    Ok(())
}

pub fn register(
    reg: &mut Registry<'_>,
    callback: interaction::Use,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let ignore_overlap = std::fs::read_to_string(moddedmc_api::data_dir().join("map-washing.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|config| config.get("ignoreAntiOverlap")?.as_bool())
        .unwrap_or(false);
    let _ = ENABLED.set(
        crate::module_enabled("map-washing.json")
            && (ignore_overlap || resources.packaged_mod_present("supplementaries") != Some(true)),
    );
    INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_vanilla_use_on_block(reg, callback)
}

fn states() -> Option<&'static [u32; 4]> {
    if let Some(states) = CAULDRONS.get() {
        return Some(states);
    }
    let content = CONTENT.get()?;
    let ids = [
        content.state("minecraft:cauldron")?,
        content.state("minecraft:water_cauldron[level=1]")?,
        content.state("minecraft:water_cauldron[level=2]")?,
        content.state("minecraft:water_cauldron[level=3]")?,
    ];
    let _ = CAULDRONS.set(ids);
    CAULDRONS.get()
}

fn next_level(states: &[u32; 4], current: u32) -> Option<(usize, u32)> {
    let level = states.iter().position(|state| *state == current)?;
    level.checked_sub(1).map(|next| (level, states[next]))
}

fn blank_maps(count: u32) -> Option<Vec<u8>> {
    if count == 0 || count > 64 {
        return None;
    }
    fastnbt::to_bytes(&fastnbt::nbt!({"id": "minecraft:map", "count": count as i32})).ok()
}

pub(crate) fn wash(args: &mut UseOnBlock<'_>) -> UseResult {
    if ENABLED.get() != Some(&true)
        || args.sneaking
        || !matches!(args.item, "filled_map" | "minecraft:filled_map")
    {
        return UseResult::Pass;
    }
    let Some(states) = states() else {
        return UseResult::Pass;
    };
    let mut current = [UNLOADED_STATE];
    if !args.world.read(&[args.position], &mut current) {
        return UseResult::Pass;
    }
    let Some((level, next)) = next_level(states, current[0]) else {
        return UseResult::Pass;
    };
    let (Some(before), Some(after)) = (args.stack.read(), blank_maps(args.stack.count())) else {
        return UseResult::Fail;
    };
    if !args.stack.write(&after) {
        return UseResult::Fail;
    }
    let changed = if level > 1 {
        args.world.compare_state(args.position, current[0], next)
    } else {
        // The current ABI's compare_state cannot change block type. Vanilla's
        // lowerFillLevel similarly performs a normal world write at level one.
        // Recheck the preimage and use the ordinary notify-all path.
        let mut observed = [UNLOADED_STATE];
        args.world.read(&[args.position], &mut observed)
            && observed == current
            && args.world.write(&[BlockUpdate {
                position: args.position,
                state: next,
                flags: UPDATE_ALL,
            }]) == 1
    };
    if changed {
        let position = args.position;
        args.world.emit_game_event(
            "minecraft:block_change",
            [position.x, position.y, position.z].map(|axis| f64::from(axis) + 0.5),
            None,
        );
        UseResult::Success
    } else {
        // The callback holds a private copy of the hand stack; restore it if
        // the water update failed. The before bytes were read from this host.
        if !args.stack.write(&before) {
            moddedmc_api::error(
                "quark: failed to restore original map after cauldron update failure",
            );
        }
        UseResult::Fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn water_levels_only_and_exactly_one_decrement() {
        let states = [42, 51, 52, 53];
        assert_eq!(next_level(&states, 53), Some((3, 52)));
        assert_eq!(next_level(&states, 52), Some((2, 51)));
        assert_eq!(next_level(&states, 51), Some((1, 42)));
        assert_eq!(next_level(&states, 42), None);
        assert_eq!(next_level(&states, 99), None);
    }

    #[test]
    fn replacement_is_fresh_stack_not_a_mutated_filled_map() {
        let bytes = blank_maps(17).unwrap();
        let saved: fastnbt::Value = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(
            saved,
            fastnbt::nbt!({"id": "minecraft:map", "count": 17i32})
        );
        assert!(blank_maps(0).is_none());
        assert!(blank_maps(65).is_none());
    }
}

//! Optional Quark Oddities content. The release activates its modules only
//! when the separate quarkoddities add-on is installed.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::Content,
    items::{self, Item},
    resources,
};

use crate::{BlockSpec, register_solid};

const HIDE: &str = "quark:ravager_hide";
const BONDED: &str = "quark:bonded_ravager_hide";

fn flag(config: Option<&serde_json::Value>, key: &str, default: bool) -> bool {
    config
        .and_then(|value| value.get(key)?.as_bool())
        .unwrap_or(default)
}

fn config(file: &str) -> Option<serde_json::Value> {
    match std::fs::read_to_string(moddedmc_api::data_dir().join(file)) {
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(value) if value.is_object() => Some(value),
            _ => {
                moddedmc_api::error(&format!("quark: invalid {file}; using release defaults"));
                None
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            moddedmc_api::error(&format!("quark: cannot read {file}: {err}; using release defaults"));
            None
        }
    }
}

fn hide_enabled(
    addon: bool,
    oddities: Option<&serde_json::Value>,
    backpack: Option<&serde_json::Value>,
) -> bool {
    flag(oddities, "enabled", addon)
        && flag(backpack, "enabled", true)
        && flag(backpack, "enableRavagerHide", true)
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let resources = resources::require()?;
    resources.require_packaged_mod_presence()?;
    resources.require_pack_item_filter()?;
    resources.require_pack_resource_filter()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    let resources = resources::require().map_err(unavailable)?;
    let addon = resources.packaged_mod_present("quarkoddities") == Some(true);
    let oddities = config("oddities.json");
    let backpack = config("backpack.json");
    if !hide_enabled(addon, oddities.as_ref(), backpack.as_ref()) {
        for id in [HIDE, BONDED] {
            resources.disable_pack_item(reg, id)?;
        }
        for recipe in ["bonded_ravager_hide", "bonded_ravager_hide_uncompress"] {
            let path = format!("oddities/crafting/{recipe}.json");
            resources.disable_pack_resource(reg, &format!("quark:recipe/{path}"))?;
            resources.disable_pack_resource(reg, &format!("quark:advancement/recipes/misc/{path}"))?;
        }
        resources.disable_pack_resource(
            reg,
            "quark:loot_table/blocks/bonded_ravager_hide.json",
        )?;
        return Ok(());
    }

    let stack = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:rabbit_hide",
        "components": {"minecraft:rarity": "rare", "minecraft:max_stack_size": 64i32}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(unavailable)?.add_item(
        reg,
        &Item {
            id: HIDE,
            display_name: "Ravager Hide",
            carrier: "minecraft:rabbit_hide",
            model: "quark:item/ravager_hide",
        },
        &stack,
    )?;
    // BackpackModule uses black map color, GUITAR, wool sounds, strength 1
    // and lava ignition. The black wool material carries the note instrument.
    register_solid(
        content,
        physics,
        reg,
        &BlockSpec {
            path: "bonded_ravager_hide",
            display_name: "Bonded Ravager Hide",
            physical: "minecraft:stone",
            material_template: "minecraft:black_wool",
            sound_from: "minecraft:black_wool",
            map_color: "color_black",
            hardness: 1.0,
            blast_resistance: 1.0,
            tool_required: false,
            pillar: false,
        },
    )?;
    block_fire::require()
        .map_err(unavailable)?
        .set(reg, BONDED, 30, 60, true, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn optional_addon_and_backpack_flags_gate_both_hide_ids() {
        assert!(!hide_enabled(false, None, None));
        assert!(hide_enabled(true, None, None));
        assert!(hide_enabled(false, Some(&json!({"enabled": true})), None));
        assert!(!hide_enabled(true, Some(&json!({"enabled": false})), None));
        assert!(!hide_enabled(true, None, Some(&json!({"enabled": false}))));
        assert!(!hide_enabled(
            true,
            None,
            Some(&json!({"enableRavagerHide": false})),
        ));
    }
}

//! Optional Quark Oddities content. The release activates its modules only
//! when the separate quarkoddities add-on is installed.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    container_loot::{self, EntityLootContext, LootPool},
    content::Content,
    items::{self, Item},
    resources,
};

use crate::{BlockSpec, register_solid};

pub(crate) mod tiny_potato;
// The storage rules are exercised independently until #2498 supplies a
// transaction-wide logical viewport. Do not expose an incomplete crate.
#[cfg(test)]
mod crate_storage;
pub(crate) mod totem;

const HIDE: &str = "quark:ravager_hide";
const BONDED: &str = "quark:bonded_ravager_hide";

#[derive(Clone, Copy)]
struct HideDrops {
    base: u32,
    extra: f64,
}

static HIDE_DROPS: std::sync::OnceLock<HideDrops> = std::sync::OnceLock::new();

impl HideDrops {
    fn from_config(config: Option<&serde_json::Value>) -> Self {
        Self {
            base: config
                .and_then(|value| value.get("baseRavagerHideDrop")?.as_u64())
                .filter(|&value| value <= 4096)
                .map_or(1, |value| value as u32),
            extra: config
                .and_then(|value| value.get("extraChancePerLooting")?.as_f64())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .unwrap_or(0.5),
        }
    }

    fn count_and_chance(self, fortune: i32) -> (u32, f64) {
        // BackpackModule reads Fortune (despite the config's Looting name).
        // Preserve its repeated subtraction and final probability, bounded by
        // the native additive pool's maximum count.
        let mut count = self.base;
        let mut chance = f64::from(fortune.max(0)) * self.extra;
        while chance > f64::from(self.base) && count < 4096 {
            count += 1;
            chance -= 1.0;
        }
        (
            count,
            if count == 4096 {
                0.0
            } else {
                chance.clamp(0.0, 1.0)
            },
        )
    }
}

fn ravager_pools(table: &str, context: EntityLootContext<'_>) -> Vec<LootPool> {
    if table != "minecraft:entities/ravager" || context.entity_type != "minecraft:ravager" {
        return Vec::new();
    }
    let Some(config) = HIDE_DROPS.get() else {
        return Vec::new();
    };
    let (mut count, mut chance) = config.count_and_chance(context.fortune);
    if chance == 1.0 {
        count += 1;
        chance = 0.0;
    }
    let mut pools = Vec::new();
    if count != 0 {
        pools.push(LootPool {
            item: HIDE.into(),
            count,
            chance: 1.0,
        });
    }
    if chance > 0.0 {
        pools.push(LootPool {
            item: HIDE.into(),
            count: 1,
            chance,
        });
    }
    pools
}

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
            moddedmc_api::error(&format!(
                "quark: cannot read {file}: {err}; using release defaults"
            ));
            None
        }
    }
}

pub(crate) fn enabled(resources: resources::Resources) -> bool {
    flag(
        config("oddities.json").as_ref(),
        "enabled",
        resources.packaged_mod_present("quarkoddities") == Some(true),
    )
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
    resources.require_pack_resource_filter()?;
    let addon = resources.packaged_mod_present("quarkoddities") == Some(true);
    if hide_enabled(
        addon,
        config("oddities.json").as_ref(),
        config("backpack.json").as_ref(),
    ) {
        container_loot::require()?.require_entity_pools()?;
    }
    Ok(())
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
            resources
                .disable_pack_resource(reg, &format!("quark:advancement/recipes/misc/{path}"))?;
        }
        resources.disable_pack_resource(reg, "quark:loot_table/blocks/bonded_ravager_hide.json")?;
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
        .set(reg, BONDED, 30, 60, true, false)?;
    HIDE_DROPS.get_or_init(|| HideDrops::from_config(backpack.as_ref()));
    container_loot::require()
        .map_err(unavailable)?
        .register_entity_pools(reg, ravager_pools)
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

    #[test]
    fn ravager_drop_count_uses_release_fortune_thresholds() {
        let defaults = HideDrops::from_config(None);
        assert_eq!(defaults.count_and_chance(0), (1, 0.0));
        assert_eq!(defaults.count_and_chance(1), (1, 0.5));
        assert_eq!(defaults.count_and_chance(2), (1, 1.0));
        assert_eq!(defaults.count_and_chance(3), (2, 0.5));
        assert_eq!(defaults.count_and_chance(4), (2, 1.0));
        let configured = HideDrops::from_config(Some(
            &json!({"baseRavagerHideDrop": 2, "extraChancePerLooting": 0.75}),
        ));
        assert_eq!(configured.count_and_chance(2), (2, 1.0));
        assert_eq!(configured.count_and_chance(4), (3, 1.0));
        assert_eq!(
            (HideDrops {
                base: 0,
                extra: 0.5
            })
            .count_and_chance(1),
            (1, 0.0)
        );
        assert_eq!(
            (HideDrops {
                base: 4096,
                extra: 1.0
            })
            .count_and_chance(i32::MAX),
            (4096, 0.0)
        );
    }
}

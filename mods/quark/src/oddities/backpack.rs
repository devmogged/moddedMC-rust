//! Quark Oddities Backpack 4.1-490: released registration/config defaults.
//! Actual typed physical-owner InventoryMenu extension and spill hooks.
//! No fake chest, copied payer, or inert default module.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::ENTITY_ALIVE,
    content::{Content, World},
    entities::Entity,
    items::{self, Item},
    resources::Resources,
};
use serde_json::Value;

pub(crate) mod armorstand;
mod item_capability;
pub(crate) mod lifecycle;
mod menu;
mod storage;

pub(super) const ID: &str = "quark:backpack";
const OPEN_ACTION: &str = "quark:backpack_open";
const OPEN_KEY: &str = "moddedmc:worn_inventory/quark:backpack";
const OPEN_UNLOCKED_KEY: &str = "moddedmc:worn_inventory_unlocked/quark:backpack";

fn open_action(world: World<'_>, actor: Entity<'_>, id: &str, phase: u8) {
    if id != OPEN_ACTION
        || phase != moddedmc_api::player_actions::ACTION_PRESSED
        || actor.flags() & ENTITY_ALIVE == 0
    {
        return;
    }
    let Some(mode) = moddedmc_api::mobs::require()
        .ok()
        .and_then(|m| m.game_mode(actor))
    else {
        return;
    };
    if !matches!(mode, 0 | 2) {
        return;
    }
    let Some(owner) = actor.player_inventory_stack(lifecycle::CHEST) else {
        return;
    };
    let (Some(image), Ok(stacks), Ok(worn)) = (
        storage::Image::read(&owner),
        moddedmc_api::stacks::require(),
        moddedmc_api::inventory_menu::require_worn_cargo_menu(),
    ) else {
        return;
    };
    if image.validate(stacks) {
        // The typed Host accepts only the exact scoped registered action and
        // physical current chest owner. OFFER is not a paid/installed menu;
        // the native ACK independently checks the same owner and live tag.
        worn.request(world, actor, ID, &owner);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Config {
    pub super_op: bool,
    pub items_tick: bool,
    pub armor_stand_unloading: bool,
}

impl Config {
    fn from_value(value: Option<&Value>) -> Self {
        let flag = |name, default| {
            value
                .and_then(|v| v.get(name)?.as_bool())
                .unwrap_or(default)
        };
        Self {
            super_op: flag("superOpMode", false),
            items_tick: flag("itemsInBackpackTick", true),
            armor_stand_unloading: flag("allowArmorStandUnloading", true),
        }
    }
}

pub(super) fn enabled(addon: bool, oddities: Option<&Value>, backpack: Option<&Value>) -> bool {
    super::flag(oddities, "enabled", addon) && super::flag(backpack, "enabled", true)
}

pub(super) fn require(
    content: Content,
    config: Option<&Value>,
) -> Result<(), InterfaceUnavailable> {
    items::require_defaults()?;
    item_capability::require()?;
    let options = Config::from_value(config);
    lifecycle::require(content, options.items_tick)?;
    if options.armor_stand_unloading {
        armorstand::require()?;
    }
    moddedmc_api::player_actions::require()?;
    moddedmc_api::inventory_menu::require_worn_cargo_menu()?;
    moddedmc_api::stacks::require()?
        .require_extension(moddedmc_api::stacks::StacksExtension::Match)?;
    Ok(())
}

pub(super) fn register(
    reg: &mut Registry<'_>,
    resources: Resources,
    active: bool,
    hide: bool,
    config: Option<&Value>,
) -> Result<(), RegistrationError> {
    for (recipe, admit) in [
        ("backpack", active && hide),
        ("backpack_no_hide", active && !hide),
    ] {
        if !admit {
            let path = format!("oddities/crafting/{recipe}.json");
            resources.disable_pack_resource(reg, &format!("quark:recipe/{path}"))?;
            resources
                .disable_pack_resource(reg, &format!("quark:advancement/recipes/misc/{path}"))?;
        }
    }
    if !active {
        return resources.disable_pack_item(reg, ID);
    }
    let options = Config::from_value(config);
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id":"minecraft:paper", "count":1i32,
        "components":{
            "minecraft:max_stack_size":1i32,
            "minecraft:rarity":"rare",
            "minecraft:unbreakable":{},
            "minecraft:attribute_modifiers":[],
            "minecraft:enchantment_glint_override":0i8,
            "minecraft:equippable":{
                "slot":"chest",
                "equip_sound":"minecraft:item.armor.equip_leather",
                "asset_id":"quark:backpack",
                "damage_on_hurt":0i8
            },
            "minecraft:repairable":{"items":["minecraft:leather"]},
            "minecraft:tooltip_display":{
                "hide_tooltip":0i8,
                "hidden_components":["minecraft:unbreakable"]
            }
        }
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: ID,
                display_name: "Backpack",
                carrier: "minecraft:paper",
                model: "quark:item/backpack",
            },
            &defaults,
        )?;
    lifecycle::register(reg, options)?;
    item_capability::register(reg)?;
    moddedmc_api::player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            reg,
            OPEN_ACTION,
            "key.inventory",
            if options.super_op {
                OPEN_UNLOCKED_KEY
            } else {
                OPEN_KEY
            },
            moddedmc_api::player_actions::ACTION_PRESSED,
            open_action,
        )?;
    // The Host verifies the same registered owner/item/action and its exact
    // semantic E key. Its native PlayerScreenHandler owns full paid grid,
    // cargo, crafting effects, carry cursor and all role/order rules.
    moddedmc_api::inventory_menu::require_worn_cargo_menu()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, ID, OPEN_ACTION, menu::BLOCKED_TAG)?;
    if options.armor_stand_unloading {
        armorstand::configure()?;
    }
    Ok(())
}

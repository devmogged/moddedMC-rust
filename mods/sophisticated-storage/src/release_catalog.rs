use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, Placement, ShapeBox, State},
    crafting::{Finish, Finished},
    items::{self, Item},
};

use crate::{
    API,
    blocks::{HORIZONTAL, horizontal_facing},
    inventory::{Compound, decode_stack},
};

pub(crate) const DECORATION_TABLE: &str = "sophisticatedstorage:decoration_table";
const TABLE_MODEL: &str = "sophisticatedstorage:block/decoration_table";
const TABLE_TEMPLATE: &str = "minecraft:crafting_table";
const TABLE_SHAPE: &[ShapeBox] = &[
    ShapeBox {
        min: [0, 12, 0],
        max: [16, 16, 16],
    },
    ShapeBox {
        min: [1, 8, 1],
        max: [15, 12, 15],
    },
    ShapeBox {
        min: [1, 0, 1],
        max: [4, 8, 4],
    },
    ShapeBox {
        min: [12, 0, 1],
        max: [15, 8, 4],
    },
    ShapeBox {
        min: [1, 0, 12],
        max: [4, 8, 15],
    },
    ShapeBox {
        min: [12, 0, 12],
        max: [15, 8, 15],
    },
];

// Both conversion directions reference the same backpack upgrade, even for mismatched stack tiers.
const BACKPACK_UPGRADES: &[&str] = &[
    "sophisticatedbackpacks:advanced_alchemy_upgrade",
    "sophisticatedbackpacks:advanced_compacting_upgrade",
    "sophisticatedbackpacks:advanced_feeding_upgrade",
    "sophisticatedbackpacks:advanced_filter_upgrade",
    "sophisticatedbackpacks:advanced_jukebox_upgrade",
    "sophisticatedbackpacks:advanced_magnet_upgrade",
    "sophisticatedbackpacks:advanced_pickup_upgrade",
    "sophisticatedbackpacks:advanced_void_upgrade",
    "sophisticatedbackpacks:alchemy_upgrade",
    "sophisticatedbackpacks:auto_blasting_upgrade",
    "sophisticatedbackpacks:auto_smelting_upgrade",
    "sophisticatedbackpacks:auto_smoking_upgrade",
    "sophisticatedbackpacks:blasting_upgrade",
    "sophisticatedbackpacks:compacting_upgrade",
    "sophisticatedbackpacks:crafting_upgrade",
    "sophisticatedbackpacks:feeding_upgrade",
    "sophisticatedbackpacks:filter_upgrade",
    "sophisticatedbackpacks:jukebox_upgrade",
    "sophisticatedbackpacks:magnet_upgrade",
    "sophisticatedbackpacks:pickup_upgrade",
    "sophisticatedbackpacks:smelting_upgrade",
    "sophisticatedbackpacks:smoking_upgrade",
    "sophisticatedbackpacks:stack_downgrade_tier_1",
    "sophisticatedbackpacks:stack_downgrade_tier_2",
    "sophisticatedbackpacks:stack_downgrade_tier_3",
    "sophisticatedbackpacks:stack_upgrade_omega_tier",
    "sophisticatedbackpacks:stack_upgrade_starter_tier",
    "sophisticatedbackpacks:stack_upgrade_tier_1",
    "sophisticatedbackpacks:stack_upgrade_tier_2",
    "sophisticatedbackpacks:stack_upgrade_tier_3",
    "sophisticatedbackpacks:stack_upgrade_tier_4",
    "sophisticatedbackpacks:stonecutter_upgrade",
    "sophisticatedbackpacks:void_upgrade",
];

const ITEMS: &[(&str, &str, &str, u8)] = &[
    (
        "sophisticatedstorage:advanced_alchemy_upgrade",
        "Advanced Alchemy Upgrade",
        "minecraft:item/dragon_breath",
        64,
    ),
    (
        "sophisticatedstorage:advanced_feeding_upgrade",
        "Advanced Feeding Upgrade",
        "minecraft:item/golden_carrot",
        64,
    ),
    (
        "sophisticatedstorage:advanced_hopper_upgrade",
        "Advanced Hopper Upgrade",
        "minecraft:item/hopper",
        64,
    ),
    (
        "sophisticatedstorage:advanced_jukebox_upgrade",
        "Advanced Jukebox Upgrade",
        "minecraft:item/music_disc_cat",
        64,
    ),
    (
        "sophisticatedstorage:advanced_magnet_upgrade",
        "Advanced Magnet Upgrade",
        "minecraft:item/compass_16",
        64,
    ),
    (
        "sophisticatedstorage:advanced_pickup_upgrade",
        "Advanced Pickup Upgrade",
        "minecraft:block/sticky_piston_inventory",
        64,
    ),
    (
        "sophisticatedstorage:advanced_pump_upgrade",
        "Advanced Pump Upgrade",
        "minecraft:item/lava_bucket",
        64,
    ),
    (
        "sophisticatedstorage:advanced_void_upgrade",
        "Advanced Void Upgrade",
        "minecraft:item/ender_eye",
        64,
    ),
    (
        "sophisticatedstorage:alchemy_upgrade",
        "Alchemy Upgrade",
        "minecraft:item/brewing_stand",
        64,
    ),
    (
        "sophisticatedstorage:auto_blasting_upgrade",
        "Auto-blasting Upgrade",
        "minecraft:block/blast_furnace",
        64,
    ),
    (
        "sophisticatedstorage:auto_smelting_upgrade",
        "Auto-smelting Upgrade",
        "minecraft:block/furnace",
        64,
    ),
    (
        "sophisticatedstorage:auto_smoking_upgrade",
        "Auto-smoking Upgrade",
        "minecraft:block/smoker",
        64,
    ),
    (
        "sophisticatedstorage:basic_tier_upgrade",
        "Basic Tier Upgrade",
        "minecraft:item/lever",
        64,
    ),
    (
        "sophisticatedstorage:blasting_upgrade",
        "Blasting Upgrade",
        "minecraft:block/blast_furnace",
        64,
    ),
    (
        "sophisticatedstorage:compression_upgrade",
        "Compression Upgrade",
        "minecraft:block/piston_inventory",
        64,
    ),
    (
        "sophisticatedstorage:crafting_upgrade",
        "Crafting Upgrade",
        "minecraft:block/crafting_table",
        64,
    ),
    (
        "sophisticatedstorage:debug_tool",
        "Debug Tool",
        "minecraft:item/debug_stick",
        1,
    ),
    (
        "sophisticatedstorage:feeding_upgrade",
        "Feeding Upgrade",
        "minecraft:item/apple",
        64,
    ),
    (
        "sophisticatedstorage:hopper_upgrade",
        "Hopper Upgrade",
        "minecraft:item/hopper",
        64,
    ),
    (
        "sophisticatedstorage:inaccessible_slot",
        "Inaccessible Slot",
        "minecraft:item/structure_void",
        1,
    ),
    (
        "sophisticatedstorage:infinity_upgrade",
        "Infinity Upgrade (Admin)",
        "minecraft:item/nether_star",
        64,
    ),
    (
        "sophisticatedstorage:jukebox_upgrade",
        "Jukebox Upgrade",
        "minecraft:block/jukebox",
        64,
    ),
    (
        "sophisticatedstorage:magnet_upgrade",
        "Magnet Upgrade",
        "minecraft:item/compass_16",
        64,
    ),
    (
        "sophisticatedstorage:paintbrush",
        "Paintbrush",
        "minecraft:item/brush",
        1,
    ),
    (
        "sophisticatedstorage:pickup_upgrade",
        "Pickup Upgrade",
        "minecraft:block/piston_inventory",
        64,
    ),
    (
        "sophisticatedstorage:pump_upgrade",
        "Pump Upgrade",
        "minecraft:item/water_bucket",
        64,
    ),
    (
        "sophisticatedstorage:smelting_upgrade",
        "Smelting Upgrade",
        "minecraft:block/furnace",
        64,
    ),
    (
        "sophisticatedstorage:smoking_upgrade",
        "Smoking Upgrade",
        "minecraft:block/smoker",
        64,
    ),
    (
        "sophisticatedstorage:stonecutter_upgrade",
        "Stonecutter Upgrade",
        "minecraft:block/stonecutter",
        64,
    ),
    (
        "sophisticatedstorage:survival_infinity_upgrade",
        "Survival Infinity Upgrade",
        "minecraft:item/echo_shard",
        64,
    ),
    (
        "sophisticatedstorage:void_upgrade",
        "Void Upgrade",
        "minecraft:item/ender_pearl",
        64,
    ),
    (
        "sophisticatedstorage:xp_pump_upgrade",
        "Experience Pump Upgrade",
        "minecraft:item/experience_bottle",
        64,
    ),
];

const FINISHERS: &[(&str, &str)] = &[
    (
        "sophisticatedstorage:advanced_alchemy_upgrade",
        "sophisticatedstorage:alchemy_upgrade",
    ),
    (
        "sophisticatedstorage:advanced_feeding_upgrade",
        "sophisticatedstorage:feeding_upgrade",
    ),
    (
        "sophisticatedstorage:advanced_hopper_upgrade",
        "sophisticatedstorage:hopper_upgrade",
    ),
    (
        "sophisticatedstorage:advanced_jukebox_upgrade",
        "sophisticatedstorage:jukebox_upgrade",
    ),
    (
        "sophisticatedstorage:advanced_magnet_upgrade",
        "sophisticatedstorage:advanced_pickup_upgrade",
    ),
    (
        "sophisticatedstorage:advanced_magnet_upgrade_from_basic",
        "sophisticatedstorage:magnet_upgrade",
    ),
    (
        "sophisticatedstorage:advanced_pickup_upgrade",
        "sophisticatedstorage:pickup_upgrade",
    ),
    (
        "sophisticatedstorage:advanced_pump_upgrade",
        "sophisticatedstorage:pump_upgrade",
    ),
    (
        "sophisticatedstorage:advanced_void_upgrade",
        "sophisticatedstorage:void_upgrade",
    ),
    (
        "sophisticatedstorage:auto_blasting_upgrade",
        "sophisticatedstorage:blasting_upgrade",
    ),
    (
        "sophisticatedstorage:auto_smelting_upgrade",
        "sophisticatedstorage:smelting_upgrade",
    ),
    (
        "sophisticatedstorage:auto_smoking_upgrade",
        "sophisticatedstorage:smoking_upgrade",
    ),
    (
        "sophisticatedstorage:magnet_upgrade",
        "sophisticatedstorage:pickup_upgrade",
    ),
    (
        "sophisticatedstorage:xp_pump_upgrade",
        "sophisticatedstorage:advanced_pump_upgrade",
    ),
];

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let resources =
        moddedmc_api::resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    if resources.packaged_mod_present("sophisticated-backpacks") != Some(true) {
        for id in BACKPACK_UPGRADES {
            resources.disable_pack_item(reg, id)?;
        }
    }

    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults = items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(id, display_name, model, max_count) in ITEMS {
        let item = Item {
            id,
            display_name,
            carrier: "minecraft:paper",
            model,
        };
        if max_count == 64 {
            items.add_item(reg, &item)?;
        } else {
            let defaults_nbt = fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(item.carrier.into())),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:max_stack_size".into(),
                        Value::Int(i32::from(max_count)),
                    )])),
                ),
            ]))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
            defaults.add_item(reg, &item, &defaults_nbt)?;
        }
    }
    let properties = HORIZONTAL.map(|(facing, _)| format!("facing={facing}"));
    let states = std::array::from_fn::<_, 4, _>(|i| State {
        properties: &properties[i],
        physical: TABLE_TEMPLATE,
        model: TABLE_MODEL,
        rotating_model: "",
        x: 0,
        y: HORIZONTAL[i].1,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: TABLE_SHAPE,
    });
    content.add_block(
        reg,
        &Block {
            id: DECORATION_TABLE,
            display_name: "Decoration Table",
            entity: DECORATION_TABLE,
            item_model: TABLE_MODEL,
            states: &states,
        },
        Some(crate::blocks::place),
    )?;
    content.set_block_material(
        reg,
        DECORATION_TABLE,
        &BlockMaterial {
            template: TABLE_TEMPLATE,
            hardness: Some(2.5),
            map_color: Some("wood"),
        },
    )
}

pub(crate) fn placement(placement: &Placement<'_>) -> Option<u32> {
    let api = API.get()?;
    let state = api.content.describe_state(placement.state)?;
    if state.split_once('[')?.0 != DECORATION_TABLE || !placement.yaw.is_finite() {
        return None;
    }
    let facing = HORIZONTAL[horizontal_facing(placement.yaw)].0;
    api.content
        .state(&format!("{DECORATION_TABLE}[facing={facing}]"))
}

pub(crate) fn upgrade_recipes() -> impl Iterator<Item = &'static str> {
    FINISHERS.iter().map(|&(id, _)| id)
}

pub(crate) fn finish_upgrade(recipe: &Finish<'_>) -> Option<Finished> {
    let &(_, source) = FINISHERS.iter().find(|&&(id, _)| id == recipe.recipe)?;
    let mut item = decode_stack(recipe.result)?;
    let upgrade = recipe
        .grid
        .iter()
        .filter_map(|bytes| decode_stack(bytes))
        .find(|item| matches!(item.get("id"), Some(Value::String(id)) if id == source))?;
    if let Some(components) = upgrade.get("components") {
        item.insert("components".into(), components.clone());
    }
    let result = fastnbt::to_bytes(&item).ok()?;
    (result.len() <= moddedmc_api::stacks::MAX_STACK_BYTES).then_some(Finished {
        result,
        remainders: Vec::new(),
    })
}

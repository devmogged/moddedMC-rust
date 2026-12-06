//! VariantChestsModule and the chests registered by WoodSetHandler.
use moddedmc_api::{
    RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, State},
    resources,
};

use crate::{IDENTITY, module_enabled};

struct Chest {
    name: &'static str,
    label: &'static str,
    material: &'static str,
    sound: &'static str,
    module: Option<&'static str>,
    hardness: f32,
    resistance: f32,
}

const fn wood(name: &'static str, label: &'static str, sound: &'static str) -> Chest {
    Chest {
        name,
        label,
        material: "minecraft:chest",
        sound,
        module: None,
        hardness: 2.5,
        resistance: 2.5,
    }
}

const CHESTS: [Chest; 17] = [
    wood("oak", "Oak", "minecraft:oak_planks"),
    wood("spruce", "Spruce", "minecraft:spruce_planks"),
    wood("birch", "Birch", "minecraft:birch_planks"),
    wood("jungle", "Jungle", "minecraft:jungle_planks"),
    wood("acacia", "Acacia", "minecraft:acacia_planks"),
    wood("dark_oak", "Dark Oak", "minecraft:dark_oak_planks"),
    wood("mangrove", "Mangrove", "minecraft:mangrove_planks"),
    wood("cherry", "Cherry", "minecraft:cherry_planks"),
    wood("bamboo", "Bamboo", "minecraft:bamboo_planks"),
    wood("crimson", "Crimson", "minecraft:crimson_planks"),
    wood("warped", "Warped", "minecraft:warped_planks"),
    Chest {
        module: Some("ancient-wood.json"),
        ..wood("ancient", "Ashen", "minecraft:oak_planks")
    },
    Chest {
        module: Some("azalea-wood.json"),
        ..wood("azalea", "Azalea", "minecraft:oak_planks")
    },
    Chest {
        module: Some("blossom-trees.json"),
        ..wood("blossom", "Trumpet", "minecraft:oak_planks")
    },
    Chest {
        name: "nether_brick",
        label: "Nether Brick",
        material: "minecraft:nether_bricks",
        sound: "minecraft:nether_bricks",
        module: None,
        hardness: 2.0,
        resistance: 6.0,
    },
    Chest {
        name: "purpur",
        label: "Purpur",
        material: "minecraft:purpur_block",
        sound: "minecraft:purpur_block",
        module: None,
        hardness: 1.5,
        resistance: 6.0,
    },
    Chest {
        name: "prismarine",
        label: "Prismarine",
        material: "minecraft:prismarine",
        sound: "minecraft:prismarine",
        module: None,
        hardness: 1.5,
        resistance: 6.0,
    },
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let enabled = module_enabled("variant-chests.json");
    if !enabled || !flag("variant-chests.json", "enableRevertingWoodenChests") {
        for (category, recipe) in [
            ("misc", "chest_revert"),
            ("redstone", "trapped_chest_revert"),
        ] {
            let path = format!("building/crafting/{recipe}.json");
            resources.disable_pack_resource(reg, &format!("quark:recipe/{path}"))?;
            resources.disable_pack_resource(
                reg,
                &format!("quark:advancement/recipes/{category}/{path}"),
            )?;
        }
    }

    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let log_recipes =
        module_enabled("utility-recipes.json") && flag("utility-recipes.json", "logsToChests");
    for chest in &CHESTS {
        let name = chest.name;
        if chest.material == "minecraft:chest" && !log_recipes {
            let path = if chest.module.is_some() {
                format!("world/crafting/woodsets/{name}/{name}_chest_wood.json")
            } else {
                format!("building/chests/{name}_chest_wood.json")
            };
            resources.disable_pack_resource(reg, &format!("quark:recipe/{path}"))?;
            resources
                .disable_pack_resource(reg, &format!("quark:advancement/recipes/misc/{path}"))?;
        }
        for trapped in [false, true] {
            let prefix = if trapped { "trapped_" } else { "" };
            let path = format!("{prefix}{}_chest", chest.name);
            let id = format!("quark:{path}");
            if !enabled || !chest.module.is_none_or(module_enabled) {
                resources.disable_pack_item(reg, &id)?;
                continue;
            }
            let physical = format!("minecraft:{prefix}chest");
            let suffix = if trapped { " Trapped Chest" } else { " Chest" };
            let name = format!("{}{suffix}", chest.label);
            let item = format!("minecraft:item/{prefix}chest");

            let mut selectors = Vec::with_capacity(24);
            for facing in ["north", "south", "west", "east"] {
                for kind in ["single", "left", "right"] {
                    for wet in [false, true] {
                        let props = format!("facing={facing},type={kind},waterlogged={wet}");
                        selectors.push((format!("{physical}[{props}]"), props));
                    }
                }
            }
            let states = selectors
                .iter()
                .map(|(physical, properties)| State {
                    properties,
                    physical,
                    model: "minecraft:block/chest",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: IDENTITY,
                    shape: &[],
                })
                .collect::<Vec<_>>();

            content.add_block(
                reg,
                &Block {
                    id: &id,
                    display_name: &name,
                    entity: &physical,
                    item_model: &item,
                    states: &states,
                },
                None,
            )?;
            content.set_block_material(
                reg,
                &id,
                &BlockMaterial {
                    template: chest.material,
                    hardness: None,
                    map_color: None,
                },
            )?;
            physics.set(
                reg,
                &id,
                chest.hardness,
                chest.resistance,
                chest.material != "minecraft:chest",
                chest.sound,
            )?;
            fire.set(reg, &id, 0, 0, false, false)?;
        }
    }
    Ok(())
}

fn flag(file: &str, key: &str) -> bool {
    std::fs::read_to_string(moddedmc_api::data_dir().join(file))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|config| config.get(key)?.as_bool())
        .unwrap_or(true)
}

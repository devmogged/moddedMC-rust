//! VariantBookshelvesModule: vanilla colors and Quark woodsets.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, State},
    items, resources,
};

use crate::{IDENTITY, module_enabled, vertical_planks};

const WOODS: [(&str, &str); 10] = [
    ("spruce", "Spruce"),
    ("birch", "Birch"),
    ("jungle", "Jungle"),
    ("acacia", "Acacia"),
    ("dark_oak", "Dark Oak"),
    ("crimson", "Crimson"),
    ("warped", "Warped"),
    ("mangrove", "Mangrove"),
    ("bamboo", "Bamboo"),
    ("cherry", "Cherry"),
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    items::require_vanilla_overrides()?.require_components()
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let enabled = module_enabled("variant-bookshelves.json");
    let vanilla_enabled = enabled
        && !["woodworks", "woodster", "carved_wood"]
            .into_iter()
            .any(|id| resources.packaged_mod_present(id) == Some(true));
    for (wood, name) in WOODS {
        if vanilla_enabled {
            register_one(
                content,
                physics,
                registry,
                wood,
                name,
                &format!("minecraft:{wood}_planks"),
            )?;
        } else {
            resources.disable_pack_item(registry, &format!("quark:{wood}_bookshelf"))?;
        }
    }
    for (wood, module) in [
        ("ancient", "ancient-wood.json"),
        ("azalea", "azalea-wood.json"),
        ("blossom", "blossom-trees.json"),
    ] {
        if !enabled || !module_enabled(module) {
            resources.disable_pack_item(registry, &format!("quark:{wood}_bookshelf"))?;
        }
    }
    if !vanilla_enabled {
        for recipe in ["oak_bookshelf", "lectern_with_variant_bookshelves"] {
            resources.disable_pack_resource(
                registry,
                &format!("quark:recipe/building/crafting/bookshelves/{recipe}.json"),
            )?;
        }
        return Ok(());
    }
    let change_names =
        std::fs::read_to_string(moddedmc_api::data_dir().join("variant-bookshelves.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|config| config.get("changeNames")?.as_bool())
            .unwrap_or(true);
    if change_names {
        let patch = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:bookshelf",
            "count": 1i32,
            "components": {"minecraft:item_name": {"translate": "block.quark.oak_bookshelf"}}
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        items::require_vanilla_overrides()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .components(registry, "minecraft:bookshelf", &patch)?;
    }
    Ok(())
}

pub(crate) fn register_woodset(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    wood: &str,
    name: &str,
) -> Result<(), RegistrationError> {
    register_one(
        content,
        physics,
        registry,
        wood,
        name,
        "minecraft:oak_planks",
    )?;
    vertical_planks::wood_properties(registry, &format!("quark:{wood}_bookshelf"), 300)
}

fn register_one(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
    wood: &str,
    name: &str,
    physical: &str,
) -> Result<(), RegistrationError> {
    let path = format!("{wood}_bookshelf");
    let id = format!("quark:{path}");
    let display_name = format!("{name} Bookshelf");
    let model = format!("quark:block/{path}");
    let item_model = format!("quark:item/{path}");
    let states = [State {
        properties: "",
        // Nether variants must inherit non-burnable physical states.
        physical,
        model: &model,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: IDENTITY,
        shape: &[],
    }];
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: &display_name,
            entity: "",
            item_model: &item_model,
            states: &states,
        },
        None,
    )?;
    content.set_block_material(
        registry,
        &id,
        &BlockMaterial {
            template: physical,
            hardness: Some(1.5),
            map_color: Some("wood"),
        },
    )?;
    physics.set(registry, &id, 1.5, 1.5, false, physical)
}

//! VerticalPlanksModule, using Zeta 1.1-41's VanillaWoods.ALL.
use moddedmc_api::{
    RegistrationError, Registry, block_fire,
    content::{Block, BlockMaterial, Content, State},
    items,
};

use crate::IDENTITY;

const WOODS: [(&str, &str); 11] = [
    ("oak", "Oak"),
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

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let fuel = items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {"minecraft:cooking_fuel": {"burn_time": 300i32}}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    for (wood, name) in WOODS {
        let path = format!("vertical_{wood}_planks");
        let id = format!("quark:{path}");
        let display_name = format!("Vertical {name} Planks");
        let physical = format!("minecraft:{wood}_planks");
        let model = format!("quark:block/{path}");
        let item_model = format!("quark:item/{path}");
        let states = [State {
            properties: "",
            physical: &physical,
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
        // Quark copies the properties of the corresponding ordinary planks.
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: &physical,
                hardness: None,
                map_color: None,
            },
        )?;
        // ZetaBlock uses the copied plank material's lava ignition and wood
        // sound for its fire defaults. Nether woods are excluded from fuel.
        let combustible = !matches!(wood, "crimson" | "warped");
        if combustible {
            fire.set(registry, &id, 5, 20, true, false)?;
            fuel.set(registry, &id, &defaults)?;
        } else {
            fire.set(registry, &id, 0, 0, false, false)?;
        }
    }
    Ok(())
}

pub(crate) fn wood_properties(
    registry: &mut Registry<'_>,
    id: &str,
    burn_time: i32,
) -> Result<(), RegistrationError> {
    block_fire::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, id, 5, 20, true, false)?;
    wood_fuel(registry, id, burn_time)
}

pub(crate) fn wood_fuel(
    registry: &mut Registry<'_>,
    id: &str,
    burn_time: i32,
) -> Result<(), RegistrationError> {
    let defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {"minecraft:cooking_fuel": {"burn_time": burn_time}}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_block_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, id, &defaults)
}

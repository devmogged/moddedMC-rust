use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, ShapeBox, State},
    items,
};

const ID: &str = "alexsmobs:straddlite_block";
const MATERIAL: BlockMaterial<'static> = BlockMaterial {
    template: "minecraft:ancient_debris",
    hardness: Some(1.0),
    map_color: Some("metal"),
};

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_block_material()?;
    items::require_block_defaults()?;
    Ok(())
}

pub(super) fn fireproof_defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([(
                "minecraft:damage_resistant".into(),
                Value::Compound(super::MobNbt::from([(
                    "types".into(),
                    Value::String("#minecraft:is_fire".into()),
                )])),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let content = content::require().map_err(missing)?;
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Block of Straddlite",
            entity: "",
            item_model: "minecraft:block/netherite_block",
            states: &[State {
                properties: "",
                physical: "minecraft:ancient_debris",
                model: "minecraft:block/netherite_block",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[ShapeBox {
                    min: [0, 0, 0],
                    max: [16, 16, 16],
                }],
            }],
        },
        None,
    )?;
    content.set_block_material(reg, ID, &MATERIAL)?;
    items::require_block_defaults()
        .map_err(missing)?
        .set(reg, ID, &fireproof_defaults()?)
}

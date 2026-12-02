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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value as Json;

    #[test]
    fn storage_block_round_trips_nine_ingots() {
        let pack: Json = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/straddlite_block.json"
        ))
        .unwrap();
        let unpack: Json = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/straddlite_from_block.json"
        ))
        .unwrap();
        assert_eq!(
            pack["pattern"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row.as_str().unwrap().matches('S').count())
                .sum::<usize>(),
            9
        );
        assert_eq!(pack["key"]["S"]["item"], "alexsmobs:straddlite");
        assert_eq!(pack["result"]["id"], ID);
        assert_eq!(unpack["ingredients"][0]["item"], ID);
        assert_eq!(unpack["result"]["id"], "alexsmobs:straddlite");
        assert_eq!(unpack["result"]["count"], 9);
    }
}

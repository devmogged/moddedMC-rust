//! Physical block and release data for the transmutation table.
use moddedmc_api::{
    RegistrationError, Registry, block_light,
    content::{self, Block, BlockMaterial, Placement, ShapeBox, State},
    items,
};

pub(super) const ID: &str = "alexsmobs:transmutation_table";
const FACING: [&str; 4] = ["north", "east", "south", "west"];
const BASE: ShapeBox = ShapeBox {
    min: [1, 0, 1],
    max: [15, 5, 15],
};
// The ABI uses whole sixteenths; the release arms occupy 5.5..10.5.
const NS: [ShapeBox; 2] = [
    BASE,
    ShapeBox {
        min: [1, 5, 5],
        max: [15, 16, 11],
    },
];
const EW: [ShapeBox; 2] = [
    BASE,
    ShapeBox {
        min: [5, 5, 1],
        max: [11, 16, 15],
    },
];

fn facing(yaw: f32) -> &'static str {
    FACING[((yaw / 90.).round() as i32).rem_euclid(4) as usize]
}

pub(super) fn place(p: Placement<'_>) -> Option<u32> {
    content::require()
        .ok()?
        .state(&format!("{ID}[facing={}]", facing(p.yaw)))
}

fn item_defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1i32,
        "components": {
            "minecraft:rarity": "epic",
            "minecraft:damage_resistant": {"types": "#minecraft:is_fire"},
        },
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let c = content::require().map_err(missing)?;
    let properties = FACING.map(|f| format!("facing={f}"));
    let states = properties
        .iter()
        .enumerate()
        .map(|(i, properties)| State {
            properties,
            physical: "minecraft:enchanting_table",
            model: "minecraft:block/enchanting_table",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: if i % 2 == 0 { &NS } else { &EW },
        })
        .collect::<Vec<_>>();
    // The release's custom renderer is still pending.
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Transmutation Table",
            entity: ID,
            item_model: "minecraft:block/enchanting_table",
            states: &states,
        },
        Some(super::feeder::place),
    )?;
    c.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:enchanting_table",
            hardness: Some(1.),
            map_color: Some("color_black"),
        },
    )?;
    let light = block_light::require().map_err(missing)?;
    for f in FACING {
        light.set_emission(reg, &format!("{ID}[facing={f}]"), 2)?;
    }
    items::require_block_defaults()
        .map_err(missing)?
        .set(reg, ID, &item_defaults()?)
}

#[cfg(test)]
mod tests {
    use super::item_defaults;
    use fastnbt::Value;

    #[test]
    fn transmutation_table_item_retains_release_rarity_and_fire_resistance() {
        let stack: crate::MobNbt = fastnbt::from_bytes(&item_defaults().unwrap()).unwrap();
        assert_eq!(
            stack.get("id"),
            Some(&Value::String("minecraft:paper".into()))
        );
        assert_eq!(stack.get("count"), Some(&Value::Int(1)));
        let Some(Value::Compound(components)) = stack.get("components") else {
            panic!("expected explicit block item components");
        };
        assert_eq!(components.len(), 2);
        assert_eq!(
            components.get("minecraft:rarity"),
            Some(&Value::String("epic".into()))
        );
        let Some(Value::Compound(resistance)) = components.get("minecraft:damage_resistant")
        else {
            panic!("expected fire resistance component");
        };
        assert_eq!(resistance.len(), 1);
        assert_eq!(
            resistance.get("types"),
            Some(&Value::String("#minecraft:is_fire".into()))
        );
    }
}

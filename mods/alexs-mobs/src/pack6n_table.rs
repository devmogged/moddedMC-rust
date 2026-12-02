//! Physical block and release data for the transmutation table.
use moddedmc_api::{
    RegistrationError, Registry, block_light,
    content::{self, Block, BlockMaterial, Placement, ShapeBox, State},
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
    // shortcut: original renderer, three-choice transmutation menu, XP debit,
    // per-player history and optional destruction explosion are not implemented.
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_faces_the_player_and_rotates_arm_axis() {
        for (yaw, direction) in [
            (0., "north"),
            (90., "east"),
            (180., "south"),
            (-90., "west"),
            (360., "north"),
        ] {
            assert_eq!(facing(yaw), direction);
        }
        assert_eq!(NS[0].min, EW[0].min);
        assert_eq!(NS[1].max, [15, 16, 11]);
        assert_eq!(EW[1].max, [11, 16, 15]);
    }

    #[test]
    fn release_recipe_and_drop_alternatives() {
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/transmutation_table.json"
        ))
        .unwrap();
        assert_eq!(recipe["pattern"], serde_json::json!([" N ", "S S", "OOO"]));
        assert_eq!(recipe["key"]["S"]["item"], "alexsmobs:farseer_arm");
        assert_eq!(recipe["result"]["id"], ID);
        let loot: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/loot_table/blocks/transmutation_table.json"
        ))
        .unwrap();
        let children = &loot["pools"][0]["entries"][0]["children"];
        assert_eq!(children[0]["name"], ID);
        assert_eq!(
            children[0]["conditions"][0]["predicate"]["predicates"]["minecraft:enchantments"][0]["enchantments"],
            "minecraft:silk_touch"
        );
        assert_eq!(children[1]["name"], "minecraft:nether_star");
    }
}

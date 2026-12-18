use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{CollisionBox, UNLOADED_STATE},
    block_physics::BlockPhysics,
    block_ticks::{self, ScheduledBlock},
    content::{Content, NeighborShape, World, placement},
    items::{self, BlockItemDefaults},
    loaded_volume,
};

use crate::{
    CONTENT,
    catalog::{Food, axis_variants},
    galena::{Material, Variant, register_block, slabs, whole_block},
    neodymium::relative,
    static_materials::consume_effect,
};

const CHOCOLATE: Material = Material {
    template: "minecraft:stone",
    hardness: 1.0,
    blast_resistance: 2.0,
    map_color: Some("color_brown"),
    sound_from: "minecraft:mud_bricks",
    tool_required: false,
};
const CANE: Material = Material {
    hardness: 2.0,
    blast_resistance: 3.0,
    map_color: Some("color_red"),
    sound_from: "minecraft:calcite",
    ..CHOCOLATE
};
const ICE_CREAM: [(&str, &str); 3] = [
    ("vanilla_ice_cream", "Vanilla Ice Cream"),
    ("chocolate_ice_cream", "Chocolate Ice Cream"),
    ("sweetberry_ice_cream", "Sweetberry Ice Cream"),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;

    for (path, name, material) in [
        ("block_of_chocolate", "Block of Chocolate", CHOCOLATE),
        ("candy_cane_block", "Candy Cane Block", CANE),
        (
            "chiseled_candy_cane_block",
            "Chiseled Candy Cane Block",
            CANE,
        ),
        (
            "stripped_candy_cane_block",
            "Stripped Candy Cane Block",
            CANE,
        ),
    ] {
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &axis_variants(path, path),
            Some(crate::place),
            material,
        )?;
        let id = format!("alexscaves:{path}");
        content.set_block_entityless(registry, &id)?;
        set_food(defaults, registry, &id, Food(2, 0.1))?;
    }
    const CAKE_LAYER: &str = "cake_layer";
    register_block(
        content,
        physics,
        registry,
        (CAKE_LAYER, "Cake Layer"),
        &axis_variants(CAKE_LAYER, CAKE_LAYER),
        Some(crate::place),
        Material {
            hardness: 1.5,
            blast_resistance: 1.0,
            map_color: Some("dirt"),
            sound_from: "minecraft:white_wool",
            ..CHOCOLATE
        },
    )?;
    content.set_block_entityless(registry, "alexscaves:cake_layer")?;
    set_food(defaults, registry, "alexscaves:cake_layer", Food(1, 0.1))?;
    for source in [
        "alexscaves:candy_cane_block",
        "alexscaves:chiseled_candy_cane_block",
    ] {
        content.set_axe_stripped(registry, source, "alexscaves:stripped_candy_cane_block")?;
    }

    const ROOT: &str = "alexscaves:licoroot";
    register_block(
        content,
        physics,
        registry,
        ("licoroot", "Licoroot"),
        &axis_variants("licoroot", "licoroot"),
        Some(crate::place),
        Material {
            template: "minecraft:crimson_stem",
            hardness: 1.0,
            blast_resistance: 1.5,
            map_color: Some("color_black"),
            sound_from: "minecraft:crimson_planks",
            tool_required: false,
        },
    )?;
    content.set_block_entityless(registry, ROOT)?;
    defaults.set(
        registry,
        ROOT,
        &Food(3, 0.1).defaults_with_effects(vec![consume_effect("minecraft:nausea", 200, 0.1)])?,
    )?;

    for (path, name, material, variants, food) in [
        (
            "block_of_frosted_chocolate",
            "Block of Frosted Chocolate",
            Material {
                map_color: Some("color_pink"),
                ..CHOCOLATE
            },
            vec![whole_block("block_of_frosted_chocolate", "minecraft:stone")],
            Food(2, 0.1),
        ),
        (
            "sugar_glass",
            "Sugar Glass",
            Material {
                template: "minecraft:glass",
                hardness: 0.3,
                blast_resistance: 0.0,
                map_color: Some("color_light_blue"),
                sound_from: "minecraft:glass",
                tool_required: true,
            },
            vec![whole_block("sugar_glass", "minecraft:glass")],
            Food(1, 0.1),
        ),
        (
            "frostmint",
            "Frostmint",
            Material {
                template: "minecraft:oak_slab",
                hardness: 1.0,
                blast_resistance: 1.5,
                map_color: Some("wool"),
                sound_from: "minecraft:stone",
                tool_required: false,
            },
            slabs("frostmint_slab", "frostmint"),
            Food(3, 0.1),
        ),
    ] {
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &variants,
            None,
            material,
        )?;
        let id = format!("alexscaves:{path}");
        content.set_block_entityless(registry, &id)?;
        set_food(defaults, registry, &id, food)?;
    }
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<FrostedChocolate>(registry, FROSTED)?;
    content.set_glass_render(registry, "alexscaves:sugar_glass", true)?;

    for (path, name) in ICE_CREAM {
        let variants = ["", "_bottom", "_dripping"].map(|suffix| format!("{path}{suffix}"));
        let variants: [Variant; 3] = std::array::from_fn(|kind| {
            whole_block(&variants[kind], "minecraft:stone").with_properties(format!("type={kind}"))
        });
        register_block(
            content,
            physics,
            registry,
            (path, name),
            &variants,
            None,
            Material {
                template: "minecraft:stone",
                hardness: 3.0,
                blast_resistance: 3.0,
                map_color: Some("terracotta_white"),
                sound_from: "minecraft:slime_block",
                tool_required: true,
            },
        )?;
        let id = format!("alexscaves:{path}");
        content.set_block_entityless(registry, &id)?;
        placement.set(
            registry,
            &id,
            crate::native_place,
            crate::can_replace,
            false,
        )?;
        set_food(defaults, registry, &id, Food(4, 0.2))?;
        let dripping = CollisionBox {
            min: [0.0, 0.125, 0.0],
            max: [1.0; 3],
        };
        content.set_state_shapes(
            registry,
            &format!("{id}[type=2]"),
            &[dripping],
            &[dripping],
            None,
        )?;
    }
    Ok(())
}

fn set_food(
    defaults: BlockItemDefaults,
    registry: &mut Registry<'_>,
    id: &str,
    food: Food,
) -> Result<(), RegistrationError> {
    defaults.set(registry, id, &food.defaults()?)
}

fn ice_cream_id(content: Content, state: u32) -> Option<String> {
    let description = content.describe_state(state)?;
    let (id, _) = description.split_once('[')?;
    let path = id.strip_prefix("alexscaves:")?;
    ICE_CREAM
        .iter()
        .any(|&(kind, _)| kind == path)
        .then(|| id.to_owned())
}

fn supported_variant(world: World<'_>, position: Pos, state: u32) -> Option<u32> {
    let content = *CONTENT.get()?;
    let id = ice_cream_id(content, state)?;
    let below = relative(position, 0);
    let mut support = [UNLOADED_STATE];
    if !world.read(&[below], &mut support) || support[0] == UNLOADED_STATE {
        return Some(state);
    }
    let kind = if ice_cream_id(content, support[0]).as_deref() == Some(&id) {
        0
    } else if world.face_sturdy(below, 1) {
        1
    } else {
        2
    };
    content.state(&format!("{id}[type={kind}]"))
}

pub(crate) fn select(placement: &placement::Context<'_>) -> Option<u32> {
    supported_variant(
        placement.world,
        placement.hit.position,
        placement.hit.default_state,
    )
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    if update.direction == 1
        && let Some(chocolate) = unfrosted_state(update.world, update.position, update.state)
    {
        return Some(chocolate);
    }
    supported_variant(update.world, update.position, update.state)
        .filter(|&state| state != update.state)
}

// The upstream placement/shape/random-tick hooks share this irreversible change.
pub(crate) const FROSTED: &str = "alexscaves:block_of_frosted_chocolate";
const FROSTING: &str = "alexscaves:block_of_frosting";
const CHOCOLATE_DEFAULT: &str = "alexscaves:block_of_chocolate[axis=y]";

fn is_frosted(content: Content, state: u32) -> bool {
    content
        .describe_state(state)
        .is_some_and(|name| name.split('[').next() == Some(FROSTED))
}

fn loses_frost(full_down_face: bool, can_occlude: bool, frosting: bool, full_fluid: bool) -> bool {
    full_down_face && can_occlude && !frosting && !full_fluid
}

// LiquidBlock encodes source in row 0, amounts 7..1 in 1..=7, and
// all eight falling rows in 8..=15 as amount 8, even for registered fluids.
// A waterlogged block also contains amount eight; only interpret the level
// property as a falling-fluid encoding when the host identifies a liquid block.
fn full_fluid(source: bool, waterlogged: bool, liquid_block: bool, description: &str) -> bool {
    source
        || waterlogged
        || (liquid_block
            && description
                .split_once('[')
                .and_then(|(_, properties)| properties.strip_suffix(']'))
                .and_then(|properties| {
                    properties
                        .split(',')
                        .find_map(|property| property.strip_prefix("level="))
                })
                .and_then(|level| level.parse::<u8>().ok())
                .is_some_and(|level| (8..=15).contains(&level)))
}

fn unfrosted_state(world: World<'_>, pos: Pos, state: u32) -> Option<u32> {
    let content = *CONTENT.get()?;
    if !is_frosted(content, state) {
        return None;
    }
    let above = pos.offset(0, 1, 0);
    let cover = crate::FLUIDS.get()?.inspect(world, above)?;
    let cover_state = content.describe_state(cover.state)?;
    let frosting = cover_state.split('[').next() == Some(FROSTING);
    loses_frost(
        world.face_sturdy(above, 0),
        world.block_can_occlude(above)?,
        frosting,
        full_fluid(
            cover.source,
            cover.waterlogged,
            cover.liquid_block,
            &cover_state,
        ),
    )
    .then(|| content.state(CHOCOLATE_DEFAULT))
    .flatten()
}

struct FrostedChocolate;

impl ScheduledBlock for FrostedChocolate {
    // Placement selection can only return states of the placed block type.
    // Commit the equivalent loaded-cell conversion from the successful placed
    // callback, with inventory debit left to native placement.
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(unfrost_loaded);
    fn tick(_: World<'_>, _: Pos, _: u32) {}
}

pub(crate) fn unfrost_loaded(world: World<'_>, pos: Pos, state: u32) {
    if let (Some(chocolate), Ok(cells)) = (
        unfrosted_state(world, pos, state),
        loaded_volume::require_cell_replace(),
    ) {
        cells.replace_state(world, pos, state, chocolate);
    }
}

#[cfg(test)]
mod tests {
    use super::{full_fluid, loses_frost};

    #[test]
    fn amount_eight_includes_source_waterlogging_and_native_falling_rows() {
        for level in 0..=16 {
            let water = format!("minecraft:water[level={level}]");
            assert_eq!(
                full_fluid(level == 0, false, true, &water),
                level == 0 || (8..=15).contains(&level)
            );
            assert!(!full_fluid(false, false, false, &water));
        }
        assert!(full_fluid(
            false,
            false,
            true,
            "alexscaves:purple_soda[level=13]"
        ));
        assert!(!full_fluid(
            false,
            false,
            true,
            "alexscaves:purple_soda[level=broken]"
        ));
        assert!(full_fluid(
            false,
            true,
            false,
            "minecraft:glass_pane[waterlogged=true]"
        ));
    }

    #[test]
    fn only_a_full_occluding_cover_without_either_exemption_removes_frost() {
        assert!(loses_frost(true, true, false, false));
        assert!(!loses_frost(false, true, false, false));
        assert!(!loses_frost(true, false, false, false));
        assert!(!loses_frost(true, true, true, false));
        assert!(!loses_frost(true, true, false, true));
    }
}

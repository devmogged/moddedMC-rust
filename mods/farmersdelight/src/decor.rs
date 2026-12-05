use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, block_fire, block_physics,
    content::{Block, Content, Placement, State},
};

pub(super) const RICE: &str = "farmersdelight:rice_bale";
pub(super) const STRAW: &str = "farmersdelight:straw_bale";
const RUG: &str = "farmersdelight:canvas_rug";

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    block_fire::require()?;
    block_physics::require()?.require_landing_damage_multiplier()
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let straw = [
        ("axis=y", "farmersdelight:block/straw_bale", 0, 0),
        (
            "axis=x",
            "farmersdelight:block/straw_bale_horizontal",
            90,
            90,
        ),
        (
            "axis=z",
            "farmersdelight:block/straw_bale_horizontal",
            90,
            0,
        ),
    ];
    let rice = [
        ("facing=up", 0, 0),
        ("facing=down", 180, 0),
        ("facing=north", 90, 0),
        ("facing=south", 90, 180),
        ("facing=west", 90, 270),
        ("facing=east", 90, 90),
    ]
    .map(|(properties, x, y)| (properties, "farmersdelight:block/rice_bale", x, y));
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, name, variants) in [
        (STRAW, "Straw Bale", straw.as_slice()),
        (RICE, "Rice Bale", rice.as_slice()),
    ] {
        let states: Vec<_> = variants
            .iter()
            .map(|&(properties, model, x, y)| State {
                properties,
                model,
                physical: "minecraft:hay_block",
                rotating_model: "",
                x,
                y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: &format!(
                    "farmersdelight:item/{}",
                    id.trim_start_matches("farmersdelight:")
                ),
                states: &states,
            },
            Some(crate::place_block),
        )?;
        fire.set(registry, id, 60, 20, true, false)?;
        physics.set_landing_damage_multiplier(registry, id, 0.2)?;
    }

    content.add_block(
        registry,
        &Block {
            id: RUG,
            display_name: "Canvas Rug",
            entity: "",
            item_model: "farmersdelight:item/canvas_rug",
            states: &[State {
                properties: "",
                model: "farmersdelight:block/canvas_rug",
                physical: "minecraft:white_carpet",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            }],
        },
        None,
    )?;
    physics.set(registry, RUG, 0.2, 0.2, false, "minecraft:grass_block")
}

pub(super) fn place_straw(context: Placement<'_>) -> Option<u32> {
    let axis = ["y", "y", "z", "z", "x", "x"].get(usize::from(context.face))?;
    crate::CONTENT
        .get()?
        .state(&format!("{STRAW}[axis={axis}]"))
}

pub(super) fn place_rice(context: Placement<'_>) -> Option<u32> {
    // The content callback gives the face of the placed cell, opposite the clicked face.
    let facing = ["up", "down", "south", "north", "east", "west"].get(usize::from(context.face))?;
    crate::CONTENT
        .get()?
        .state(&format!("{RICE}[facing={facing}]"))
}

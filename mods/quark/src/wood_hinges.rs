//! Hinged doors and trapdoors from the three WoodSetHandler registrations.
use moddedmc_api::{
    RegistrationError, Registry, block_fire,
    block_physics::BlockPhysics,
    content::{
        Block, BlockMaterial, Content, State, VanillaDoorSelectors, VanillaTrapdoorSelectors,
    },
};

use crate::{IDENTITY, module_enabled, vertical_planks};

const WOODS: &[(&str, &str, &str, &str)] = &[
    ("ancient", "Ashen", "ancient-wood.json", "terracotta_white"),
    ("azalea", "Azalea", "azalea-wood.json", "color_light_green"),
    ("blossom", "Trumpet", "blossom-trees.json", "color_red"),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(wood, display, module, color) in WOODS {
        if !module_enabled(module) {
            continue;
        }
        for trapdoor in [false, true] {
            let kind = if trapdoor { "trapdoor" } else { "door" };
            let label = if trapdoor { "Trapdoor" } else { "Door" };
            let name = format!("{wood}_{kind}");
            let id = format!("quark:{name}");
            let template = format!("minecraft:oak_{kind}");
            let selectors = std::array::from_fn::<_, 64, _>(|i| {
                let facing = i / 16;
                let rotation = [0, 90, 180, 270][facing];
                let powered = i & 1 != 0;
                let open = i & 2 != 0;
                let upper = i & 4 != 0;
                let extra = i & 8 != 0;
                if trapdoor {
                    let half = if upper { "top" } else { "bottom" };
                    let suffix = if open { "open" } else { half };
                    let flip = open && upper;
                    let selectors =
                        VanillaTrapdoorSelectors::for_state(facing, upper, open, powered, extra);
                    (
                        selectors.properties,
                        selectors.oak_physical,
                        format!("quark:block/{name}_{suffix}"),
                        if flip { 180 } else { 0 },
                        (rotation + if flip { 180 } else { 0 }) % 360,
                    )
                } else {
                    let model_half = if upper { "top" } else { "bottom" };
                    let hinge = if extra { "right" } else { "left" };
                    let opening = if open { "_open" } else { "" };
                    let swing = if !open {
                        0
                    } else if extra {
                        270
                    } else {
                        90
                    };
                    let selectors =
                        VanillaDoorSelectors::for_state(facing, upper, extra, open, powered);
                    (
                        selectors.properties,
                        selectors.oak_physical,
                        format!("quark:block/{name}_{model_half}_{hinge}{opening}"),
                        0,
                        (rotation + 270 + swing) % 360,
                    )
                }
            });
            let states = std::array::from_fn::<_, 64, _>(|i| {
                let (properties, physical, model, x, y) = &selectors[i];
                State {
                    properties,
                    physical,
                    model,
                    rotating_model: "",
                    x: *x,
                    y: *y,
                    orientation: IDENTITY,
                    shape: &[],
                }
            });
            content.add_block(
                reg,
                &Block {
                    id: &id,
                    display_name: &format!("{display} {label}"),
                    entity: "",
                    item_model: &format!("quark:item/{name}"),
                    states: &states,
                },
                None,
            )?;
            content.set_block_entityless(reg, &id)?;
            content.set_block_material(
                reg,
                &id,
                &BlockMaterial {
                    template: &template,
                    hardness: None,
                    map_color: Some(color),
                },
            )?;
            physics.set(reg, &id, 3.0, 3.0, false, &template)?;
            fire.set(reg, &id, 0, 0, true, false)?;
            vertical_planks::wood_fuel(reg, &id, if trapdoor { 300 } else { 200 })?;
        }
    }
    Ok(())
}

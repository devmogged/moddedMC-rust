//! Refined Storage v3.2.1 block families and their released placement states.

use crate::{blocks, network::Role};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Block, BlockMaterial, CollisionBox, Content, Placement, State, WorldExtension},
    items::{self, BlockItemDefaults},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Relay,
    Manager,
    Portable,
}

impl Family {
    const fn allows_sneak_use(self) -> bool {
        matches!(self, Self::Manager | Self::Relay)
    }
}

struct Definition {
    id: &'static str,
    name: &'static str,
    model: &'static str,
    family: Family,
}

const BLOCKS: &[Definition] = &[
    Definition {
        id: "refinedstorage:autocrafter_manager",
        name: "Autocrafter Manager",
        model: "minecraft:block/light_blue_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:black_autocrafter_manager",
        name: "Black Autocrafter Manager",
        model: "minecraft:block/black_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:black_relay",
        name: "Black Relay",
        model: "minecraft:block/black_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:blue_autocrafter_manager",
        name: "Blue Autocrafter Manager",
        model: "minecraft:block/blue_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:blue_relay",
        name: "Blue Relay",
        model: "minecraft:block/blue_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:brown_autocrafter_manager",
        name: "Brown Autocrafter Manager",
        model: "minecraft:block/brown_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:brown_relay",
        name: "Brown Relay",
        model: "minecraft:block/brown_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:creative_portable_grid",
        name: "Creative Portable Grid",
        model: "minecraft:block/iron_block",
        family: Family::Portable,
    },
    Definition {
        id: "refinedstorage:cyan_autocrafter_manager",
        name: "Cyan Autocrafter Manager",
        model: "minecraft:block/cyan_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:cyan_relay",
        name: "Cyan Relay",
        model: "minecraft:block/cyan_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:gray_autocrafter_manager",
        name: "Gray Autocrafter Manager",
        model: "minecraft:block/gray_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:gray_relay",
        name: "Gray Relay",
        model: "minecraft:block/gray_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:green_autocrafter_manager",
        name: "Green Autocrafter Manager",
        model: "minecraft:block/green_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:green_relay",
        name: "Green Relay",
        model: "minecraft:block/green_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:light_gray_autocrafter_manager",
        name: "Light Gray Autocrafter Manager",
        model: "minecraft:block/light_gray_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:light_gray_relay",
        name: "Light Gray Relay",
        model: "minecraft:block/light_gray_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:lime_autocrafter_manager",
        name: "Lime Autocrafter Manager",
        model: "minecraft:block/lime_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:lime_relay",
        name: "Lime Relay",
        model: "minecraft:block/lime_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:magenta_autocrafter_manager",
        name: "Magenta Autocrafter Manager",
        model: "minecraft:block/magenta_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:magenta_relay",
        name: "Magenta Relay",
        model: "minecraft:block/magenta_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:orange_autocrafter_manager",
        name: "Orange Autocrafter Manager",
        model: "minecraft:block/orange_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:orange_relay",
        name: "Orange Relay",
        model: "minecraft:block/orange_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:pink_autocrafter_manager",
        name: "Pink Autocrafter Manager",
        model: "minecraft:block/pink_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:pink_relay",
        name: "Pink Relay",
        model: "minecraft:block/pink_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:portable_grid",
        name: "Portable Grid",
        model: "minecraft:block/iron_block",
        family: Family::Portable,
    },
    Definition {
        id: "refinedstorage:purple_autocrafter_manager",
        name: "Purple Autocrafter Manager",
        model: "minecraft:block/purple_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:purple_relay",
        name: "Purple Relay",
        model: "minecraft:block/purple_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:red_autocrafter_manager",
        name: "Red Autocrafter Manager",
        model: "minecraft:block/red_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:red_relay",
        name: "Red Relay",
        model: "minecraft:block/red_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:relay",
        name: "Relay",
        model: "minecraft:block/light_blue_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:white_autocrafter_manager",
        name: "White Autocrafter Manager",
        model: "minecraft:block/white_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:white_relay",
        name: "White Relay",
        model: "minecraft:block/white_concrete",
        family: Family::Relay,
    },
    Definition {
        id: "refinedstorage:yellow_autocrafter_manager",
        name: "Yellow Autocrafter Manager",
        model: "minecraft:block/yellow_concrete",
        family: Family::Manager,
    },
    Definition {
        id: "refinedstorage:yellow_relay",
        name: "Yellow Relay",
        model: "minecraft:block/yellow_concrete",
        family: Family::Relay,
    },
];

#[cfg(test)]
const _: () =
    assert!(crate::release_block_strengths::STONE_HARDNESS.to_bits() == 2.0_f32.to_bits());

const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const HORIZONTAL: [&str; 4] = ["north", "east", "south", "west"];
const UP: [&str; 4] = ["up_north", "up_east", "up_south", "up_west"];
const DOWN: [&str; 4] = ["down_north", "down_east", "down_south", "down_west"];

pub(crate) fn require(content: Content) -> Result<BlockItemDefaults, InterfaceUnavailable> {
    content.require_extension(WorldExtension::DescribeState)?;
    content.require_state_shapes()?;
    items::require_block_defaults()
}

fn definition(content: Content, state: u32) -> Option<&'static Definition> {
    let selector = content.describe_state(state)?;
    let (id, _) = selector.split_once('[')?;
    BLOCKS.iter().find(|def| def.id == id)
}

pub(crate) const MANAGER: &str = "refinedstorage:autocrafter_manager";

/// The separate release-catalog network families share exactly one native
/// source block-entity type per registered family, not per color.
pub(crate) fn configuration_family(id: &str) -> Option<&'static str> {
    match BLOCKS.iter().find(|definition| definition.id == id)?.family {
        Family::Relay => Some("refinedstorage:relay"),
        Family::Manager => Some(MANAGER),
        Family::Portable => None,
    }
}

pub(crate) fn network_states(
    content: Content,
) -> impl Iterator<Item = (u32, blocks::Definition, u8, bool)> {
    BLOCKS
        .iter()
        .filter(|def| matches!(def.family, Family::Manager | Family::Relay))
        .flat_map(move |def| {
            let directions: &[&str] = if def.family == Family::Relay {
                &FACES
            } else {
                const ORIENTED: &[&str] = &[
                    HORIZONTAL[0],
                    HORIZONTAL[1],
                    HORIZONTAL[2],
                    HORIZONTAL[3],
                    UP[0],
                    UP[1],
                    UP[2],
                    UP[3],
                    DOWN[0],
                    DOWN[1],
                    DOWN[2],
                    DOWN[3],
                ];
                ORIENTED
            };
            directions.iter().copied().flat_map(move |direction| {
                [false, true].into_iter().filter_map(move |active| {
                    let state = content.state(&format!(
                        "{}[active={active},direction={direction}]",
                        def.id
                    ))?;
                    let facing = direction
                        .split_once('_')
                        .map_or(direction, |(face, _)| face);
                    let face = ["down", "up", "north", "south", "west", "east"]
                        .iter()
                        .position(|&name| name == facing)?;
                    Some((
                        state,
                        blocks::Definition::new(
                            def.id,
                            def.name,
                            if def.family == Family::Relay {
                                Role::Relay
                            } else {
                                Role::AutocrafterManager
                            },
                            def.model,
                        ),
                        face as u8,
                        active,
                    ))
                })
            })
        })
}

pub(crate) fn manager_color(color: &str) -> Option<&'static str> {
    BLOCKS
        .iter()
        .find(|def| {
            def.family == Family::Manager
                && if def.id == MANAGER {
                    color == "light_blue"
                } else {
                    def.id
                        .strip_prefix("refinedstorage:")
                        .and_then(|id| id.strip_suffix("_autocrafter_manager"))
                        == Some(color)
                }
        })
        .map(|def| def.id)
}

pub(crate) fn relay_color(color: &str) -> Option<&'static str> {
    BLOCKS
        .iter()
        .find(|def| {
            def.family == Family::Relay
                && if def.id == "refinedstorage:relay" {
                    color == "light_blue"
                } else {
                    def.id
                        .strip_prefix("refinedstorage:")
                        .and_then(|id| id.strip_suffix("_relay"))
                        == Some(color)
                }
        })
        .map(|def| def.id)
}

/// Only rotate a released oriented manager, not a Relay, generic shared carrier or legacy guess.
pub(crate) fn rotated_manager(content: Content, current: u32) -> Option<u32> {
    let def = definition(content, current)?;
    if def.family != Family::Manager {
        return None;
    }
    let descriptor = content.describe_state(current)?;
    let (base, dir) = descriptor.strip_suffix(']')?.rsplit_once(",direction=")?;
    let dir = crate::release_placement::oriented_machine_next(dir)?;
    content.state(&format!("{base},direction={dir}]"))
}

pub(crate) fn active_state(content: Content, current: u32, active: bool) -> Option<u32> {
    let descriptor = content.describe_state(current)?;
    let (id, direction) = descriptor.split_once('[')?;
    let (_, direction) = direction.split_once(",direction=")?;
    content.state(&format!("{id}[active={active},direction={direction}"))
}

pub(crate) fn portable_id(content: Content, state: u32) -> Option<&'static str> {
    static STATES: std::sync::OnceLock<Vec<(u32, &'static str)>> = std::sync::OnceLock::new();
    STATES
        .get_or_init(|| {
            BLOCKS
                .iter()
                .filter(|def| def.family == Family::Portable)
                .flat_map(|def| {
                    HORIZONTAL
                        .into_iter()
                        .chain(UP)
                        .chain(DOWN)
                        .flat_map(move |direction| {
                            [false, true].into_iter().filter_map(move |active| {
                                let state = content.state(&format!(
                                    "{}[active={active},direction={direction}]",
                                    def.id
                                ))?;
                                Some((state, def.id))
                            })
                        })
                })
                .collect()
        })
        .iter()
        .find(|(candidate, _)| *candidate == state)
        .map(|(_, id)| *id)
}

pub(crate) fn contains_state(content: Content, state: u32) -> bool {
    definition(content, state).is_some()
}

pub(crate) fn placed(content: Content, ctx: &Placement<'_>) -> Option<u32> {
    let def = definition(content, ctx.state)?;
    let direction = if def.family == Family::Relay {
        *FACES.get(usize::from(ctx.face))?
    } else {
        oriented_direction(ctx.yaw, ctx.pitch)?
    };
    content.state(&format!("{}[active=false,direction={direction}]", def.id))
}

fn oriented_direction(yaw: f32, pitch: f32) -> Option<&'static str> {
    Some(
        crate::release_placement::ORIENTED_MACHINE
            .project(yaw, pitch)?
            .oriented_name(),
    )
}

pub(crate) fn register(
    content: Content,
    item_defaults: BlockItemDefaults,
    registry: &mut Registry<'_>,
    place: moddedmc_api::content::Place,
) -> Result<(), RegistrationError> {
    let portable_defaults = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper",
        "components": {"minecraft:max_stack_size": 1}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;

    for def in BLOCKS {
        let directions: Vec<_> = if def.family == Family::Relay {
            ["north", "down", "up", "south", "west", "east"].to_vec()
        } else {
            HORIZONTAL.into_iter().chain(UP).chain(DOWN).collect()
        };
        let variants: Vec<_> = directions
            .into_iter()
            .flat_map(|direction| {
                [false, true].map(|active| {
                    let facing = direction
                        .split_once('_')
                        .map_or(direction, |(face, _)| face);
                    (
                        direction,
                        format!("active={active},direction={direction}"),
                        format!("minecraft:barrel[facing={facing},open=false]"),
                    )
                })
            })
            .collect();
        let states: Vec<_> = variants
            .iter()
            .map(|(_, properties, physical)| State {
                properties,
                physical,
                model: def.model,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: def.id,
                display_name: def.name,
                entity: def.id,
                item_model: def.model,
                states: &states,
            },
            Some(place),
        )?;
        content.set_block_material(
            registry,
            def.id,
            &BlockMaterial {
                template: "minecraft:infested_stone",
                hardness: Some(crate::release_block_strengths::STONE_HARDNESS),
                map_color: None,
            },
        )?;
        if def.family.allows_sneak_use() {
            content.allow_sneak_use(registry, def.id)?;
        }
        if def.family == Family::Portable {
            item_defaults.set(registry, def.id, &portable_defaults)?;
            for (direction, properties, _) in variants {
                let shape = [portable_grid_shape(direction)];
                content.set_state_shapes(
                    registry,
                    &format!("{}[{properties}]", def.id),
                    &shape,
                    &shape,
                    None,
                )?;
            }
        }
    }
    Ok(())
}

fn portable_grid_shape(direction: &str) -> CollisionBox {
    use crate::release_block_shapes as geometry;
    match direction.split_once('_').map(|(_, horizontal)| horizontal) {
        Some("north") => geometry::PORTABLE_GRID_NORTH,
        Some("south") => geometry::PORTABLE_GRID_SOUTH,
        Some("west") => geometry::PORTABLE_GRID_WEST,
        Some("east") => geometry::PORTABLE_GRID_EAST,
        _ => geometry::PORTABLE_GRID_HORIZONTAL,
    }
}

#[cfg(test)]
mod released_geometry_tests {
    use super::*;

    #[test]
    fn portable_grid_retains_existing_double_geometry_for_every_orientation() {
        const DEPTH: f64 = 13.2 / 16.0;
        for direction in HORIZONTAL.into_iter().chain(UP).chain(DOWN) {
            let mut expected = CollisionBox {
                min: [0.0; 3],
                max: [1.0; 3],
            };
            match direction.split_once('_').map(|(_, horizontal)| horizontal) {
                Some("north") => expected.min[2] = 1.0 - DEPTH,
                Some("south") => expected.max[2] = DEPTH,
                Some("west") => expected.min[0] = 1.0 - DEPTH,
                Some("east") => expected.max[0] = DEPTH,
                _ => expected.max[1] = DEPTH,
            }
            let actual = portable_grid_shape(direction);
            assert_eq!(actual.min.map(f64::to_bits), expected.min.map(f64::to_bits));
            assert_eq!(actual.max.map(f64::to_bits), expected.max.map(f64::to_bits));
        }
    }
}

#[cfg(test)]
mod configuration_family_tests {
    use super::*;

    #[test]
    fn sneak_use_registers_every_relay_and_manager_but_not_portable_grid() {
        let mut admitted = 0;
        let mut portables = 0;
        for definition in BLOCKS {
            if definition.family.allows_sneak_use() {
                assert!(configuration_family(definition.id).is_some());
                admitted += 1;
            } else {
                assert!(definition.family == Family::Portable);
                assert!(configuration_family(definition.id).is_none());
                portables += 1;
            }
        }
        assert_eq!((admitted, portables), (32, 2));
    }

    #[test]
    fn configuration_families_use_exact_release_catalog_ids() {
        let mut manager_count = 0;
        let mut relay_count = 0;
        for definition in BLOCKS {
            let expected = match definition.family {
                Family::Manager => {
                    manager_count += 1;
                    Some(MANAGER)
                }
                Family::Relay => {
                    relay_count += 1;
                    Some("refinedstorage:relay")
                }
                Family::Portable => None,
            };
            assert_eq!(
                configuration_family(definition.id),
                expected,
                "{}",
                definition.id
            );
        }
        assert_eq!((manager_count, relay_count), (16, 16));
        assert_eq!(configuration_family("refinedstorage:fake_relay"), None);
        assert_eq!(configuration_family("other:blue_relay"), None);
    }
}

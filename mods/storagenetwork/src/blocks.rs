//! Content ids follow the 1.13.2 Java registry, including the historical German `kabel` ids.
//! Vanilla block entities carry the original MIT-licensed presentation assets.

use crate::topology::{Node, Role};
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, Placement, State},
};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug)]
pub struct Definition {
    pub id: &'static str,
    pub label: &'static str,
    pub role: Role,
    pub model: &'static str,
}

const fn single_owner([id]: [&'static str; 1]) -> &'static str {
    id
}

pub const BLOCKS: &[Definition] = &[
    Definition {
        id: crate::release_machine_owners::MASTER[0],
        label: "Storage Network Root",
        role: Role::Root,
        model: "storagenetwork:block/master",
    },
    Definition {
        id: single_owner(crate::release_machine_owners::KABEL),
        label: "Network Cable",
        role: Role::Cable,
        model: "minecraft:block/iron_block",
    },
    Definition {
        id: crate::release_machine_owners::STORAGE_KABEL[0],
        label: "Link Cable",
        role: Role::Link,
        model: "minecraft:block/copper_block",
    },
    Definition {
        id: crate::release_machine_owners::FILTER_KABEL[0],
        label: "Filtered Link Cable",
        role: Role::Link,
        model: "minecraft:block/redstone_block",
    },
    Definition {
        id: crate::release_machine_owners::IMPORT_KABEL[0],
        label: "Import Cable",
        role: Role::Import,
        model: "minecraft:block/hopper",
    },
    Definition {
        id: crate::release_machine_owners::IMPORT_FILTER_KABEL[0],
        label: "Filtered Import Cable",
        role: Role::Import,
        model: "minecraft:block/hopper",
    },
    Definition {
        id: crate::release_machine_owners::EXPORT_KABEL[0],
        label: "Export Cable",
        role: Role::Export,
        model: "minecraft:block/hopper",
    },
    Definition {
        id: crate::release_machine_owners::PROCESS_KABEL[0],
        label: "Processing Cable",
        role: Role::Process,
        model: "minecraft:block/redstone_lamp",
    },
    Definition {
        id: single_owner(crate::release_machine_owners::REQUEST),
        label: "Storage Request Table",
        role: Role::Request,
        model: "storagenetwork:block/request",
    },
    Definition {
        id: single_owner(crate::release_machine_owners::REQUEST_EXPANDED),
        label: "Expanded Request Table",
        role: Role::Request,
        model: "storagenetwork:block/request_expanded",
    },
    Definition {
        id: single_owner(crate::release_machine_owners::INVENTORY),
        label: "Storage Inventory",
        role: Role::Request,
        model: "storagenetwork:block/inventory",
    },
    Definition {
        id: crate::release_machine_owners::COLLECTOR[0],
        label: "Network Collection Interface",
        role: Role::Collector,
        model: "storagenetwork:block/collector",
    },
    Definition {
        id: single_owner(crate::release_machine_owners::DRAWER),
        label: "Network Drawer",
        role: Role::Cable,
        model: "storagenetwork:block/drawer",
    },
    Definition {
        id: "storagenetwork:exchange",
        label: "Network Exchange Interface",
        role: Role::Cable,
        model: "storagenetwork:block/exchange",
    },
    Definition {
        id: crate::cradle::ID,
        label: "Network Storage Cradle",
        role: Role::Cradle,
        model: "storagenetwork:block/cradle",
    },
    Definition {
        id: crate::receiver::ID,
        label: "Network Receiver",
        role: Role::Receiver,
        model: "storagenetwork:block/receiver",
    },
];

pub const FACING: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

/// Cable placement uses live neighbor connections. Full blocks retain their facing.
pub(crate) fn placed(ctx: Placement<'_>) -> Option<u32> {
    let runtime = crate::RUNTIME.get()?;
    // The SDK registers one placement callback per native mod, so dispatch
    // cable placement here rather than registering a second function pointer.
    if crate::cable::kind(runtime.content, ctx.state).is_some() {
        return crate::cable::place(ctx);
    }
    let def = kind(runtime.content, ctx.state)?.0;
    let face = if def.id == crate::drawer_carry::ID {
        drawer_facing(ctx.yaw)?
    } else {
        FACING.get(usize::from(ctx.face))?
    };
    runtime.content.state(&format!("{}[facing={face}]", def.id))
}

fn drawer_facing(yaw: f32) -> Option<&'static str> {
    // Java's horizontal player direction, flipped so the Drawer faces its placer.
    yaw.is_finite().then(|| {
        let quadrant = (yaw.rem_euclid(360.) / 90. + 0.5).floor() as usize % 4;
        ["north", "east", "south", "west"][quadrant]
    })
}

fn non_cable_hardness(role: Role) -> f32 {
    match role {
        Role::Cradle => crate::release_block_strengths::CRADLE_HARDNESS,
        Role::Receiver => crate::release_block_strengths::RECEIVER_HARDNESS,
        _ => 1.5,
    }
}

/// Exact released ordinary machine strength, selected by block identity rather
/// than shared topology roles (the Drawer and Exchange both use Cable).
fn released_machine_strength(id: &str) -> Option<(f32, f32)> {
    use crate::release_block_strengths as release;
    match id {
        "storagenetwork:master" => Some((release::ROOT_HARDNESS, release::ROOT_RESISTANCE)),
        "storagenetwork:request" => Some((release::REQUEST_HARDNESS, release::REQUEST_RESISTANCE)),
        // Both released Identifier constructors forward unchanged to
        // EntityBlockConnectable(Identifier), which builds strength(0.5F)
        // and forwards the same Properties through its own overload. Keep
        // this independently reviewed inherited value explicit until the
        // literal-strength reader supports same-class forwarding.
        "storagenetwork:inventory" | "storagenetwork:request_expanded" => Some((0.5, 0.5)),
        "storagenetwork:collector" => {
            Some((release::COLLECTOR_HARDNESS, release::COLLECTOR_RESISTANCE))
        }
        "storagenetwork:exchange" => {
            Some((release::EXCHANGE_HARDNESS, release::EXCHANGE_RESISTANCE))
        }
        "storagenetwork:drawer" => Some((release::DRAWER_HARDNESS, release::DRAWER_RESISTANCE)),
        _ => None,
    }
}

pub fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for block in BLOCKS {
        if crate::cable::texture_kind(block.id).is_some() {
            crate::cable::register(content, registry, *block)?;
            continue;
        }
        let properties: Vec<_> = FACING
            .iter()
            .map(|facing| format!("facing={facing}"))
            .collect();
        let physical: Vec<_> = FACING
            .iter()
            .map(|facing| format!("minecraft:barrel[facing={facing},open=false]"))
            .collect();
        let states: Vec<_> = properties
            .iter()
            .zip(&physical)
            .enumerate()
            .map(|(facing, (properties, physical))| State {
                properties,
                physical,
                model: block.model,
                rotating_model: "",
                x: 0,
                // Released Drawer blockstates supply yaw for its four cardinal faces.
                // Keep the old vertical state IDs for saves, with the north fallback.
                y: if block.id == crate::drawer_carry::ID {
                    [0, 0, 0, 180, 270, 90][facing]
                } else {
                    0
                },
                orientation: [0., 0., 0., 1.],
                shape: &[],
            })
            .collect();
        // `State` borrows its strings. Keep the strings owning these borrows alive for add_block.
        let item_model = format!(
            "storagenetwork:item/{}",
            block.id.strip_prefix("storagenetwork:").unwrap()
        );
        content.add_block(
            registry,
            &Block {
                id: block.id,
                display_name: block.label,
                entity: block.id,
                item_model: &item_model,
                states: &states,
            },
            Some(placed),
        )?;
        let stone = matches!(block.role, Role::Cradle | Role::Receiver);
        let strength = released_machine_strength(block.id);
        content.set_block_material(
            registry,
            block.id,
            &BlockMaterial {
                template: if stone {
                    "minecraft:stone"
                } else {
                    "minecraft:barrel"
                },
                hardness: Some(
                    strength.map_or(non_cable_hardness(block.role), |(hardness, _)| hardness),
                ),
                map_color: None,
            },
        )?;
        if let Some((hardness, resistance)) = strength {
            // Fresh released Properties use stone sound but never request a
            // correct tool for drops. Retain the existing carrier, loot,
            // material map color and every other registration policy.
            physics.set(
                registry,
                block.id,
                hardness,
                resistance,
                false,
                "minecraft:stone",
            )?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Mapping {
    state: u32,
    def: Definition,
    face: u8,
}
static STATES: OnceLock<Vec<Mapping>> = OnceLock::new();

pub fn kind(content: Content, state: u32) -> Option<(Definition, u8)> {
    if let Some(cable) = crate::cable::kind(content, state) {
        return Some(cable);
    }
    let mappings = STATES.get_or_init(|| {
        BLOCKS
            .iter()
            .filter(|block| crate::cable::texture_kind(block.id).is_none())
            .flat_map(|block| {
                FACING.iter().enumerate().filter_map(move |(face, name)| {
                    let state = content.state(&format!("{}[facing={name}]", block.id))?;
                    Some(Mapping {
                        state,
                        def: *block,
                        face: face as u8,
                    })
                })
            })
            .collect()
    });
    mappings
        .iter()
        .find(|mapping| mapping.state == state)
        .map(|mapping| (mapping.def, mapping.face))
}

pub fn node(content: Content, state: u32) -> Option<Node> {
    kind(content, state).map(|(def, face)| Node {
        role: def.role,
        face,
    })
}

pub fn is_request(content: Content, state: u32) -> bool {
    kind(content, state).is_some_and(|(def, _)| def.role == Role::Request)
}

#[test]
fn released_remaining_tile_ids_preserve_the_native_definition_order() {
    for (index, id, role) in [
        (1, "storagenetwork:kabel", Role::Cable),
        (8, "storagenetwork:request", Role::Request),
        (9, "storagenetwork:request_expanded", Role::Request),
        (10, "storagenetwork:inventory", Role::Request),
        (12, "storagenetwork:drawer", Role::Cable),
    ] {
        assert_eq!(BLOCKS[index].id, id);
        assert_eq!(BLOCKS[index].role, role);
    }
}

#[test]
fn released_cradle_and_receiver_strength_arguments_preserve_native_values() {
    for block in BLOCKS {
        let previous = if matches!(block.role, Role::Cradle | Role::Receiver) {
            0.5_f32
        } else {
            1.5_f32
        };
        assert_eq!(non_cable_hardness(block.role).to_bits(), previous.to_bits());
    }
}

#[test]
fn released_ordinary_strengths_select_exact_machine_ids() {
    let ordinary = (0.5_f32.to_bits(), 0.5_f32.to_bits());
    let drawer = (5.0_f32.to_bits(), 1200.0_f32.to_bits());
    let mut selected = 0;
    for block in BLOCKS {
        let expected = match block.id {
            "storagenetwork:master"
            | "storagenetwork:request"
            | "storagenetwork:inventory"
            | "storagenetwork:request_expanded"
            | "storagenetwork:collector"
            | "storagenetwork:exchange" => Some(ordinary),
            "storagenetwork:drawer" => Some(drawer),
            _ => None,
        };
        let actual = released_machine_strength(block.id)
            .map(|(hardness, resistance)| (hardness.to_bits(), resistance.to_bits()));
        assert_eq!(actual, expected);
        selected += usize::from(actual.is_some());
    }
    assert_eq!(selected, 7);
}

#[test]
fn drawer_placement_follows_horizontal_yaw_not_the_hit_face() {
    for (yaw, expected) in [
        (0., "north"),
        (44.99, "north"),
        (45., "east"),
        (90., "east"),
        (180., "south"),
        (-90., "west"),
        (360., "north"),
    ] {
        assert_eq!(drawer_facing(yaw), Some(expected));
    }
    assert_eq!(drawer_facing(f32::NAN), None);
}

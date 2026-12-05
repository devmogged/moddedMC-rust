//! Content ids follow the 1.13.2 Java registry, including the historical German `kabel` ids.
//! Vanilla block entities carry the original MIT-licensed presentation assets.

use crate::topology::{Node, Role};
use moddedmc_api::{
    RegistrationError, Registry,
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

pub const BLOCKS: &[Definition] = &[
    Definition {
        id: "storagenetwork:master",
        label: "Storage Network Root",
        role: Role::Root,
        model: "storagenetwork:block/master",
    },
    Definition {
        id: "storagenetwork:kabel",
        label: "Network Cable",
        role: Role::Cable,
        model: "minecraft:block/iron_block",
    },
    Definition {
        id: "storagenetwork:storage_kabel",
        label: "Link Cable",
        role: Role::Link,
        model: "minecraft:block/copper_block",
    },
    Definition {
        id: "storagenetwork:filter_kabel",
        label: "Filtered Link Cable",
        role: Role::Link,
        model: "minecraft:block/redstone_block",
    },
    Definition {
        id: "storagenetwork:import_kabel",
        label: "Import Cable",
        role: Role::Import,
        model: "minecraft:block/hopper",
    },
    Definition {
        id: "storagenetwork:import_filter_kabel",
        label: "Filtered Import Cable",
        role: Role::Import,
        model: "minecraft:block/hopper",
    },
    Definition {
        id: "storagenetwork:export_kabel",
        label: "Export Cable",
        role: Role::Export,
        model: "minecraft:block/hopper",
    },
    Definition {
        id: "storagenetwork:process_kabel",
        label: "Processing Cable",
        role: Role::Process,
        model: "minecraft:block/redstone_lamp",
    },
    Definition {
        id: "storagenetwork:request",
        label: "Storage Request Table",
        role: Role::Request,
        model: "storagenetwork:block/request",
    },
    Definition {
        id: "storagenetwork:request_expanded",
        label: "Expanded Request Table",
        role: Role::Request,
        model: "storagenetwork:block/request_expanded",
    },
    Definition {
        id: "storagenetwork:inventory",
        label: "Storage Inventory",
        role: Role::Request,
        model: "storagenetwork:block/inventory",
    },
    Definition {
        id: "storagenetwork:collector",
        label: "Network Collection Interface",
        role: Role::Collector,
        model: "storagenetwork:block/collector",
    },
    Definition {
        id: "storagenetwork:drawer",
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
        id: "storagenetwork:cradle",
        label: "Network Storage Cradle",
        role: Role::Cable,
        model: "storagenetwork:block/cradle",
    },
    Definition {
        id: "storagenetwork:receiver",
        label: "Network Receiver",
        role: Role::Cable,
        model: "storagenetwork:block/receiver",
    },
];

pub const FACING: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

/// Source uses oriented link/import/export cable blocks. Preserve player placement face
/// so the container capability is queried on the correct side (the opposite face).
pub(crate) fn placed(ctx: Placement<'_>) -> Option<u32> {
    let runtime = crate::RUNTIME.get()?;
    // The SDK registers one placement callback per native mod, so dispatch
    // cable placement here rather than registering a second function pointer.
    if crate::cable::is_cable(runtime.content, ctx.state) {
        return crate::cable::place(ctx);
    }
    let def = kind(runtime.content, ctx.state)?.0;
    // The Java TileCableWithFacing scans neighboring inventories in Direction.values()
    // order and caches the first capability side. Prefer that over click orientation.
    let face = if def.role.endpoint() {
        (0..6)
            .find(|face| {
                let Some(target) = crate::topology::neighbor(ctx.position, *face) else {
                    return false;
                };
                runtime
                    .containers
                    .at(ctx.world, target, *face ^ 1)
                    .is_some()
            })
            .unwrap_or(ctx.face)
    } else {
        ctx.face
    };
    runtime.content.state(&format!(
        "{}[facing={}]",
        def.id,
        FACING.get(usize::from(face))?
    ))
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for block in BLOCKS {
        if block.id == crate::cable::ID {
            crate::cable::register(content, registry)?;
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
            .map(|(properties, physical)| State {
                properties,
                physical,
                model: block.model,
                rotating_model: "",
                x: 0,
                y: 0,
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
        content.set_block_material(
            registry,
            block.id,
            &BlockMaterial {
                template: "minecraft:barrel",
                hardness: Some(1.5),
                map_color: None,
            },
        )?;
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
    if crate::cable::is_cable(content, state) {
        return BLOCKS
            .iter()
            .find(|block| block.id == crate::cable::ID)
            .map(|block| (*block, 0));
    }
    let mappings = STATES.get_or_init(|| {
        BLOCKS
            .iter()
            .filter(|block| block.id != crate::cable::ID)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    #[test]
    fn source_ids_are_unique_and_stable() {
        let ids: HashSet<_> = BLOCKS.iter().map(|block| block.id).collect();
        assert_eq!(ids.len(), BLOCKS.len());
        assert!(ids.contains("storagenetwork:kabel"));
        assert!(ids.contains("storagenetwork:storage_kabel"));
        assert!(ids.contains("storagenetwork:import_kabel"));
        assert!(ids.contains("storagenetwork:master"));
    }
}

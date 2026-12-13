//! Native 2.0.9 block IDs. Stock-client states use vanilla barrel carriers;
//! the generated pack supplies consistent built-in vanilla placeholder models.

use crate::network::{Node, Role};
use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, Placement, State},
    items::BlockItemDefaults,
};
use std::{collections::HashMap, sync::OnceLock};

#[derive(Clone, Copy)]
pub struct Definition {
    pub id: &'static str,
    pub label: &'static str,
    pub role: Role,
    pub model: &'static str,
    base: Option<&'static str>,
    channel: Option<&'static str>,
}

impl Definition {
    pub(crate) const fn new(
        id: &'static str,
        label: &'static str,
        role: Role,
        model: &'static str,
    ) -> Self {
        Self {
            id,
            label,
            role,
            model,
            base: None,
            channel: None,
        }
    }

    pub(crate) fn base(self) -> &'static str {
        if self.role == Role::AutocrafterManager {
            crate::release_catalog::MANAGER
        } else {
            self.base.unwrap_or(self.id)
        }
    }
}

pub(crate) fn definitions() -> impl Iterator<Item = Definition> {
    BLOCKS
        .iter()
        .copied()
        .chain(crate::colors::variants().filter_map(|variant| {
            let source = BLOCKS.iter().find(|def| def.id == variant.base)?;
            Some(Definition {
                id: variant.id,
                label: variant.name,
                model: variant.model,
                base: Some(variant.base),
                channel: variant.connection_color(),
                ..*source
            })
        }))
}
pub const BLOCKS: &[Definition] = &[
    Definition::new(
        "refinedstorage:controller",
        "Controller",
        Role::Controller,
        "minecraft:block/diamond_block",
    ),
    Definition::new(
        "refinedstorage:creative_controller",
        "Creative Controller",
        Role::Controller,
        "minecraft:block/netherite_block",
    ),
    Definition::new(
        "refinedstorage:cable",
        "Cable",
        Role::Cable,
        "minecraft:block/iron_block",
    ),
    Definition::new(
        "refinedstorage:disk_drive",
        "Disk Drive",
        Role::Drive,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:disk_interface",
        "Disk Interface",
        Role::DiskInterface,
        "minecraft:block/barrel",
    ),
    Definition::new(
        crate::interface::ID,
        "Interface",
        Role::Interface,
        "refinedstorage:block/interface/inactive",
    ),
    Definition::new(
        "refinedstorage:1k_storage_block",
        "1k Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:4k_storage_block",
        "4k Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:16k_storage_block",
        "16k Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:64k_storage_block",
        "64k Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:creative_storage_block",
        "Creative Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:64b_fluid_storage_block",
        "64B Fluid Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:256b_fluid_storage_block",
        "256B Fluid Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:1024b_fluid_storage_block",
        "1024B Fluid Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:4096b_fluid_storage_block",
        "4096B Fluid Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:creative_fluid_storage_block",
        "Creative Fluid Storage Block",
        Role::Storage,
        "minecraft:block/barrel",
    ),
    Definition::new(
        "refinedstorage:grid",
        "Grid",
        Role::Grid,
        "minecraft:block/lectern",
    ),
    Definition::new(
        "refinedstorage:crafting_grid",
        "Crafting Grid",
        Role::CraftingGrid,
        "minecraft:block/crafting_table",
    ),
    Definition::new(
        "refinedstorage:pattern_grid",
        "Pattern Grid",
        Role::PatternGrid,
        "minecraft:block/crafting_table",
    ),
    Definition::new(
        "refinedstorage:autocrafter",
        "Autocrafter",
        Role::Autocrafter,
        "minecraft:block/dispenser",
    ),
    Definition::new(
        "refinedstorage:external_storage",
        "External Storage",
        Role::External,
        "minecraft:block/hopper",
    ),
    Definition::new(
        "refinedstorage:importer",
        "Importer",
        Role::Importer,
        "minecraft:block/hopper",
    ),
    Definition::new(
        "refinedstorage:exporter",
        "Exporter",
        Role::Exporter,
        "minecraft:block/dropper",
    ),
    Definition::new(
        "refinedstorage:wireless_transmitter",
        "Wireless Transmitter",
        Role::Wireless,
        "minecraft:block/amethyst_block",
    ),
    Definition::new(
        "refinedstorage:autocrafting_monitor",
        "Autocrafting Monitor",
        Role::Monitor,
        "minecraft:block/observer",
    ),
    Definition::new(
        "refinedstorage:storage_monitor",
        "Storage Monitor",
        Role::StorageMonitor,
        "minecraft:block/observer",
    ),
    Definition::new(
        "refinedstorage:constructor",
        "Constructor",
        Role::Constructor,
        "minecraft:block/dropper",
    ),
    Definition::new(
        "refinedstorage:destructor",
        "Destructor",
        Role::Destructor,
        "minecraft:block/dispenser",
    ),
    Definition::new(
        "refinedstorage:detector",
        "Detector",
        Role::Detector,
        "minecraft:block/target",
    ),
    Definition::new(
        crate::security_manager::ID,
        "Security Manager",
        Role::SecurityManager,
        "minecraft:block/iron_block",
    ),
    Definition::new(
        crate::bridge::RECEIVER,
        "Network Receiver",
        Role::NetworkReceiver,
        "minecraft:block/emerald_block",
    ),
    Definition::new(
        crate::bridge::TRANSMITTER,
        "Network Transmitter",
        Role::NetworkTransmitter,
        "minecraft:block/lapis_block",
    ),
];
const FACING: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

/// Each state's properties, face and powered or active flag.
fn variants(def: &Definition) -> Vec<(String, u8, bool)> {
    if def.role == Role::Interface {
        return vec![
            ("active=false".into(), 0, false),
            ("active=true".into(), 0, true),
        ];
    }
    let detector = def.role == Role::Detector;
    let powered: &[bool] = if detector { &[false, true] } else { &[false] };
    let mut states: Vec<_> = FACING
        .iter()
        .zip(0u8..)
        .filter(|(_, face)| def.role != Role::SecurityManager || *face >= 2)
        .flat_map(|(name, face)| {
            powered.iter().map(move |&on| {
                let properties = if detector {
                    format!("facing={name},powered={on}")
                } else {
                    format!("facing={name}")
                };
                (properties, face, on)
            })
        })
        .collect();
    // Keep the exact old property maps registered for existing saved chunks.
    // The released Transmitter is not directional; its live states use only
    // the status property. Legacy placements normalize on their first tick.
    if def.role == Role::NetworkTransmitter {
        states.extend(
            crate::bridge::Status::ALL
                .iter()
                .map(|status| (format!("state={}", status.name()), 0, false)),
        );
    }
    if def.role == Role::Controller {
        states.extend(
            crate::energy::DisplayState::ALL
                .iter()
                .map(|status| (format!("energy_type={}", status.name()), 0, false)),
        );
    }
    states
}

/// The state of `def` facing `face`, including its powered or active flag.
pub fn state(content: Content, def: &Definition, face: u8, powered: bool) -> Option<u32> {
    if def.role == Role::NetworkTransmitter {
        return transmitter_state(content, crate::bridge::Status::Inactive);
    }
    if def.role == Role::Controller {
        return controller_state(content, def.id, crate::energy::DisplayState::Off);
    }
    if def.role == Role::AutocrafterManager {
        let direction = match face {
            0 => "down_north",
            1 => "up_north",
            _ => *FACING.get(face as usize)?,
        };
        return content.state(&format!(
            "{}[active={powered},direction={direction}]",
            def.id
        ));
    }
    if def.role == Role::Relay {
        let direction = *FACING.get(face as usize)?;
        return content.state(&format!(
            "{}[active={powered},direction={direction}]",
            def.id
        ));
    }
    let (properties, _, _) = variants(def)
        .into_iter()
        .find(|(_, at, on)| *at == face && *on == powered)?;
    content.state(&format!("{}[{properties}]", def.id))
}

pub fn transmitter_state(content: Content, status: crate::bridge::Status) -> Option<u32> {
    content.state(&format!(
        "{}[state={}]",
        crate::bridge::TRANSMITTER,
        status.name()
    ))
}

pub fn controller_state(
    content: Content,
    id: &str,
    status: crate::energy::DisplayState,
) -> Option<u32> {
    content.state(&format!("{id}[energy_type={}]", status.name()))
}

fn placed(ctx: Placement<'_>) -> Option<u32> {
    let runtime = crate::RUNTIME.get()?;
    let Some((def, _)) = kind(runtime.content, ctx.state) else {
        return crate::release_catalog::placed(runtime.content, &ctx);
    };
    if matches!(def.role, Role::AutocrafterManager | Role::Relay) {
        return crate::release_catalog::placed(runtime.content, &ctx);
    }
    let face = crate::network::placement_face(def.role, ctx.face, ctx.yaw, ctx.pitch)?;
    state(runtime.content, &def, face, false)
}

pub fn register(
    content: Content,
    item_defaults: BlockItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    // The casing is a decorative block. It must never bridge two networks.
    const CASING: &str = "refinedstorage:machine_casing";
    const MODEL: &str = "refinedstorage:block/machine_casing";
    content.add_block(
        registry,
        &Block {
            id: CASING,
            display_name: "Machine Casing",
            entity: "",
            item_model: MODEL,
            states: &[State {
                properties: "",
                physical: "minecraft:iron_block",
                model: MODEL,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            }],
        },
        None,
    )?;
    content.set_block_material(
        registry,
        CASING,
        &BlockMaterial {
            template: "minecraft:infested_stone",
            hardness: Some(2.0),
            map_color: None,
        },
    )?;
    for def in definitions() {
        let variants = variants(&def);
        // A target is a client-side signal source, so dust connects to a Detector.
        let physical: Vec<_> = variants
            .iter()
            .map(|(_, face, on)| {
                if def.role == Role::Detector {
                    format!("minecraft:target[power={}]", if *on { 15 } else { 0 })
                } else {
                    format!(
                        "minecraft:barrel[facing={},open=false]",
                        FACING[usize::from(*face)]
                    )
                }
            })
            .collect();
        let states: Vec<_> = variants
            .iter()
            .zip(physical.iter())
            .map(|((properties, _, _), physical)| State {
                properties,
                physical,
                model: if def.role == Role::Interface && properties == "active=true" {
                    "refinedstorage:block/interface/active"
                } else if def.base.is_some() {
                    def.model
                } else if def.role == Role::NetworkTransmitter {
                    match properties.as_str() {
                        "state=active" => "minecraft:block/emerald_block",
                        "state=error" => "minecraft:block/redstone_block",
                        _ => def.model,
                    }
                } else if def.role == Role::Controller {
                    match properties.as_str() {
                        "energy_type=off" => "minecraft:block/coal_block",
                        "energy_type=nearly_off" => "minecraft:block/redstone_block",
                        "energy_type=nearly_on" => "minecraft:block/gold_block",
                        _ => def.model,
                    }
                } else {
                    def.model
                },
                rotating_model: "",
                // Share one carrier per color across the device's logical facings.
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
                display_name: def.label,
                entity: def.id,
                // The vanilla barrel item definition points to the block model;
                // there is no baked `minecraft:item/barrel` model in Java 26.3.
                // Keep the existing placeholder until released item artwork is ported.
                item_model: if def.base.is_some() || def.role == Role::Interface {
                    def.model
                } else {
                    "minecraft:block/barrel"
                },
                states: &states,
            },
            Some(placed),
        )?;
        if crate::colors::has_palette(def.base()) {
            content.allow_sneak_use(registry, def.id)?;
        }
        content.set_block_material(
            registry,
            def.id,
            // Source BlockProperties: cable(0.35, glass sound) and stone(2.0, stone sound),
            // neither requiring a tool for drops.
            &if def.role == Role::Cable {
                BlockMaterial {
                    template: "minecraft:glass",
                    hardness: Some(0.35),
                    map_color: None,
                }
            } else {
                BlockMaterial {
                    template: "minecraft:infested_stone",
                    hardness: Some(2.0),
                    map_color: None,
                }
            },
        )?;
    }
    crate::release_catalog::register(content, item_defaults, registry, placed)
}

#[derive(Clone, Copy)]
struct Mapping {
    def: Definition,
    face: u8,
    powered: bool,
}
static STATES: OnceLock<HashMap<u32, Mapping>> = OnceLock::new();

/// Saved-image plans run without host callbacks. A live query/tick populates the mapping first.
pub(crate) fn is_interface(state: u32) -> bool {
    STATES
        .get()
        .and_then(|states| states.get(&state))
        .is_some_and(|m| m.def.role == Role::Interface)
}

fn mapping(content: Content, state: u32) -> Option<&'static Mapping> {
    let mappings = STATES.get_or_init(|| {
        definitions()
            .flat_map(|def| {
                variants(&def)
                    .into_iter()
                    .filter_map(move |(properties, face, powered)| {
                        let state = content.state(&format!("{}[{properties}]", def.id))?;
                        Some((state, Mapping { def, face, powered }))
                    })
            })
            .chain(
                crate::release_catalog::network_states(content)
                    .map(|(state, def, face, powered)| (state, Mapping { def, face, powered })),
            )
            .collect()
    });
    mappings.get(&state)
}

pub fn kind(content: Content, state: u32) -> Option<(Definition, u8)> {
    mapping(content, state).map(|mapping| (mapping.def, mapping.face))
}

/// Only nondirectional device display transitions may retain an open view.
/// The exact registered block ID must still match, not merely its role.
pub fn same_view_state(content: Content, before: u32, after: u32) -> bool {
    before == after
        || kind(content, before).zip(kind(content, after)).is_some_and(
            |((a, a_face), (b, b_face))| {
                a.id == b.id
                    && (matches!(
                        a.role,
                        Role::Controller | Role::NetworkTransmitter | Role::Interface
                    ) || matches!(a.role, Role::AutocrafterManager | Role::Relay)
                        && a_face == b_face)
            },
        )
}

/// Whether `state` is a powered Detector.
pub fn powered(content: Content, state: u32) -> bool {
    mapping(content, state).is_some_and(|mapping| mapping.powered)
}

pub fn node(content: Content, state: u32) -> Option<Node> {
    kind(content, state).map(|(def, face)| Node {
        role: def.role,
        face,
        relay_open: false,
        channel: def.channel,
    })
}

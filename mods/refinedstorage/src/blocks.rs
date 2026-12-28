//! Native device states, including the saved facing variants from earlier ports.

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
        crate::release_machine_owners::STORAGE_MONITOR[0],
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

pub(crate) fn oriented_grid(role: Role) -> bool {
    matches!(role, Role::Grid | Role::CraftingGrid | Role::PatternGrid)
}

fn grid_direction(properties: &str) -> Option<&str> {
    let (_, body) = properties.split_once('[')?;
    let body = body.strip_suffix(']')?;
    if let Some((_, d)) = body.rsplit_once(",direction=") {
        return Some(d);
    }
    // Older saved six-face states have no vertical roll to recover.
    match body.strip_prefix("facing=")? {
        "up" => Some("up_north"),
        "down" => Some("down_north"),
        d @ ("north" | "east" | "south" | "west") => Some(d),
        _ => None,
    }
}

pub(crate) fn grid_display_state(
    content: Content,
    def: &Definition,
    live: u32,
    active: bool,
    rotate: bool,
) -> Option<u32> {
    if !oriented_grid(def.role) {
        return None;
    }
    let mapped = mapping(content, live)?;
    if mapped.def.id != def.id {
        return None;
    }
    if !rotate && mapped.canonical_grid && mapped.powered == active {
        return Some(live);
    }
    let descriptor = content.describe_state(live)?;
    let (id, _) = descriptor.split_once('[')?;
    if id != def.id {
        return None;
    }
    let mut dir = grid_direction(&descriptor)?;
    if rotate {
        dir = crate::release_placement::oriented_machine_next(dir)?;
    }
    content.state(&format!("{id}[active={active},direction={dir}]"))
}

/// Each state's properties, face and powered or active flag.
fn variants(def: &Definition) -> Vec<(String, u8, bool)> {
    if def.role == Role::Interface {
        return crate::release_block_defaults::INTERFACE_NATIVE_VARIANTS
            .into_iter()
            .map(|([active], properties)| (properties.into(), 0, active))
            .collect();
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
    if oriented_grid(def.role) {
        states.extend(
            crate::release_models::GRID_NATIVE_POSE_ROWS
                .into_iter()
                .map(|(face, active, properties)| (properties.into(), face, active)),
        );
    }
    // Keep the exact old property maps registered for existing saved chunks.
    // The released Transmitter is not directional; its live states use only
    // the status property. Legacy placements normalize on their first tick.
    if def.role == Role::NetworkTransmitter {
        states.extend(
            crate::bridge::Status::ALL
                .iter()
                .map(|status| (status.property().to_owned(), 0, false)),
        );
    }
    if def.role == Role::Controller {
        states.extend(
            crate::energy::DisplayState::ALL
                .iter()
                .map(|status| (status.property().to_owned(), 0, false)),
        );
    }
    states
}

/// The state of `def` facing `face`, including its powered or active flag.
pub fn state(content: Content, def: &Definition, face: u8, powered: bool) -> Option<u32> {
    if def.role == Role::NetworkTransmitter {
        return transmitter_state(content, def.id, crate::bridge::Status::Inactive);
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

pub fn transmitter_state(content: Content, id: &str, status: crate::bridge::Status) -> Option<u32> {
    content.state(&format!("{id}[{}]", status.property()))
}

pub fn controller_state(
    content: Content,
    id: &str,
    status: crate::energy::DisplayState,
) -> Option<u32> {
    content.state(&format!("{id}[{}]", status.property()))
}

fn placed(ctx: Placement<'_>) -> Option<u32> {
    let runtime = crate::RUNTIME.get()?;
    let Some((def, _)) = kind(runtime.content, ctx.state) else {
        return crate::release_catalog::placed(runtime.content, &ctx);
    };
    if oriented_grid(def.role) {
        let d = crate::release_placement::ORIENTED_MACHINE
            .project(ctx.yaw, ctx.pitch)?
            .oriented_name();
        return runtime
            .content
            .state(&format!("{}[active=false,direction={d}]", def.id));
    }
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
            .map(|((properties, _, _), physical)| {
                let pose = if oriented_grid(def.role) && !properties.starts_with("facing=") {
                    Some(crate::release_models::pose(def.id, properties)?)
                } else {
                    None
                };
                Some(State {
                    properties,
                    physical,
                    model: if let Some((model, _, _)) = pose {
                        model
                    } else if def.role == Role::Interface && properties == "active=true" {
                        "refinedstorage:block/interface/active"
                    } else if matches!(def.role, Role::Controller | Role::NetworkTransmitter)
                        && !properties.starts_with("facing=")
                    {
                        crate::release_models::model(def.id, properties)?
                    } else {
                        // Preserve the legacy facing states until the first live refresh.
                        def.model
                    },
                    rotating_model: "",
                    x: pose.map_or(0, |(_, x, _)| x),
                    y: pose.map_or(0, |(_, _, y)| y),
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                })
            })
            .collect::<Option<_>>()
            .ok_or(RegistrationError::InvalidDefinition)?;
        content.add_block(
            registry,
            &Block {
                id: def.id,
                display_name: def.label,
                entity: def.id,
                item_model: match def.role {
                    Role::NetworkTransmitter => crate::release_models::model(
                        def.id,
                        crate::bridge::Status::Active.property(),
                    )
                    .ok_or(RegistrationError::InvalidDefinition)?,
                    // The fallback for a pack without the optional release artwork.
                    Role::Controller => crate::release_models::model(
                        def.id,
                        crate::energy::DisplayState::On.property(),
                    )
                    .ok_or(RegistrationError::InvalidDefinition)?,
                    Role::Interface => def.model,
                    _ if def.base.is_some() => def.model,
                    _ => "minecraft:block/barrel",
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
    canonical_grid: bool,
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
                        Some((
                            state,
                            Mapping {
                                def,
                                face,
                                powered,
                                canonical_grid: oriented_grid(def.role)
                                    && properties.starts_with("active="),
                            },
                        ))
                    })
            })
            .chain(crate::release_catalog::network_states(content).map(
                |(state, def, face, powered)| {
                    (
                        state,
                        Mapping {
                            def,
                            face,
                            powered,
                            canonical_grid: false,
                        },
                    )
                },
            ))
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
                if a.id == b.id && oriented_grid(a.role) {
                    return content
                        .describe_state(before)
                        .zip(content.describe_state(after))
                        .is_some_and(|(left, right)| {
                            grid_direction(&left)
                                .zip(grid_direction(&right))
                                .is_some_and(|(l, r)| l == r)
                        });
                }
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

#[cfg(test)]
mod grid_rotation_tests {
    use super::*;

    #[test]
    fn released_interface_default_keeps_existing_state_order() {
        let interface = definitions()
            .find(|def| def.role == Role::Interface)
            .unwrap();
        assert_eq!(
            variants(&interface),
            vec![
                ("active=false".into(), 0, false),
                ("active=true".into(), 0, true),
            ]
        );
    }

    #[test]
    fn generated_grid_pose_rows_preserve_native_registration_order() -> Result<(), &'static str> {
        let mut ids = 0;
        for def in definitions().filter(|def| oriented_grid(def.role)) {
            ids += 1;
            let mut old: Vec<_> = FACING
                .into_iter()
                .zip(0u8..)
                .map(|(name, face)| (format!("facing={name}"), face, false))
                .collect();
            for (horizontal, horizontal_face) in
                [("north", 2), ("east", 5), ("south", 3), ("west", 4)]
            {
                for (direction, face) in [
                    (horizontal.to_owned(), horizontal_face),
                    (format!("up_{horizontal}"), 1),
                    (format!("down_{horizontal}"), 0),
                ] {
                    for active in [false, true] {
                        old.push((
                            format!("active={active},direction={direction}"),
                            face,
                            active,
                        ));
                    }
                }
            }
            let current = variants(&def);
            assert_eq!(current, old);
            for ((selector, _, _), (old_selector, _, _)) in
                current.iter().skip(6).zip(old.iter().skip(6))
            {
                let actual =
                    crate::release_models::pose(def.id, selector).ok_or("generated pose")?;
                assert_eq!(
                    Some(actual),
                    crate::release_models::pose(def.id, old_selector)
                );
            }
        }
        assert_eq!(ids, 3 * 16);
        Ok(())
    }

    #[test]
    fn three_screen_families_keep_the_old_states_and_the_whole_released_roll_cycle() {
        let mut ids = 0;
        for def in definitions().filter(|def| oriented_grid(def.role)) {
            ids += 1;
            let states = variants(&def);
            assert_eq!(states.len(), 6 + 12 * 2);
            for face in FACING {
                assert!(
                    states
                        .iter()
                        .any(|(state, _, _)| state == &format!("facing={face}"))
                );
            }
            let mut direction = "north";
            let mut seen = std::collections::BTreeSet::new();
            for _ in 0..12 {
                assert!(seen.insert(direction), "short cycle for {}", def.id);
                for active in [false, true] {
                    let selector = format!("active={active},direction={direction}");
                    assert!(
                        states
                            .iter()
                            .any(|(key, _, lit)| key == &selector && *lit == active)
                    );
                    assert_eq!(
                        grid_direction(&format!("{}[{selector}]", def.id)),
                        Some(direction)
                    );
                    assert!(crate::release_models::pose(def.id, &selector).is_some());
                }
                direction = crate::release_placement::oriented_machine_next(direction).unwrap();
            }
            assert_eq!(direction, "north");
        }
        assert_eq!(ids, 3 * 16);
        assert_eq!(
            grid_direction("refinedstorage:grid[facing=up]"),
            Some("up_north")
        );
        assert_eq!(
            grid_direction("refinedstorage:grid[facing=west]"),
            Some("west")
        );
    }
}

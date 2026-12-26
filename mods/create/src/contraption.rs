//! Create 6.0.10's Contraption.searchMovedStructure and StructureTransform.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    hash::{BuildHasher, RandomState},
};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos,
    abi::{PISTON_REACTION_BLOCK, PISTON_REACTION_NORMAL},
    block_output::CellEdit,
    content::{self, BlockUpdate, Content, UNLOADED_STATE, World},
    effects::SOUND_BLOCKS,
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    AXES, BLOCK_DISPLAYS, BRASS_ENCASED_SHAFT, CONTENT, DIRECTIONS, DISPLAYS, EFFECTS,
    ENCASED_SHAFT, SHAFT, STACKS, TAGS, WorldLevel,
    belt::BELT,
    belt_inventory::{self, BeltInventory, Chain},
    belt_movement::can_transport_objects,
    chassis,
    collider::{Collider, Frame},
    decor,
    display_model::ModelDisplay,
    door_control::DoorControl,
    drill::{self, BlockBreakingMovementBehaviour},
    fluids::{
        blocks::{ENCASED_PIPE, GLASS_PIPE, PIPE, PUMP},
        fittings, mounted_tank, runtime, smart_pipe, tank_runtime, valve,
    },
    glue::{self, GlueBox, GlueScan},
    harvester,
    kinetics::{FACES, Kind, Kinetics, Part, face_axis, offset, packed, positive},
    motor_orientation, plough, saw, seat, sliding_door,
    sliding_door_visual::{DoorPose, DoorVisual},
    states, sticker, train_trapdoor,
    trains::{bogey, controls},
};

// The host caps the whole kinetic save at 64 KiB, including the controller fields.
pub const MAX_ASSEMBLY_DATA_BYTES: usize = (64 << 10) - 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BlockMovement {
    Air,
    Immovable,
    Unsupported(PaletteEntry),
    Movable(PaletteEntry),
}

#[derive(Default)]
pub struct BlockMovementChecks {
    states: HashMap<u32, BlockMovement>,
    names: HashMap<&'static str, u32>,
}

impl BlockMovementChecks {
    pub fn register_states(&mut self, content: Content) {
        // shortcut: states with unported movement rules must not be silently skipped.
        let simple = [
            "minecraft:stone",
            "minecraft:cobblestone",
            "minecraft:smooth_stone",
            "minecraft:andesite",
            "minecraft:granite",
            "minecraft:diorite",
            "minecraft:oak_planks",
            "minecraft:spruce_planks",
            "minecraft:glass",
            "minecraft:slime_block",
            "minecraft:honey_block",
            "minecraft:iron_block",
            "minecraft:redstone_block",
        ]
        .into_iter()
        .map(|name| (name, BlockMovement::Movable(PaletteEntry::parse(name))));
        let air = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .into_iter()
            .map(|name| (name, BlockMovement::Air));
        let immovable = [
            "minecraft:bedrock",
            "minecraft:barrier",
            "minecraft:obsidian",
            "minecraft:reinforced_deepslate",
        ]
        .into_iter()
        .map(|name| (name, BlockMovement::Immovable));
        for (name, kind) in simple.chain(air).chain(immovable) {
            if let Some(state) = content.state(name) {
                self.states.insert(state, kind);
                self.names.insert(name, state);
            }
        }
        if let Some(water) = content.state("minecraft:water") {
            self.names.insert("minecraft:water", water);
        }
    }

    pub fn scan(
        &self,
        world: World<'_>,
        bearing: Pos,
        facing: u8,
        kinetics: &Kinetics,
    ) -> Option<Contraption> {
        self.scan_ignoring(world, bearing, facing, kinetics, &HashSet::new())
    }

    pub fn scan_ignoring(
        &self,
        world: World<'_>,
        bearing: Pos,
        facing: u8,
        kinetics: &Kinetics,
        ignored: &HashSet<Pos>,
    ) -> Option<Contraption> {
        self.scan_excluding(world, bearing, facing, kinetics, |pos| {
            ignored.contains(&pos)
        })
    }

    pub(crate) fn scan_excluding(
        &self,
        world: World<'_>,
        bearing: Pos,
        facing: u8,
        kinetics: &Kinetics,
        mut fixed_anchor: impl FnMut(Pos) -> bool,
    ) -> Option<Contraption> {
        let mut contraption = Contraption::search_moved_structure(
            bearing,
            facing,
            Some(world),
            |pos| {
                if fixed_anchor(pos) {
                    Some(BlockMovement::Air)
                } else {
                    self.classify(world, pos)
                }
            },
            |pos, entry| self.attachments(world, pos, entry, None),
        )?;
        let anchor = contraption.anchor()?;
        // shortcut: rotating a diagonal around its run axis can leave disconnected parts.
        // Keep them intact until disassembly can reproduce Create's invalid-chain drops.
        if contraption.blocks.palette.iter().any(|entry| {
            entry.name == BELT
                && entry.state().and_then(|state| states()?.kind(state)).is_some_and(|kind| {
                    matches!(kind, Kind::Belt(belt) if belt.slope.diagonal() && face_axis(belt.facing) == face_axis(facing))
                })
        }) {
            return None;
        }
        contraption
            .blocks
            .capture_entities(world, anchor, kinetics)?;
        if let Some(sails) = TAGS.get()?.values("block", "create:windmill_sails") {
            contraption.sails = contraption
                .blocks
                .block_list
                .iter()
                .filter(|block| {
                    sails.contains(&contraption.blocks.palette[block.palette_index()].name)
                })
                .count() as i32;
        }
        Some(contraption)
    }

    pub(crate) fn classify(&self, world: World<'_>, pos: Pos) -> Option<BlockMovement> {
        let mut state = [UNLOADED_STATE];
        world.read(&[pos], &mut state);
        if let Some(known) = self.states.get(&state[0]) {
            return Some(known.clone());
        }
        let entry = PaletteEntry::parse(&CONTENT.get()?.describe_state(state[0])?);
        if entry.name == "minecraft:water" {
            return Some(BlockMovement::Air);
        }
        if matches!(
            entry.name.as_str(),
            "create:track"
                | "create:track_station"
                | "create:track_signal"
                | crate::large_water_wheel::ID
                | crate::large_water_wheel::STRUCTURE
        ) {
            return Some(BlockMovement::Immovable);
        }
        if chassis::is_chassis(&entry.name)
            || crate::addon_mounted_energy::registered(&entry.name)
            || crate::addon_contraption::registered(&entry.name)
            || crate::flywheel::moving_model(&entry.name).is_some()
            || crate::addon_mounted_energy::interface(&entry.name)
            || crate::portable_interface::is_interface(&entry.name)
            || tank_runtime::is_tank_id(&entry.name)
            || entry.name == crate::fluids::cei_lantern::ID
            || entry.name == crate::contraption_controls::ID
            || entry.name == crate::blaze_burner::ID
            || entry.name == crate::depot::ID
            || seat::is_seat(&entry.name)
            || bogey::is_bogey(&entry.name)
            || crate::sail::is_sail(&entry.name)
            || decor::is_copper_roof(&entry.name)
            || decor::is_palette_partial(&entry.name)
            || entry.brittle_attachment_face().is_some()
            || entry.is_vanilla_waterloggable_building_block()
            || entry.is_pane_or_bars()
            || train_trapdoor::is_trapdoor(&entry.name)
            || sliding_door::is_door(&entry.name)
            || entry.is_mounted_chest()
            || entry.name == crate::item_vault::ID
            || entry.name == crate::creative_crate::ID
            || crate::toolbox::blocks().any(|id| id == entry.name)
            || crate::encased_cogwheel::is_encased_cogwheel(&entry.name)
            || crate::chain_drive::is_chain_drive(&entry.name)
            || matches!(
                entry.name.as_str(),
                BELT | sticker::ID
                    | crate::sequenced_gearshift::ID
                    | crate::desk_bell::ID
                    | crate::elevator::CONTACT
                    | drill::ID
                    | saw::ID
                    | harvester::ID
                    | plough::ID
                    | controls::ID
                    | PIPE
                    | GLASS_PIPE
                    | ENCASED_PIPE
                    | PUMP
                    | valve::ID
            )
        {
            return Some(BlockMovement::Movable(entry));
        }
        let movable = matches!(
            entry.name.as_str(),
            SHAFT | ENCASED_SHAFT | BRASS_ENCASED_SHAFT
        ) || entry
            .name
            .strip_prefix("minecraft:")
            .is_some_and(|id| id.ends_with("_log") || id.ends_with("_wool") || entry.has_storage());
        let dry = entry
            .properties
            .get("waterlogged")
            .is_none_or(|value| value == "false");
        if movable && dry {
            return Some(BlockMovement::Movable(entry));
        }
        if entry.name.starts_with("minecraft:") {
            let properties = world.block_movement_properties(pos)?;
            if properties.piston_reaction == PISTON_REACTION_BLOCK
                || world.destroy_speed(pos)? < 0.0
                || TAGS.get().is_some_and(|tags| {
                    ["c:relocation_not_supported", "create:non_movable"]
                        .iter()
                        .any(|tag| tags.contains("block", tag, &entry.name))
                })
            {
                return Some(BlockMovement::Immovable);
            }
            // Both released Campfire actors own native cooking data. The
            // capture below admits their exact image rather than arbitrary BEs.
            if crate::mounted_campfires::is_campfire(&entry.name) {
                if crate::server_settings::movement_setting(
                    &entry.name,
                    crate::server_settings::contraptions(),
                ) == Some("UNMOVABLE")
                {
                    return Some(BlockMovement::Immovable);
                }
                if properties.has_block_entity && !properties.replaceable {
                    return Some(BlockMovement::Movable(entry));
                }
            }
            // Create's movement rules refuse only BLOCK for this registered
            // original full cube. Its vanilla DESTROY reaction is not NO_PICKUP:
            // it may travel on the cart while remaining impossible to wrench.
            let budding = entry.name == "minecraft:budding_amethyst";
            if budding
                && crate::server_settings::movement_setting(
                    &entry.name,
                    crate::server_settings::contraptions(),
                ) == Some("UNMOVABLE")
            {
                return Some(BlockMovement::Immovable);
            }
            if dry
                && (properties.piston_reaction == PISTON_REACTION_NORMAL
                    || (budding
                        && properties.piston_reaction
                            == moddedmc_api::abi::PISTON_REACTION_DESTROY))
                && !properties.replaceable
                && !properties.has_block_entity
                && matches!(
                    world.collision_shape(pos)?.as_slice(),
                    [shape] if Collider::from_shape(*shape) == Collider::BLOCK
                )
            {
                return Some(BlockMovement::Movable(entry));
            }
        }
        Some(BlockMovement::Unsupported(entry))
    }

    pub fn state(&self, name: &str) -> Option<u32> {
        self.names.get(name).copied()
    }

    pub fn is_air(&self, state: u32) -> bool {
        self.states.get(&state) == Some(&BlockMovement::Air)
    }

    pub fn collect_attached(
        &self,
        world: World<'_>,
        anchor: Pos,
        frontier: VecDeque<(Pos, PaletteEntry)>,
        visited: HashSet<Pos>,
        forced: Option<u8>,
    ) -> Option<(Blocks, HashMap<PaletteEntry, i32>)> {
        Blocks::collect_attached(
            anchor,
            Some(world),
            frontier,
            visited,
            |pos| self.classify(world, pos),
            |pos, entry| self.attachments(world, pos, entry, forced),
        )
    }

    fn attachments(
        &self,
        world: World<'_>,
        pos: Pos,
        entry: &PaletteEntry,
        forced: Option<u8>,
    ) -> Option<Vec<Pos>> {
        let mut attached = chassis::attachments(world, self, pos, entry, forced)?;
        attached.extend(sticker::attachment(entry, pos));
        attached.extend(entry.connected_chest(pos));
        if tank_runtime::is_tank_id(&entry.name) {
            attached.extend(mounted_tank::attachments(world, pos)?);
        }
        if entry.name == crate::item_vault::ID {
            attached.extend(crate::item_vault::mounted::attachments(world, pos)?);
        }
        if crate::addon_mounted_energy::registered(&entry.name) {
            attached.extend(crate::addon_mounted_energy::attachments(
                world,
                pos,
                &entry.name,
            )?);
        }
        if let Some(axis) = entry.bogey_axis() {
            attached.extend(
                FACES
                    .into_iter()
                    .enumerate()
                    .filter(|(face, _)| face_axis(*face as u8) == axis)
                    .map(|(_, step)| offset(pos, step)),
            );
        }
        if let Some(face) = harvester::attached_facing(entry) {
            attached.push(offset(pos, FACES[usize::from(face ^ 1)]));
        }
        if entry.name == BELT {
            // `Contraption.moveBelt` follows both ends even when only one pulley is attached.
            let Some(Kind::Belt(belt)) = states()?.kind(entry.state()?) else {
                return None;
            };
            for forward in [true, false] {
                let Some(next) = belt.next_segment(pos, forward) else {
                    continue;
                };
                let BlockMovement::Movable(next_entry) = self.classify(world, next)? else {
                    return None;
                };
                let Some(Kind::Belt(neighbor)) = states()?.kind(next_entry.state()?) else {
                    return None;
                };
                if neighbor.facing != belt.facing
                    || neighbor.next_segment(next, !forward) != Some(pos)
                {
                    return None;
                }
                attached.push(next);
            }
        }
        Some(attached)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Contraption {
    anchor: IntArray,
    pub blocks: Blocks,
    bounds_front: Vec<f64>,
    facing: u8,
    pub sails: i32,
}

#[derive(Clone, Copy)]
pub(crate) struct ActorMotion {
    pub at: [f64; 3],
    pub delta: [f64; 3],
}

impl ActorMotion {
    fn throw(self, world: World<'_>, tree: bool) -> [f64; 3] {
        if tree {
            return self.delta;
        }
        let factor = f64::from(world.random_float().unwrap_or(0.5) * 0.3);
        let [x, y, z] = self.delta;
        [x * factor, (y + 0.5) * factor, z * factor]
    }
}

pub(crate) struct ActorOutput {
    motion: ActorMotion,
    items: Vec<Vec<u8>>,
    tree: bool,
}

impl ActorOutput {
    pub(crate) fn moving(motion: ActorMotion, items: Vec<Vec<u8>>) -> Self {
        Self {
            motion,
            items,
            tree: false,
        }
    }

    /// The released Saw's tree callbacks always offer their drops to cargo,
    /// independently of the generic actor switch. Its leftovers originate at
    /// the logged cell, using local motion scaled by distance from the saw.
    pub(crate) fn cut_tree(
        pos: Pos,
        saw: [f64; 3],
        local_motion: [f64; 3],
        items: Vec<Vec<u8>>,
    ) -> Self {
        let at = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
        let distance = at
            .into_iter()
            .zip(saw)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt();
        let scale = f64::from(distance as f32 / 20.0);
        Self {
            motion: ActorMotion {
                at,
                delta: local_motion.map(|v| v * scale),
            },
            items,
            tree: true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Blocks {
    pub palette: Vec<PaletteEntry>,
    pub block_list: Vec<StructureBlockInfo>,
    #[serde(skip)]
    pub(crate) dock_actors: Option<Vec<usize>>,
    #[serde(skip)]
    pub(crate) movement_effects: Option<Vec<crate::addon_contraption::MovingBlock>>,
    #[serde(skip)]
    campfires: crate::mounted_campfires::Actors,
    #[serde(skip)]
    pub(crate) docks: HashMap<usize, crate::addon_mounted_energy::Dock>,
    #[serde(default, rename = "Superglue", skip_serializing_if = "Vec::is_empty")]
    superglue: Vec<GlueBox>,
    #[serde(skip)]
    glue_to_remove: Vec<i32>,
    #[serde(default, rename = "Actors", skip_serializing_if = "Vec::is_empty")]
    breakers: Vec<BlockBreakingMovementBehaviour>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bell_actors: Option<Vec<crate::mounted_bells::Actor>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) dispensing_actors: Vec<crate::mounted_dispensing::Actor>,
    #[serde(
        default,
        alias = "LinearContacts",
        skip_serializing_if = "crate::mounted_contacts::Actors::is_empty"
    )]
    moving_contacts: crate::mounted_contacts::Actors,
    #[serde(
        default,
        skip_serializing_if = "crate::contraption_controls::DisabledActors::is_empty"
    )]
    pub(crate) disabled_actors: crate::contraption_controls::DisabledActors,
}

/// The owned bytes behind one borrowed native cell comparison. Vanilla block
/// entities have no content incarnation; their complete NBT guards the handoff.
pub(crate) struct NativeCellEdit {
    position: Pos,
    state: u32,
    incarnation: u64,
    expected: Option<Vec<u8>>,
    replacement_state: u32,
    replacement: Option<Vec<u8>>,
}

impl NativeCellEdit {
    pub(crate) fn edit(&self) -> CellEdit<'_> {
        CellEdit {
            position: self.position,
            state: self.state,
            incarnation: self.incarnation,
            expected: self.expected.as_deref(),
            replacement_state: self.replacement_state,
            replacement: self.replacement.as_deref(),
        }
    }
}

impl Blocks {
    pub(crate) fn contains_campfire(&self) -> bool {
        self.block_list.iter().any(|block| {
            self.palette.get(block.palette_index()).is_some_and(|entry|
                crate::mounted_campfires::is_campfire(&entry.name))
        })
    }

    // Compare the body that the player actually selected, not stale cooking
    // data. A fresh serial scan reads each real live native inventory just
    // before committing, and any changed geometry cancels the gesture.
    pub(crate) fn source_geometry(
        &self,
        world: World<'_>,
        anchor: Pos,
    ) -> Option<crate::mounted_campfires::Geometry> {
        self.positions(anchor)
            .map(|position| Some((position, world.block_state(position)?)))
            .collect()
    }

    pub(crate) fn placed_geometry(
        &self,
        transform: StructureTransform,
        translation: [f32; 3],
    ) -> Option<crate::mounted_campfires::MountedGeometry> {
        let cells = self.block_list.iter().map(|block| {
            let entry = self.palette.get(block.palette_index())?;
            let state = transform.block_state(entry).state()?;
            Some((transform.apply(block.local_pos()), state))
        }).collect::<Option<_>>()?;
        Some(crate::mounted_campfires::MountedGeometry::new(transform, translation, cells))
    }

    fn native_cell_payload(&self) -> bool {
        let mut dispensing = std::collections::HashSet::new();
        self.superglue.is_empty()
            && self.breakers.is_empty()
            && self.bell_actors.is_none()
            && self.block_list.iter().enumerate().all(|(index, block)| {
                let Some(entry) = self.palette.get(block.palette_index()) else {
                    return false;
                };
                if crate::mounted_campfires::is_campfire(&entry.name) {
                    // The existing native cart settlement captures and lands
                    // only dry clear cells; generic moved bodies still preserve
                    // stationary waterlogging and extinguish on a wet landing.
                    return entry.can_ride_native_cart(false)
                        && entry
                            .properties
                            .get("waterlogged")
                            .is_some_and(|wet| wet == "false")
                        && block
                            .nbt
                            .as_ref()
                            .is_some_and(crate::mounted_campfires::valid_payload);
                }
                if !crate::mounted_dispensing::is_dispensing_storage(&entry.name) {
                    return entry.can_ride_native_cart(block.nbt.is_some());
                }
                dispensing.insert(index);
                entry.facing().is_some()
                    && block.nbt.as_ref().is_some_and(|tag| {
                        crate::mounted_dispensing::native_cart_inventory(&entry.name, tag)
                    })
            })
            && self.dispensing_actors.len() == dispensing.len()
            && self
                .dispensing_actors
                .iter()
                .all(|actor| dispensing.remove(&actor.block_index()))
    }

    /// Preserve actual block data on a portable native cart, not an arbitrary
    /// entity or an old contact lease attached to a retired cart UUID.
    pub(crate) fn portable_native_cells(&self) -> bool {
        use moddedmc_api::abi::{MAX_NATIVE_CART_STRUCTURE_CELLS, NATIVE_CART_STRUCTURE_REACH};
        let reach = NATIVE_CART_STRUCTURE_REACH;
        (1..=MAX_NATIVE_CART_STRUCTURE_CELLS).contains(&self.block_list.len())
            && self.native_cell_payload()
            && self.block_list.iter().all(|row| {
                let [x, y, z] = row.local_pos();
                x.unsigned_abs() <= reach
                    && y >= 0
                    && y.unsigned_abs() < reach
                    && z.unsigned_abs() <= reach
            })
            && self
                .block_list
                .iter()
                .map(StructureBlockInfo::local_pos)
                .collect::<std::collections::HashSet<_>>()
                .len()
                == self.block_list.len()
    }

    pub(crate) fn forget_portable_contact_projection(&mut self) {
        self.moving_contacts = crate::mounted_contacts::Actors::default();
    }

    /// A conservative body for an exact native terrain+saved-owner transfer.
    /// Compare the same bytes captured by the ordinary moved-inventory reader.
    pub(crate) fn native_capture_cells(
        &self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        anchor: Pos,
    ) -> Option<Vec<NativeCellEdit>> {
        if !self.native_cell_payload() {
            return None;
        }
        self.block_list
            .iter()
            // Native carts have their own exact cell compare/checkpoint.
            .zip(self.removal_updates(anchor, checks)?)
            .map(|(block, removal)| {
                let entry = self.palette.get(block.palette_index())?;
                let state = entry.state()?;
                (world.block_state(removal.position) == Some(state)).then_some(())?;
                let (incarnation, expected) = if entry.name == crate::elevator::CONTACT {
                    // Even a state-only registered block has a Host identity. Compare
                    // the actual incarnation and its entire image, never discard extra data.
                    let snapshot = world.entity_snapshot(removal.position)?;
                    let live: HashMap<String, Value> = fastnbt::from_bytes(&snapshot.nbt).ok()?;
                    (snapshot.state == state
                        && snapshot.incarnation != 0
                        && live == contact_image(removal.position))
                    .then_some(())?;
                    (snapshot.incarnation, Some(snapshot.nbt))
                } else {
                    (0, world.block_entity(removal.position))
                };
                if incarnation == 0
                    && let Some(bytes) = &expected
                {
                    let mut live: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
                    for coordinate in ["x", "y", "z"] {
                        live.remove(coordinate);
                    }
                    (block.nbt.as_ref() == Some(&live)).then_some(())?;
                } else if block.nbt.is_some() {
                    return None;
                }
                Some(NativeCellEdit {
                    position: removal.position,
                    state,
                    incarnation,
                    expected,
                    replacement_state: removal.state,
                    replacement: None,
                })
            })
            .collect()
    }

    /// Optional guarded clear-cell settlement for the same native payload.
    pub(crate) fn native_placement_cells(
        &self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        transform: StructureTransform,
    ) -> Option<Vec<NativeCellEdit>> {
        if transform.axis != 1 || !self.native_cell_payload() {
            return None;
        }
        self.block_list
            .iter()
            .map(|block| {
                let position = transform.apply(block.local_pos());
                let state = world.block_state(position)?;
                checks.is_air(state).then_some(())?;
                let entry = self.palette.get(block.palette_index())?;
                let mut next = transform.block_state(entry);
                if next.properties.contains_key("waterlogged") {
                    next.properties.insert("waterlogged".into(), "false".into());
                }
                if crate::mounted_dispensing::is_dispensing_storage(&next.name) {
                    // A stationary pulse cannot follow the detached private inventory.
                    next.properties.insert("triggered".into(), "false".into());
                }
                let replacement = if next.name == crate::elevator::CONTACT {
                    Some(fastnbt::to_bytes(&contact_image(position)).ok()?)
                } else if let Some(nbt) = &block.nbt {
                    let mut restored = nbt.clone();
                    if let Some(owned) = restored.get_mut("Items") {
                        let Value::List(items) = owned else {
                            return None;
                        };
                        for item in &mut *items {
                            let Value::Compound(stack) = item else {
                                return None;
                            };
                            moddedmc_block_components::stack_images::ensure_native_patch(stack)?;
                        }
                        // Returns append to the private list; vanilla saves by slot.
                        items.sort_unstable_by_key(mounted_container_slot);
                    }
                    for (name, coordinate) in
                        [("x", position.x), ("y", position.y), ("z", position.z)]
                    {
                        restored.insert(name.into(), Value::Int(coordinate));
                    }
                    Some(fastnbt::to_bytes(&restored).ok()?)
                } else {
                    None
                };
                Some(NativeCellEdit {
                    position,
                    state,
                    incarnation: 0,
                    expected: None,
                    replacement_state: next.state()?,
                    replacement,
                })
            })
            .collect()
    }
}

/// Registered state-only blocks have this standard identifier and address;
/// a Contact carrying anything else is not eligible for this narrow adapter.
fn contact_image(position: Pos) -> HashMap<String, Value> {
    HashMap::from([
        (
            "id".to_owned(),
            Value::String(crate::elevator::CONTACT.to_owned()),
        ),
        ("x".to_owned(), Value::Int(position.x)),
        ("y".to_owned(), Value::Int(position.y)),
        ("z".to_owned(), Value::Int(position.z)),
    ])
}

fn is_mounted_mail(item: &Value) -> bool {
    belt_inventory::count(item) == 1
        && crate::processing_recipes::item_id(item)
            .is_some_and(crate::logistics_package::is_package)
}

fn mounted_container_slot(item: &Value) -> Option<i8> {
    let Value::Compound(fields) = item else {
        return None;
    };
    let slot = match fields.get("Slot")? {
        Value::Byte(slot) => *slot,
        Value::Int(slot) => i8::try_from(*slot).ok()?,
        _ => return None,
    };
    (0..27).contains(&slot).then_some(slot)
}

fn mounted_container_slots(items: &[Value]) -> Option<HashSet<i8>> {
    let mut occupied = HashSet::new();
    for item in items {
        if !occupied.insert(mounted_container_slot(item)?) {
            return None;
        }
    }
    Some(occupied)
}

/// Create's released landing can displace a normal liquid; it only carries
/// the source-water state into a SimpleWaterloggedBlock. Keep the existing
/// conservative refusal for solids, flooded blocks and existing entities.
fn landing_in_vanilla_liquid(world: World<'_>, position: Pos, expected: u32) -> Option<bool> {
    let fluid = moddedmc_api::fluid_world::require()
        .ok()?
        .inspect(world, position)?;
    let id = fluid.fluid.as_deref()?;
    if fluid.state != expected
        || !fluid.liquid_block
        || fluid.waterlogged
        || fluid.blocks_motion
        || !matches!(
            id,
            "minecraft:water"
                | "minecraft:flowing_water"
                | "minecraft:lava"
                | "minecraft:flowing_lava"
        )
        || !world.collision_shape(position)?.is_empty()
        || world.block_movement_properties(position)?.has_block_entity
    {
        return None;
    }
    Some(fluid.source && id == "minecraft:water")
}

impl Blocks {
    /// Travel snapshots persist actors without replacing the carriage's cargo.
    pub(crate) fn copy_mounted_world_actor_state(&mut self, source: &Self) {
        self.moving_contacts.clone_from(&source.moving_contacts);
        self.bell_actors.clone_from(&source.bell_actors);
    }

    pub(crate) fn tick_moving_contacts(
        &mut self,
        world: World<'_>,
        owner: crate::mounted_contacts::Owner,
        frame: Frame,
        cancelled: bool,
    ) -> bool {
        let mut contacts = std::mem::take(&mut self.moving_contacts);
        let changed = contacts.tick(world, owner, self, frame, cancelled);
        self.moving_contacts = contacts;
        changed
    }

    pub(crate) fn tick_bells(
        &mut self,
        world: World<'_>,
        before: Frame,
        after: Frame,
        elevator: Option<bool>,
    ) -> bool {
        if self.bell_actors.is_none() {
            self.bell_actors = Some(crate::mounted_bells::capture(self));
        }
        crate::mounted_bells::tick(
            self.bell_actors.as_mut().unwrap(),
            world,
            before,
            after,
            elevator,
            &self.disabled_actors,
        )
    }

    pub(crate) fn tick_campfires(&mut self, world: World<'_>, frame: Frame) {
        let mut actors = std::mem::take(&mut self.campfires);
        actors.tick(world, self, frame);
        self.campfires = actors;
    }

    pub(crate) fn has_dispensing_actors(&self) -> bool {
        !self.dispensing_actors.is_empty()
    }

    pub(crate) fn tick_dispensing(
        &mut self,
        world: World<'_>,
        before: Frame,
        after: Frame,
    ) -> bool {
        let mut changed = false;
        let mut actors = std::mem::take(&mut self.dispensing_actors);
        for actor in &mut actors {
            changed |= actor.tick(world, self, before, after);
        }
        self.dispensing_actors = actors;
        changed
    }

    pub fn harvest(&mut self, world: World<'_>, before: Frame, after: Frame) {
        let mut harvests = Vec::new();
        for block in &self.block_list {
            let entry = &self.palette[block.palette_index()];
            if !self.disabled_actors.disables(&entry.name)
                && let Some(face) = harvester::facing(entry)
                && let Some((pos, motion)) =
                    harvester::newly_visited(block.local_pos(), face, before, after)
                && let Some(drops) = harvester::visit_new_position(world, pos)
            {
                harvests.push(ActorOutput::moving(motion, drops));
            }
        }
        for output in harvests {
            self.collect_or_drop_items(world, output);
        }
    }

    pub(crate) fn clear_break_progress(&mut self, world: World<'_>) {
        for actor in &mut self.breakers {
            actor.clear_overlay(world);
        }
    }

    pub fn tick_breakers(&mut self, world: World<'_>, before: Frame, after: Frame) -> (bool, bool) {
        let mut breakers = std::mem::take(&mut self.breakers);
        let (mut stalled, mut storage_changed) =
            crate::addon_mounted_energy::tick_docks(self, world, before, after);
        for actor in &mut breakers {
            if self.disabled_actors.disables(actor.block_id()) {
                actor.disable(world);
                continue;
            }
            match actor.tick(world, before, after) {
                drill::Tick::Stalled => stalled = true,
                drill::Tick::Broke { drops, settling } => {
                    stalled |= settling;
                    storage_changed |= settling;
                    for output in drops {
                        storage_changed |= self.collect_or_drop_items(world, output);
                    }
                }
                drill::Tick::Travel => {}
            }
        }
        self.breakers = breakers;
        (stalled, storage_changed)
    }

    fn toggle_actor_controls(&mut self, index: usize) -> Option<(bool, Option<Value>)> {
        let block = self.block_list.get(index)?;
        if self.palette.get(block.palette_index())?.name != crate::contraption_controls::ID {
            return None;
        }
        let data = crate::contraption_controls::Data::decode(block.nbt.as_ref()?)?;
        let disabled = self.toggle_actor_filter(data.filter.clone());
        Some((disabled, data.filter))
    }

    fn toggle_actor_filter(&mut self, filter: Option<Value>) -> bool {
        self.disabled_actors.toggle(
            filter,
            self.block_list.iter().filter_map(|block| {
                let id = self.palette.get(block.palette_index())?.name.as_str();
                crate::contraption_controls::is_filterable(id).then_some(id)
            }),
        )
    }

    pub(crate) fn set_actor_filter_disabled(&mut self, filter: &Value, disabled: bool) {
        if self.disabled_actors.contains(Some(filter)) != disabled {
            self.toggle_actor_filter(Some(filter.clone()));
        }
    }

    pub(crate) fn prepare_elevator_controls(&mut self) {
        self.disabled_actors = Default::default();
        for block in &mut self.block_list {
            if self.palette[block.palette_index()].name != crate::contraption_controls::ID {
                continue;
            }
            if let Some(nbt) = &mut block.nbt {
                nbt.remove("Filter");
                if crate::contraption_controls::Data::decode(nbt).is_some_and(|data| data.disabled)
                {
                    self.disabled_actors.disable(None);
                }
            }
        }
    }

    fn collect_or_drop_items(&mut self, world: World<'_>, output: ActorOutput) -> bool {
        let Some(stacks) = STACKS.get() else {
            return false;
        };
        let mut stored = false;
        let collect =
            output.tree || crate::server_settings::contraption_limits().move_items_to_storage;
        for drop in output.items {
            if !collect {
                stacks.spawn(
                    world,
                    output.motion.at,
                    output.motion.throw(world, false),
                    &drop,
                );
                continue;
            }
            let Some(info) = stacks.info(&drop) else {
                continue;
            };
            let Ok(item) = fastnbt::from_bytes::<Value>(&drop) else {
                continue;
            };
            let remaining = self.insert_mounted_items(&item, info.max_count as i32, false);
            stored |= remaining < info.count as i32;
            if remaining == info.count as i32 {
                stacks.spawn(
                    world,
                    output.motion.at,
                    output.motion.throw(world, output.tree),
                    &drop,
                );
            } else if remaining > 0
                && let Ok(rest) = fastnbt::to_bytes(&belt_inventory::with_count(&item, remaining))
            {
                stacks.spawn(
                    world,
                    output.motion.at,
                    output.motion.throw(world, output.tree),
                    &rest,
                );
            }
        }
        stored
    }

    pub(crate) fn insert_mounted_items(
        &mut self,
        item: &Value,
        max_count: i32,
        simulate: bool,
    ) -> i32 {
        self.insert_mounted_items_where(item, max_count, simulate, |_| true)
    }

    pub(crate) fn insert_mounted_items_where(
        &mut self,
        item: &Value,
        max_count: i32,
        simulate: bool,
        accepts: impl Fn(&PaletteEntry) -> bool,
    ) -> i32 {
        const CHEST_SIZE: u8 = 27;
        let mut count = belt_inventory::count(item);
        let Value::Compound(offered) = item else {
            return count;
        };
        for merge in [true, false] {
            for block in &mut self.block_list {
                let storage = &self.palette[block.palette_index()];
                if !accepts(storage) {
                    continue;
                }
                let mut simulated;
                let tag = if simulate {
                    simulated = block.nbt.clone();
                    simulated.as_mut()
                } else {
                    block.nbt.as_mut()
                };
                if storage.name == crate::item_vault::ID {
                    if let Some(tag) = tag {
                        count =
                            crate::item_vault::mounted::insert(tag, item, max_count, count, merge);
                    }
                    if count == 0 {
                        return 0;
                    }
                    continue;
                }
                if storage.name == crate::depot::ID {
                    if let Some(tag) = tag {
                        count = crate::depot::insert_mounted(
                            tag, item, max_count, count, merge, simulate,
                        );
                    }
                    if count == 0 {
                        return 0;
                    }
                    continue;
                }
                if crate::toolbox::blocks().any(|id| id == storage.name) {
                    if let Some(tag) = tag {
                        count = crate::toolbox::insert_mounted(tag, item, max_count, count, merge);
                    }
                    if count == 0 {
                        return 0;
                    }
                    continue;
                }
                if storage.name == crate::creative_crate::ID {
                    if let Some(tag) = tag
                        && (!merge
                            || crate::creative_crate::mounted_sample(tag).is_some_and(|sample| {
                                crate::filtering::same_item(sample, item, true)
                            }))
                        && crate::creative_crate::insert(item) > 0
                    {
                        return 0;
                    }
                    continue;
                }
                if !storage.is_simple_mounted_storage()
                    || (storage.name.ends_with("shulker_box")
                        && crate::processing_recipes::item_id(item).is_some_and(|id| {
                            id.starts_with("minecraft:") && id.ends_with("shulker_box")
                        }))
                {
                    continue;
                }
                let Some(nbt) = tag else { continue };
                let Value::List(items) = nbt
                    .entry("Items".into())
                    .or_insert_with(|| Value::List(Vec::new()))
                else {
                    continue;
                };
                if merge {
                    for existing in &mut *items {
                        // Native stacks may serialize an empty component patch;
                        // generated plain outputs omit it. They are the same item.
                        let stackable = crate::filtering::same_item(existing, item, true);
                        if !stackable {
                            continue;
                        }
                        let existing_count = belt_inventory::count(existing);
                        let inserted = count.min((max_count - existing_count).max(0));
                        if let Value::Compound(stack) = existing
                            && inserted > 0
                        {
                            stack.insert("count".into(), Value::Int(existing_count + inserted));
                        }
                        count -= inserted;
                        if count == 0 {
                            return 0;
                        }
                    }
                } else {
                    let occupied: HashSet<_> = items
                        .iter()
                        .filter_map(|stored| {
                            let Value::Compound(stored) = stored else {
                                return None;
                            };
                            match stored.get("Slot")? {
                                Value::Byte(slot) => u8::try_from(*slot).ok(),
                                Value::Int(slot) => u8::try_from(*slot).ok(),
                                _ => None,
                            }
                        })
                        .collect();
                    for slot in (0..CHEST_SIZE).filter(|slot| !occupied.contains(slot)) {
                        let mut stack = offered.clone();
                        let inserted = count.min(max_count);
                        stack.insert("Slot".into(), Value::Byte(slot as i8));
                        stack.insert("count".into(), Value::Int(inserted));
                        items.push(Value::Compound(stack));
                        count -= inserted;
                        if count == 0 {
                            return 0;
                        }
                    }
                }
            }
        }
        count
    }

    /// Mail must occupy a real persistent slot, never a creative void sink.
    pub(crate) fn insert_mail(&mut self, item: &Value) -> bool {
        let Value::Compound(offered) = item else {
            return false;
        };
        if !is_mounted_mail(item) {
            return false;
        }
        for block in &mut self.block_list {
            let Some(entry) = self.palette.get(block.palette_index()) else {
                continue;
            };
            let Some(tag) = block.nbt.as_mut() else {
                continue;
            };
            if entry.name == crate::item_vault::ID {
                if crate::item_vault::mounted::insert(tag, item, 1, 1, false) == 0 {
                    return true;
                }
            } else if entry.is_simple_mounted_storage() && !tag.contains_key("LootTable") {
                let Value::List(items) = tag
                    .entry("Items".into())
                    .or_insert_with(|| Value::List(Vec::new()))
                else {
                    continue;
                };
                let Some(occupied) = mounted_container_slots(items) else {
                    continue;
                };
                if let Some(slot) = (0..27).find(|&slot| !occupied.contains(&slot)) {
                    let mut stack = offered.clone();
                    stack.insert("Slot".into(), Value::Byte(slot));
                    items.push(Value::Compound(stack));
                    return true;
                }
            }
        }
        false
    }

    /// Inspect real mounted mail slots without removing any items.
    pub(crate) fn any_mail(&self, accept: impl Fn(&Value) -> bool) -> bool {
        let matches = |item: &Value| is_mounted_mail(item) && accept(item);
        self.block_list.iter().any(|block| {
            let (Some(entry), Some(tag)) = (self.palette.get(block.palette_index()), block.nbt.as_ref()) else { return false };
            if entry.name == crate::item_vault::ID {
                crate::item_vault::mounted::any_item(tag, matches)
            } else if entry.is_simple_mounted_storage() && !tag.contains_key("LootTable") {
                matches!(tag.get("Items"), Some(Value::List(items)) if mounted_container_slots(items).is_some() && items.iter().any(matches))
            } else {
                false
            }
        })
    }

    /// Read the first actual mounted package, including an empty original address.
    pub(crate) fn first_mail_address(&self) -> Option<String> {
        self.block_list.iter().find_map(|block| {
            let entry = self.palette.get(block.palette_index())?;
            let tag = block.nbt.as_ref()?;
            if entry.name == crate::item_vault::ID {
                let mut first = None;
                crate::item_vault::mounted::occupied_slots(tag, &mut |_, item| {
                    if first.is_none() && is_mounted_mail(item) {
                        first = Some(crate::logistics_package::address(item).to_owned());
                    }
                });
                return first;
            }
            if !entry.is_simple_mounted_storage() || tag.contains_key("LootTable") {
                return None;
            }
            let Value::List(items) = tag.get("Items")? else {
                return None;
            };
            mounted_container_slots(items)?;
            // getStackInSlot scans physical slots, not the incidental order of Items NBT.
            let item = items
                .iter()
                .filter(|item| is_mounted_mail(item))
                .min_by_key(|item| mounted_container_slot(item))?;
            Some(crate::logistics_package::address(item).to_owned())
        })
    }

    /// Remove only exact stacks which the receiving port draft has accepted.
    pub(crate) fn unload_mail(&mut self, mut accept: impl FnMut(&Value) -> bool) {
        for block in &mut self.block_list {
            let Some(entry) = self.palette.get(block.palette_index()) else {
                continue;
            };
            let Some(tag) = block.nbt.as_mut() else {
                continue;
            };
            if entry.name == crate::item_vault::ID {
                crate::item_vault::mounted::unload_mail(tag, &mut accept);
            } else if entry.is_simple_mounted_storage()
                && !tag.contains_key("LootTable")
                && let Some(Value::List(items)) = tag.get_mut("Items")
                && mounted_container_slots(items).is_some()
            {
                items.retain(|stored| {
                    let Value::Compound(mut stack) = stored.clone() else {
                        return true;
                    };
                    stack.remove("Slot");
                    let stack = Value::Compound(stack);
                    !is_mounted_mail(&stack) || !accept(&stack)
                });
            }
        }
    }

    /// Take one released Furnace Cart fuel from the first eligible mounted
    /// storage in capture order, then by physical slot. Dispensers are
    /// internal and Vault storage is fuel-blacklisted in Create 6.0.10.
    ///
    /// Work on an archive draft; the caller must settle it with live fuel.
    pub(crate) fn take_furnace_cart_fuel(&mut self) -> bool {
        let palette = &self.palette;
        self.block_list.iter_mut().any(|block| {
            if !palette
                .get(block.palette_index())
                .is_some_and(PaletteEntry::is_simple_mounted_storage)
            {
                return false;
            }
            let Some(tag) = block
                .nbt
                .as_mut()
                .filter(|tag| !tag.contains_key("LootTable"))
            else {
                return false;
            };
            let Some(Value::List(items)) = tag.get_mut("Items") else {
                return false;
            };
            if mounted_container_slots(items).is_none() {
                return false;
            }
            let Some((index, fuel)) = items
                .iter()
                .enumerate()
                .filter(|(_, stack)| {
                    matches!(
                        crate::processing_recipes::item_id(stack),
                        Some("minecraft:coal" | "minecraft:charcoal")
                    ) && belt_inventory::count(stack) > 0
                })
                .min_by_key(|(_, stack)| mounted_container_slot(stack))
            else {
                return false;
            };
            let count = belt_inventory::count(fuel);
            if count == 1 {
                items.remove(index);
            } else {
                items[index] = belt_inventory::with_count(fuel, count - 1);
            }
            true
        })
    }

    pub fn seats(&self) -> impl Iterator<Item = Pos> + '_ {
        self.block_list.iter().filter_map(|block| {
            let [x, y, z] = block.local_pos();
            seat::is_seat(&self.palette.get(block.palette_index())?.name).then_some(Pos { x, y, z })
        })
    }

    pub fn append_at(&mut self, anchor: Pos, other_anchor: Pos, other: &Self) {
        self.dock_actors = None;
        self.docks.clear();
        let origin = Pos {
            x: anchor.x - other_anchor.x,
            y: anchor.y - other_anchor.y,
            z: anchor.z - other_anchor.z,
        };
        self.superglue
            .extend(other.superglue.iter().map(|glue| glue.local(origin)));
        let mut palette = self
            .palette
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, entry)| (entry, index as i32))
            .collect();
        for block in &other.block_list {
            let pos = offset(other_anchor, block.local_pos());
            let local = Pos {
                x: pos.x - anchor.x,
                y: pos.y - anchor.y,
                z: pos.z - anchor.z,
            };
            let entry = other.palette[block.palette_index()].clone();
            let tank = tank_runtime::is_tank_id(&entry.name)
                || entry.name == crate::item_vault::ID
                || crate::addon_mounted_energy::registered(&entry.name);
            let inserted = self.push(local, entry, &mut palette);
            inserted.nbt.clone_from(&block.nbt);
            if tank && let Some(tag) = &mut inserted.nbt {
                mounted_tank::shift_controller(tag, [-origin.x, -origin.y, -origin.z]);
            }
            inserted.shapes.clone_from(&block.shapes);
        }
    }

    pub fn colliders(&self) -> impl Iterator<Item = Collider> + '_ {
        self.block_list.iter().flat_map(|block| {
            let local = block.local_pos().map(f64::from);
            block
                .shapes
                .as_deref()
                .unwrap_or(&[Collider::BLOCK])
                .iter()
                .map(move |shape| shape.translate(local))
        })
    }

    fn first_hit(&self, from: [f64; 3], to: [f64; 3]) -> Option<usize> {
        self.first_hit_distance(from, to).map(|(index, _)| index)
    }

    pub(crate) fn first_hit_distance(&self, from: [f64; 3], to: [f64; 3]) -> Option<(usize, f64)> {
        self.block_list
            .iter()
            .enumerate()
            .flat_map(|(index, block)| {
                let local = block.local_pos().map(f64::from);
                block
                    .shapes
                    .as_deref()
                    .unwrap_or(&[Collider::BLOCK])
                    .iter()
                    .filter_map(move |shape| Some((index, shape.translate(local).clip(from, to)?)))
            })
            .min_by(|(_, left), (_, right)| left.total_cmp(right))
    }

    fn toggle_trapdoor(&mut self, index: usize) -> Option<(u32, bool)> {
        let block = self.block_list.get_mut(index)?;
        let previous = block.palette_index();
        let (toggled, shape, open) = train_trapdoor::toggle(self.palette.get(previous)?)?;
        let state = toggled.state()?;
        self.set_palette_and_collider(index, toggled, shape);
        Some((state, open))
    }

    fn set_palette_and_collider(&mut self, index: usize, entry: PaletteEntry, shape: Collider) {
        let block = &mut self.block_list[index];
        let state_index = self
            .palette
            .iter()
            .position(|existing| *existing == entry)
            .unwrap_or_else(|| {
                let next = self.palette.len();
                self.palette.push(entry);
                next
            });
        block.state = state_index as i32;
        block.shapes = Some(vec![shape]);
    }

    fn toggle_sliding_door(&mut self, index: usize) -> Option<(Vec<(usize, u32)>, bool)> {
        let block = self.block_list.get(index)?;
        let entry = &self.palette[block.palette_index()];
        if !sliding_door::is_door(&entry.name) {
            return None;
        }
        let [x, y, z] = block.local_pos();
        let pos = Pos { x, y, z };
        let open = !sliding_door::is_open(entry)?;
        let index_at = |pos: Pos| {
            self.block_list
                .iter()
                .position(|b| b.local_pos() == [pos.x, pos.y, pos.z])
        };
        let mut update = vec![(index, pos)];
        if let Some(pair_pos) = sliding_door::pair_position(entry, pos)
            && let Some(pair) = index_at(pair_pos)
            && sliding_door::is_pair(entry, &self.palette[self.block_list[pair].palette_index()])
        {
            update.push((pair, pair_pos));
        }
        for (index, pos) in update.clone() {
            let entry = &self.palette[self.block_list[index].palette_index()];
            let Some(other_pos) = sliding_door::counterpart(entry, pos) else {
                continue;
            };
            if let Some(other) = index_at(other_pos)
                && self.palette[self.block_list[other].palette_index()].name == entry.name
            {
                update.push((other, other_pos));
            }
        }
        let indices = update.into_iter().map(|(index, _)| index);
        Some((self.set_door_open(indices, open)?, open))
    }

    fn set_door_open(
        &mut self,
        indices: impl Iterator<Item = usize>,
        open: bool,
    ) -> Option<Vec<(usize, u32)>> {
        let updates = indices
            .map(|index| {
                let mut entry = self.palette[self.block_list[index].palette_index()].clone();
                sliding_door::set_moving_state(&mut entry, open);
                Some((
                    index,
                    sliding_door::display_state(&entry)?,
                    sliding_door::collider(&entry)?,
                    entry,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(
            updates
                .into_iter()
                .map(|(index, state, shape, entry)| {
                    self.set_palette_and_collider(index, entry, shape);
                    (index, state)
                })
                .collect(),
        )
    }

    pub fn positions(&self, anchor: Pos) -> impl Iterator<Item = Pos> + Clone {
        self.block_list
            .iter()
            .map(move |block| offset(anchor, block.local_pos()))
    }

    pub fn removals(
        &self,
        world: World<'_>,
        anchor: Pos,
        checks: &BlockMovementChecks,
    ) -> Option<impl Iterator<Item = BlockUpdate>> {
        if self.contains_campfire() && !crate::mounted_campfires::serial(world) {
            return None;
        }
        self.removal_updates(anchor, checks)
    }

    fn removal_updates(
        &self,
        anchor: Pos,
        checks: &BlockMovementChecks,
    ) -> Option<impl Iterator<Item = BlockUpdate>> {
        let air = checks.state("minecraft:air")?;
        let water = checks.state("minecraft:water")?;
        // Remove brittle attachments while their support is still present.
        Some([true, false].into_iter().flat_map(move |brittle| {
            self.block_list.iter().filter_map(move |block| {
                let entry = &self.palette[block.palette_index()];
                if entry.brittle_attachment_face().is_some() != brittle {
                    return None;
                }
                let wet = entry.can_waterlog_on_placement()
                    && entry
                        .properties
                        .get("waterlogged")
                        .is_some_and(|wet| wet == "true");
                Some(BlockUpdate {
                    position: offset(anchor, block.local_pos()),
                    state: if wet { water } else { air },
                    flags: content::UPDATE_MOVED | content::UPDATE_CLIENTS,
                })
            })
        }))
    }

    pub fn is_colliding_with_world(
        &self,
        world: World<'_>,
        anchor: Pos,
        direction: u8,
        sources: &HashSet<Pos>,
        controller: Option<Pos>,
    ) -> bool {
        let destinations: HashSet<_> = self.positions(anchor).collect();
        self.block_list
            .iter()
            .zip(self.positions(anchor))
            .any(|(block, pos)| {
                Some(pos) != controller
                    && !sources.contains(&pos)
                    && !destinations.contains(&offset(pos, FACES[usize::from(direction)]))
                    && world
                        .collision_shape(pos)
                        .is_none_or(|shape| !shape.is_empty())
                    && match self.palette[block.palette_index()].name.as_str() {
                        drill::ID => !drill::can_break_moving(world, pos, false),
                        saw::ID => {
                            let block = states()
                                .and_then(|states| states.kind(self.palette[block.palette_index()].state()?));
                            !matches!(block, Some(Kind::Saw(saw)) if saw.horizontal() && saw.facing ^ 1 != direction)
                                || !drill::can_break_moving(world, pos, true)
                        }
                        harvester::ID => !harvester::can_harvest(world, pos),
                        plough::ID => {
                            harvester::attached_facing(&self.palette[block.palette_index()])
                                == Some(direction ^ 1)
                                || plough::breakable(world, pos).is_none()
                        }
                        _ => true,
                    }
            })
    }

    pub fn capture_entities(
        &mut self,
        world: World<'_>,
        anchor: Pos,
        kinetics: &Kinetics,
    ) -> Option<()> {
        let mut moving_doors = Vec::new();
        self.disabled_actors = Default::default();
        self.dispensing_actors.clear();
        self.campfires = Default::default();
        for (index, block) in self.block_list.iter_mut().enumerate() {
            let entry = &self.palette[block.palette_index()];
            let position = offset(anchor, block.local_pos());
            if sliding_door::is_door(&entry.name) {
                let mut moving = entry.clone();
                let open = sliding_door::is_open(entry)?;
                sliding_door::set_moving_state(&mut moving, open);
                let shape = sliding_door::collider(&moving)?;
                moving_doors.push((index, moving, shape));
                continue;
            }
            let shapes: Vec<_> = world
                .collision_shape(position)?
                .into_iter()
                .map(Collider::from_shape)
                .collect();
            if shapes.as_slice() != [Collider::BLOCK] {
                block.shapes = Some(shapes);
            }
            if entry.name == plough::ID {
                self.breakers.push(BlockBreakingMovementBehaviour::plough(
                    block.local_pos(),
                    harvester::attached_facing(entry)?,
                ));
            } else if matches!(entry.name.as_str(), drill::ID | saw::ID) {
                let (facing, saw) = match states()?.kind(entry.state()?)? {
                    Kind::Drill(facing) => (facing, false),
                    Kind::Saw(block) => (block.facing, true),
                    _ => return None,
                };
                self.breakers.push(BlockBreakingMovementBehaviour::new(
                    block.local_pos(),
                    facing,
                    saw,
                ));
            }
            if entry.name == BELT {
                let be = kinetics.get(position)?;
                let Kind::Belt(belt) = be.kind else {
                    return None;
                };
                if be.belt_length < 2
                    || (belt.part == Part::Start) != (be.controller == Some(position))
                {
                    return None;
                }
                let data = crate::belt_data(position, be);
                if !can_transport_objects(belt)
                    && data
                        .inventory
                        .as_ref()
                        .is_some_and(|inventory| !inventory.items.is_empty())
                {
                    return None;
                }
                block.nbt = Some(fastnbt::from_bytes(&fastnbt::to_bytes(&data).ok()?).ok()?);
            } else if tank_runtime::is_tank_id(&entry.name) {
                block.nbt = Some(mounted_tank::capture(world, position, anchor)?);
            } else if entry.name == crate::blaze_burner::ID {
                block.nbt = Some(crate::blaze_burner::capture_mounted(world, position)?);
            } else if entry.name == crate::steam_whistle::ID {
                block.nbt =
                    Some(crate::advancements::block_data(world, position).unwrap_or_default());
            } else if entry.name == crate::depot::ID {
                block.nbt = Some(kinetics.depots.get(&position)?.capture_mounted()?);
            } else if entry.name == crate::item_vault::ID {
                block.nbt = Some(crate::item_vault::mounted::capture(
                    world, position, anchor,
                )?);
            } else if entry.name == crate::redstone_link::ID {
                block.nbt = Some(crate::redstone_link::capture_mounted(
                    world,
                    position,
                    &kinetics.redstone_links,
                )?);
            } else if entry.name == crate::creative_crate::ID {
                block.nbt = Some(crate::creative_crate::capture_mounted(world, position)?);
            } else if entry.name == crate::contraption_controls::ID {
                let bytes = world.block_entity(position)?;
                let mut nbt: HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
                for coordinate in ["x", "y", "z"] {
                    nbt.remove(coordinate);
                }
                let data = crate::contraption_controls::Data::decode(&nbt)?;
                if data.disabled {
                    self.disabled_actors.disable(data.filter);
                }
                block.nbt = Some(nbt);
            } else if crate::toolbox::blocks().any(|id| id == entry.name) {
                block.nbt = Some(crate::toolbox::capture_mounted(world, position)?);
            } else if crate::addon_mounted_energy::registered(&entry.name) {
                block.nbt = Some(crate::addon_mounted_energy::capture(
                    world,
                    position,
                    anchor,
                    &entry.name,
                )?);
            } else if crate::addon_contraption::registered(&entry.name)
                || entry.name == crate::fluids::cei_lantern::ID
            {
                block.nbt = Some(crate::addon_contraption::capture(world, position, entry)?);
            } else if crate::mounted_dispensing::is_dispensing_storage(&entry.name) {
                block.nbt = Some(crate::mounted_dispensing::capture(world, position, entry)?);
                self.dispensing_actors
                    .push(crate::mounted_dispensing::Actor::new(index as u32));
            } else if crate::mounted_campfires::is_campfire(&entry.name) {
                block.nbt = Some(crate::mounted_campfires::capture(world, position)?);
            } else if entry.has_storage()
                || matches!(
                    entry.name.as_str(),
                    PIPE | GLASS_PIPE | ENCASED_PIPE | PUMP | smart_pipe::ID | valve::ID
                )
                || matches!(
                    entry.name.as_str(),
                    saw::ID | crate::sequenced_gearshift::ID
                )
                || chassis::is_chassis(&entry.name)
                || bogey::is_bogey(&entry.name)
                || kinetics.brackets.contains(position)
            {
                let bytes = world.block_entity(position)?;
                let mut data: HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
                for coordinate in ["x", "y", "z"] {
                    data.remove(coordinate);
                }
                if entry.name == valve::ID {
                    // KineticBlockEntity.read skips the old network when placed after movement.
                    for field in ["Speed", "Source", "Network"] {
                        data.remove(field);
                    }
                    // Valve ticks run before bearing assembly and the block-entity flush.
                    if let Some(pointer) = kinetics.get(position).and_then(|be| be.valve) {
                        data.insert("Pointer".into(), fastnbt::to_value(pointer).ok()?);
                    }
                }
                if entry.name == crate::sequenced_gearshift::ID {
                    for field in ["Speed", "Source", "Network", "Sequence"] {
                        data.remove(field);
                    }
                    if let Some(program) =
                        kinetics.get(position).and_then(|be| be.gearshift.as_ref())
                    {
                        data.insert(
                            "SequenceProgram".into(),
                            fastnbt::to_value(program.as_ref()).ok()?,
                        );
                    }
                }
                block.nbt = Some(data);
            }
        }
        for (index, entry, shape) in moving_doors {
            self.set_palette_and_collider(index, entry, shape);
        }
        mounted_tank::validate(self)?;
        crate::item_vault::mounted::validate(self)?;
        crate::addon_mounted_energy::validate(self)
    }

    pub fn push(
        &mut self,
        pos: Pos,
        entry: PaletteEntry,
        palette: &mut HashMap<PaletteEntry, i32>,
    ) -> &mut StructureBlockInfo {
        let state = *palette.entry(entry.clone()).or_insert_with(|| {
            let state = self.palette.len() as i32;
            self.palette.push(entry);
            state
        });
        let index = self.block_list.len();
        self.block_list.push(StructureBlockInfo {
            pos: packed(pos),
            state,
            nbt: None,
            shapes: None,
            door_requested_open: None,
        });
        &mut self.block_list[index]
    }

    fn collect_attached(
        anchor: Pos,
        world: Option<World<'_>>,
        mut frontier: VecDeque<(Pos, PaletteEntry)>,
        mut visited: HashSet<Pos>,
        mut get: impl FnMut(Pos) -> Option<BlockMovement>,
        mut attachments: impl FnMut(Pos, &PaletteEntry) -> Option<Vec<Pos>>,
    ) -> Option<(Self, HashMap<PaletteEntry, i32>)> {
        let excluded = visited.clone();
        let mut glue = GlueScan::default();
        visited.extend(frontier.iter().map(|(pos, _)| *pos));
        let mut blocks = Self::default();
        let mut palette = HashMap::new();
        let max_blocks = crate::server_settings::contraption_limits().blocks_moved;
        while let Some((pos, entry)) = frontier.pop_front() {
            if blocks.block_list.len() >= max_blocks {
                return None;
            }
            for attached in attachments(pos, &entry)? {
                if visited.insert(attached) {
                    match get(attached)? {
                        BlockMovement::Movable(next) => frontier.push_back((attached, next)),
                        BlockMovement::Air => {}
                        BlockMovement::Immovable | BlockMovement::Unsupported(_) => {
                            return None;
                        }
                    }
                }
            }
            for (face, step) in FACES.into_iter().enumerate() {
                let adjacent = offset(pos, step);
                if excluded.contains(&adjacent) {
                    continue;
                }
                if visited.contains(&adjacent) {
                    glue.is_glued(world, pos, adjacent);
                    continue;
                }
                let (next, movable) = match get(adjacent)? {
                    BlockMovement::Movable(next) => (next, true),
                    BlockMovement::Unsupported(next) => (next, false),
                    BlockMovement::Air | BlockMovement::Immovable => continue,
                };
                let attached = next.brittle_attachment_face();
                if glue.is_glued(world, pos, adjacent)
                    || attached == Some(face as u8)
                    || sticker::attachment(&next, adjacent) == Some(pos)
                    || sliding_door::attaches_to(&next, face)
                    || harvester::attached_facing(&next) == Some(face as u8)
                    || next.bogey_axis() == Some(face_axis(face as u8))
                    || crate::sail::plane(&next).is_some_and(|axis| axis != face_axis(face as u8))
                    || attached.is_none()
                        && can_stick(&entry.name, &next.name)
                        && !entry.is_not_supportive(face as u8)
                        && !next.is_not_supportive(face as u8 ^ 1)
                {
                    if !movable {
                        return None;
                    }
                    visited.insert(adjacent);
                    frontier.push_back((adjacent, next));
                }
            }
            blocks.push(
                Pos {
                    x: pos.x - anchor.x,
                    y: pos.y - anchor.y,
                    z: pos.z - anchor.z,
                },
                entry,
                &mut palette,
            );
        }
        (blocks.superglue, blocks.glue_to_remove) = glue.capture(anchor, blocks.positions(anchor));
        Some((blocks, palette))
    }

    pub fn detach_glue(&mut self, world: World<'_>) {
        for id in self.glue_to_remove.drain(..) {
            glue::discard(world, id);
        }
    }

    pub fn place(
        &self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        transform: StructureTransform,
        controller: Option<Pos>,
        previous: Frame,
    ) -> bool {
        self.place_with_auxiliary(world, checks, transform, controller, previous, &[])
    }

    /// Place the body and its already-validated actuator cells in one block
    /// write batch. A same-block controller transition may retain its live
    /// native entity; no auxiliary cargo NBT is restored. Cells cannot overlap
    /// cargo, and the caller must validate any such same-type transition.
    pub(crate) fn place_with_auxiliary(
        &self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        transform: StructureTransform,
        controller: Option<Pos>,
        previous: Frame,
        auxiliary: &[BlockUpdate],
    ) -> bool {
        if !self.place_structure_with_auxiliary(world, checks, transform, controller, auxiliary) {
            return false;
        }
        if let Some(actors) = &self.bell_actors {
            crate::mounted_bells::stop(actors, world, previous);
        }
        self.settle_seats(world, transform, previous);
        true
    }

    pub fn place_structure(
        &self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        transform: StructureTransform,
        controller: Option<Pos>,
    ) -> bool {
        self.place_structure_with_auxiliary(world, checks, transform, controller, &[])
    }

    pub(crate) fn place_structure_with_auxiliary(
        &self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        transform: StructureTransform,
        controller: Option<Pos>,
        auxiliary: &[BlockUpdate],
    ) -> bool {
        if self.contains_campfire() && !crate::mounted_campfires::serial(world) {
            return false;
        }
        let mut targets: Vec<_> = self
            .block_list
            .iter()
            .filter_map(|block| {
                let pos = transform.apply(block.local_pos());
                (Some(pos) != controller).then_some((pos, block))
            })
            .collect();
        if !auxiliary.is_empty() {
            let mut occupied: HashSet<_> = targets.iter().map(|&(pos, _)| pos).collect();
            if auxiliary
                .iter()
                .any(|update| !occupied.insert(update.position))
            {
                return false;
            }
        }
        if targets.is_empty() {
            return auxiliary.is_empty()
                || world.write_with_neighbor_shapes(auxiliary) == auxiliary.len();
        }
        // Restore support blocks before the faces they carry.
        targets.sort_by_key(|&(_, block)| {
            self.palette[block.palette_index()]
                .brittle_attachment_face()
                .is_some()
        });
        let positions: Vec<_> = targets.iter().map(|&(position, _)| position).collect();
        let mut destination = vec![UNLOADED_STATE; positions.len()];
        world.read(&positions, &mut destination);
        let auxiliary_positions: Vec<_> = auxiliary.iter().map(|update| update.position).collect();
        let mut auxiliary_before = vec![UNLOADED_STATE; auxiliary_positions.len()];
        if !auxiliary_positions.is_empty()
            && (!world.read(&auxiliary_positions, &mut auxiliary_before)
                || auxiliary_before.contains(&UNLOADED_STATE))
        {
            return false;
        }
        let tilted = transform.axis != 1 && transform.quarter_turns() != 0;
        let Some(mut tanks) = mounted_tank::placements(self, transform, tilted, controller) else {
            return false;
        };
        let Some(mut vaults) = crate::item_vault::mounted::placements(self, transform, controller)
        else {
            return false;
        };
        let Some(mut energy) =
            crate::addon_mounted_energy::placements(self, transform, tilted, controller)
        else {
            return false;
        };
        let mut tilted_doors = Vec::new();
        let mut addon_settlements = Vec::new();
        let mut liquid_landing = false;
        let Some((mut place, saved_entities)) = targets
            .into_iter()
            .zip(&destination)
            .map(|((position, block), &previous)| {
                let entry = self.palette.get(block.palette_index())?;
                let waterlog = entry.can_waterlog_on_placement();
                let air = checks.is_air(previous);
                let still_water = if air {
                    false
                } else {
                    liquid_landing = true;
                    landing_in_vanilla_liquid(world, position, previous)?
                };
                if tank_runtime::is_tank_id(&entry.name) {
                    let (state, data) = tanks.remove(&position)?;
                    return Some((
                        BlockUpdate {
                            position,
                            state,
                            flags: content::UPDATE_ALL | content::UPDATE_MOVED,
                        },
                        (entry.name.as_str(), Some(data)),
                    ));
                }
                if entry.name == crate::item_vault::ID {
                    let (state, data) = vaults.remove(&position)?;
                    return Some((
                        BlockUpdate {
                            position,
                            state,
                            flags: content::UPDATE_ALL | content::UPDATE_MOVED,
                        },
                        (entry.name.as_str(), Some(data)),
                    ));
                }
                if crate::addon_mounted_energy::registered(&entry.name) {
                    let (state, data) = energy.remove(&position)?;
                    return Some((
                        BlockUpdate {
                            position,
                            state,
                            flags: content::UPDATE_ALL | content::UPDATE_MOVED,
                        },
                        (entry.name.as_str(), Some(data)),
                    ));
                }
                if crate::addon_contraption::registered(&entry.name) {
                    let (state, data) = crate::addon_contraption::transform(
                        entry,
                        block.nbt.as_ref()?,
                        transform,
                        position,
                    )?;
                    addon_settlements.push((entry.name.as_str(), position));
                    return Some((
                        BlockUpdate {
                            position,
                            state,
                            flags: content::UPDATE_ALL | content::UPDATE_MOVED,
                        },
                        (entry.name.as_str(), Some(data)),
                    ));
                }
                let mut state = transform.block_state(entry);
                let [x, y, z] = block.local_pos();
                if let Some(partner) = entry.connected_chest(Pos { x, y, z }) {
                    let destination = transform.apply([partner.x, partner.y, partner.z]);
                    if state.connected_chest(position) != Some(destination)
                        || !positions.contains(&destination)
                    {
                        state.properties.insert("type".into(), "single".into());
                    }
                }
                if matches!(
                    state.name.as_str(),
                    controls::ID | crate::contraption_controls::ID
                ) {
                    state.properties.insert("open".into(), "false".into());
                }
                if state.name == crate::redstone_link::ID {
                    state.properties.insert("powered".into(), "false".into());
                }
                if state.name == crate::steam_whistle::ID {
                    state.properties.insert("powered".into(), "false".into());
                }
                if crate::mounted_dispensing::is_dispensing_storage(&state.name) {
                    // A delayed pulse belongs to the old stationary position.
                    // The new block observes the redstone at its own destination.
                    state.properties.insert("triggered".into(), "false".into());
                }
                if waterlog {
                    state
                        .properties
                        .insert("waterlogged".into(), still_water.to_string());
                    if still_water && crate::mounted_campfires::is_campfire(&entry.name) {
                        state.properties.insert("lit".into(), "false".into());
                    }
                }
                let mut flags = content::UPDATE_ALL;
                if sliding_door::is_door(&entry.name) {
                    let open = sliding_door::is_open(&state)?;
                    state
                        .properties
                        .insert("visible".into(), (!open).to_string());
                    state.properties.insert("powered".into(), "false".into());
                    flags |= content::UPDATE_MOVED;
                    if tilted {
                        // Remove the placed halves with normal loot after the batch commits.
                        flags |= content::UPDATE_KNOWN_SHAPE;
                        tilted_doors.push(position);
                    }
                } else if matches!(
                    entry.name.as_str(),
                    saw::ID
                        | crate::depot::ID
                        | PIPE
                        | GLASS_PIPE
                        | ENCASED_PIPE
                        | PUMP
                        | smart_pipe::ID
                        | valve::ID
                        | crate::redstone_link::ID
                        | crate::contraption_controls::ID
                ) {
                    flags |= content::UPDATE_MOVED;
                }
                if entry.is_vanilla_waterloggable_building_block()
                    || entry.name.ends_with("_stairs")
                    || entry.name.ends_with("_wall")
                    || entry.is_pane_or_bars()
                {
                    flags |= content::UPDATE_FROM_NEIGHBOR_SHAPES;
                }
                Some((
                    BlockUpdate {
                        position,
                        state: state.state()?,
                        flags,
                    },
                    (
                        entry.name.as_str(),
                        block
                            .nbt
                            .as_ref()
                            .map(|nbt| {
                                if entry.name == crate::contraption_controls::ID {
                                    let mut nbt = nbt.clone();
                                    let filter = nbt.get("Filter");
                                    let disabled = self.disabled_actors.contains(filter);
                                    nbt.insert("Disabled".into(), Value::Byte(i8::from(disabled)));
                                    crate::bracket::moved_nbt(&entry.name, &nbt, transform)
                                } else {
                                    crate::bracket::moved_nbt(&entry.name, nbt, transform)
                                }
                            })
                            .transpose()
                            .ok()?,
                    ),
                ))
            })
            .collect::<Option<(Vec<_>, Vec<_>)>>()
        else {
            return false;
        };
        let mut glue_placed = Vec::new();
        for &glue in &self.superglue {
            let Some(id) = glue.place(world, transform) else {
                for id in glue_placed {
                    glue::discard(world, id);
                }
                return false;
            };
            glue_placed.push(id);
        }
        // Cargo NBT remains aligned with the prefix; auxiliary cells have no
        // block entities and are never restored by the loop below.
        place.extend_from_slice(auxiliary);
        // Keep the air-only hot path unchanged. For a liquid landing,
        // re-read all actual cells after planning shapes and spawning glue;
        // never feed an observed stale destination to the ordered writer.
        let unchanged = |cells: &[Pos], expected: &[u32]| {
            if cells.is_empty() {
                return true;
            }
            let mut current = vec![UNLOADED_STATE; cells.len()];
            world.read(cells, &mut current) && current == expected
        };
        if (liquid_landing
            && !(unchanged(&positions, &destination)
                && unchanged(&auxiliary_positions, &auxiliary_before)))
            || world.write_with_neighbor_shapes(&place) != place.len()
        {
            for id in glue_placed {
                glue::discard(world, id);
            }
            return false;
        }
        for (update, (name, saved)) in place.iter().zip(saved_entities) {
            if let Some(saved) = saved
                && !match name {
                    BELT => crate::restore_moved_belt(world, update.position, &saved),
                    tank_runtime::ID | tank_runtime::CREATIVE_ID => {
                        world.set_entity(update.position, &saved)
                    }
                    crate::item_vault::ID => world.set_entity(update.position, &saved),
                    crate::redstone_link::ID => world.set_entity(update.position, &saved),
                    crate::creative_crate::ID => world.set_entity(update.position, &saved),
                    crate::blaze_burner::ID | crate::depot::ID | crate::fluids::cei_lantern::ID => {
                        world.set_entity(update.position, &saved)
                    }
                    crate::sequenced_gearshift::ID => world.set_entity(update.position, &saved),
                    crate::contraption_controls::ID => world.set_entity(update.position, &saved),
                    crate::steam_whistle::ID => world.set_entity(update.position, &saved),
                    name if crate::toolbox::blocks().any(|id| id == name) => {
                        world.set_entity(update.position, &saved)
                    }
                    name if crate::addon_mounted_energy::registered(name)
                        || crate::addon_contraption::registered(name) =>
                    {
                        world.set_entity(update.position, &saved)
                    }
                    _ => world.restore_block_entity(update.position, &saved),
                }
            {
                let rollback: Vec<_> = positions
                    .iter()
                    .zip(destination)
                    .chain(auxiliary_positions.iter().zip(auxiliary_before))
                    .map(|(&position, state)| BlockUpdate {
                        position,
                        state,
                        flags: content::UPDATE_MOVED | content::UPDATE_CLIENTS,
                    })
                    .collect();
                world.write(&rollback);
                for id in glue_placed {
                    glue::discard(world, id);
                }
                return false;
            }
        }
        for position in tilted_doors {
            world.destroy(position, true);
        }
        for (name, position) in addon_settlements {
            crate::addon_contraption::settled(world, name, position, &positions);
        }
        true
    }

    pub fn settle_seats(&self, world: World<'_>, transform: StructureTransform, previous: Frame) {
        for local in self.seats() {
            let destination = transform.apply([local.x, local.y, local.z]);
            seat::set_contraption_seat(
                world,
                previous.to_world(seat::position(local)),
                Some(seat::position(destination)),
            );
        }
    }

    pub fn detach_seats(&self, world: World<'_>, anchor: Pos) {
        for local in self.seats() {
            let cell = offset(anchor, [local.x, local.y, local.z]);
            seat::set_contraption_seat(world, seat::position(cell), None);
        }
    }

    pub fn drop_contents(self, world: World<'_>, pos: Pos, item_for: impl Fn(&str) -> &str) {
        let Some(stacks) = STACKS.get() else { return };
        let position = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
        for block in self.block_list {
            if let Some(entry) = self.palette.get(block.palette_index()) {
                let item = Value::Compound(HashMap::from([
                    ("id".into(), Value::String(item_for(&entry.name).into())),
                    ("count".into(), Value::Int(1)),
                ]));
                if let Ok(bytes) = fastnbt::to_bytes(&item) {
                    stacks.spawn(world, position, [0.0, 0.1, 0.0], &bytes);
                }
                if entry.name == saw::ID
                    && let Some(data) = block.nbt.as_ref().and_then(|nbt| nbt.get("SawProcessing"))
                    && let Ok(data) = fastnbt::from_value(data)
                {
                    crate::saw_processing::Processing::load(data).drop_contents(world, pos);
                }
                if entry.name == BELT
                    && let Some(inventory) = block.belt_inventory()
                {
                    for item in inventory.items {
                        if let Some(bytes) = item.bytes() {
                            stacks.spawn(world, position, [0.0, 0.1, 0.0], &bytes);
                        }
                    }
                }
                if entry.name == crate::depot::ID
                    && let Some(tag) = &block.nbt
                {
                    crate::depot::drop_mounted(world, pos, tag);
                }
            }
            if let Some(Value::List(items)) = block.nbt.and_then(|mut nbt| nbt.remove("Items")) {
                for mut item in items {
                    if let Value::Compound(fields) = &mut item {
                        fields.remove("Slot");
                        if let Ok(bytes) = fastnbt::to_bytes(&item) {
                            stacks.spawn(world, position, [0.0, 0.1, 0.0], &bytes);
                        }
                    }
                }
            }
        }
    }
}

pub fn detach_moved_inventories(world: World<'_>, remove: &[BlockUpdate], kinetics: &mut Kinetics) {
    let Some(states) = states() else { return };
    let mut level = WorldLevel { world, states };
    // Content events arrive next tick. Stop captured storage before the current transport tick.
    for update in remove {
        if matches!(kinetics.kind(update.position), Some(Kind::Belt(_))) {
            kinetics.remove_moved(&mut level, update.position);
        }
        crate::depot::detach_moved(world, update.position, &mut kinetics.depots);
    }
}

#[derive(Clone, Debug, Default)]
struct WindmillDisplayTiming {
    step: f32,
    remaining: i32,
    radius: Option<f32>,
}

impl WindmillDisplayTiming {
    fn next(&mut self, step: f32, radius: f32) -> Option<i32> {
        const MAX_INTERVAL: f32 = 4.0;
        const MAX_ANGLE: f32 = 1.2;
        const MAX_LEAD: f32 = 0.5;

        if self.step != step || step == 0.0 {
            self.step = step;
            self.remaining = 0;
            return Some(1);
        }
        if self.remaining > 0 {
            self.remaining -= 1;
            return None;
        }
        // Bound both the interpolation arc and how far ahead a new viewer can spawn.
        let angle_ticks = MAX_ANGLE / step.abs();
        let distance_ticks = 1.0 + MAX_LEAD / (radius * step.to_radians().abs());
        let interval = angle_ticks.min(distance_ticks).clamp(1.0, MAX_INTERVAL) as i32;
        self.remaining = interval - 1;
        Some(interval)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ContraptionDisplays {
    blocks: Vec<i32>,
    clickable: HashSet<usize>,
    frame: Option<Frame>,
    shaped: Option<HashMap<usize, ShapedBlockDisplay>>,
    carriage_flywheel: Option<(u8, f32)>,
    has_schedule: bool,
    mounted_burners: Option<Vec<crate::mounted_burners::MountedBurner>>,
    belts: Option<Vec<(Chain, BeltInventory)>>,
    saw_blades: Option<Vec<(usize, saw::SawBlock, ModelDisplay)>>,
    brackets: Option<Vec<([i32; 3], crate::bracket::Attachment, ModelDisplay)>>,
    pipe_filters: Option<Vec<smart_pipe::MountedFilter>>,
    link_frequencies: Option<Vec<crate::redstone_link::MountedFrequencies>>,
    crate_samples: Option<Vec<crate::creative_crate::MountedSample>>,
    pipe_fittings: Option<fittings::MountedPipes>,
    portable_interfaces: Option<Vec<crate::portable_interface::Mounted>>,
    depots: Option<Vec<(usize, crate::depot::MountedDisplay)>>,
    pump_cogs: Option<Vec<([i32; 3], u8, ModelDisplay)>>,
    addon_rotors: Option<HashMap<usize, crate::addon_contraption::MountedRotor>>,
    fluid_valves: Option<Vec<valve::Mounted>>,
    encased_cogwheels: Option<
        Vec<(
            [i32; 3],
            crate::encased_cogwheel::Cogwheel,
            crate::encased_cogwheel::Parts,
        )>,
    >,
    gearshifts: Option<
        Vec<(
            [i32; 3],
            crate::sequenced_gearshift::Gearshift,
            crate::sequenced_gearshift::ShaftHalves,
        )>,
    >,
    windmill_timing: Option<WindmillDisplayTiming>,
    door_panels: Option<Vec<MountedDoor>>,
    control_views: Option<Vec<crate::contraption_controls::MountedView>>,
}

#[derive(Clone, Debug)]
struct MountedDoor {
    halves: [usize; 2],
    pos: Pos,
    pose: DoorPose,
    outward: [i32; 3],
    panels: DoorVisual,
    showing: bool,
}

impl MountedDoor {
    fn collect(blocks: &Blocks) -> Vec<Self> {
        let mut center = None;
        blocks
            .block_list
            .iter()
            .enumerate()
            .filter_map(|(lower, block)| {
                let entry = blocks.palette.get(block.palette_index())?;
                if entry.properties.get("half")? != "lower" {
                    return None;
                }
                let pose = DoorPose::from_entry(entry)?;
                let [x, y, z] = block.local_pos();
                let pos = Pos { x, y, z };
                let upper = blocks.block_list.iter().position(|other| {
                    other.local_pos() == [x, y + 1, z]
                        && blocks
                            .palette
                            .get(other.palette_index())
                            .is_some_and(|upper| {
                                upper.name == entry.name
                                    && upper
                                        .properties
                                        .get("half")
                                        .is_some_and(|half| half == "upper")
                            })
                })?;
                Some(Self {
                    halves: [lower, upper],
                    pos,
                    pose,
                    outward: {
                        let facing = DIRECTIONS.iter().position(|face| {
                            Some(*face) == entry.properties.get("facing").map(String::as_str)
                        })?;
                        let axis = usize::from(face_axis(facing as u8));
                        let center = *center.get_or_insert_with(|| {
                            let mut min = [0; 3];
                            let mut max = [1; 3];
                            for block in &blocks.block_list {
                                for (axis, coordinate) in block.local_pos().into_iter().enumerate()
                                {
                                    min[axis] = min[axis].min(coordinate);
                                    max[axis] = max[axis].max(coordinate + 1);
                                }
                            }
                            std::array::from_fn::<_, 3, _>(|i| f64::from(min[i] + max[i]) / 2.0)
                        });
                        let coordinate = [x, y, z][axis];
                        let position =
                            f64::from(coordinate) + 0.5 - 0.45 * f64::from(FACES[facing][axis]);
                        let mut outward = [0; 3];
                        outward[axis] = if position < center[axis] { -1 } else { 1 };
                        outward
                    },
                    panels: DoorVisual::new(sliding_door::is_open(entry)?),
                    showing: false,
                })
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
struct ShapedBlockDisplay {
    model: String,
    item: Vec<u8>,
    rotation: [f32; 4],
    flywheel_axis: Option<u8>,
    display: ModelDisplay,
}

impl ShapedBlockDisplay {
    fn new(entry: &PaletteEntry) -> Option<Self> {
        if entry.is_mounted_chest() {
            return Self::chest(entry);
        }
        if let Some(model) = crate::flywheel::moving_model(&entry.name) {
            let axis = crate::AXES
                .iter()
                .position(|&axis| entry.properties.get("axis").is_some_and(|v| v == axis))?
                as u8;
            return Some(Self {
                model: model.to_owned(),
                item: fastnbt::to_bytes(&fastnbt::nbt!({
                    "id": "minecraft:paper",
                    "count": 1i32,
                    "components": {"minecraft:item_model": model},
                }))
                .ok()?,
                rotation: crate::relay_orientation(axis),
                flywheel_axis: Some(axis),
                display: ModelDisplay::default(),
            });
        }
        let path = entry.name.strip_prefix("create:")?;
        if decor::is_display_pane(path) || decor::uses_bar_display(path) {
            let kind = if path.ends_with("_bars") {
                "bars"
            } else {
                "pane"
            };
            let mut mask = 0;
            for (bit, side) in ["north", "east", "south", "west"].into_iter().enumerate() {
                if entry.properties.get(side)? == "true" {
                    mask |= 1 << bit;
                }
            }
            let model = format!("create:moddedmc/{kind}/{path}/{mask}");
            let stack = fastnbt::nbt!({
                "id": "minecraft:paper",
                "count": 1i32,
                "components": {"minecraft:item_model": &model},
            });
            return Some(Self {
                model,
                item: fastnbt::to_bytes(&stack).ok()?,
                rotation: [0.0, 0.0, 0.0, 1.0],
                flywheel_axis: None,
                display: ModelDisplay::default(),
            });
        }
        if !path.ends_with("_wall") || !decor::is_palette_partial(&entry.name) {
            return None;
        }
        let model = format!("create:moddedmc/wall/{path}");
        let flags = vec![i8::from(entry.properties.get("up")? == "true")];
        let sides = ["north", "east", "south", "west"]
            .into_iter()
            .map(|side| entry.properties.get(side))
            .collect::<Option<Vec<_>>>()?;
        let stack = fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {
                "minecraft:item_model": &model,
                "minecraft:custom_model_data": {"flags": flags, "strings": sides}
            }
        });
        Some(Self {
            model,
            item: fastnbt::to_bytes(&stack).ok()?,
            rotation: [0.0, 0.0, 0.0, 1.0],
            flywheel_axis: None,
            display: ModelDisplay::default(),
        })
    }

    fn chest(entry: &PaletteEntry) -> Option<Self> {
        let material = entry.name.strip_prefix("minecraft:")?;
        let half = entry.properties.get("type")?;
        let angle: f32 = match entry.properties.get("facing")?.as_str() {
            "north" => 180.0,
            "west" => -90.0,
            "east" => 90.0,
            _ => 0.0,
        };
        let (sin, cos) = (angle.to_radians() / 2.0).sin_cos();
        let model = format!("create:moddedmc/parts/{material}/{half}");
        let item = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {"minecraft:item_model": &model},
        }))
        .ok()?;
        Some(Self {
            model,
            item,
            rotation: [0.0, sin, 0.0, cos],
            flywheel_axis: None,
            display: ModelDisplay::default(),
        })
    }
}

impl ContraptionDisplays {
    pub(crate) fn event_source(&self) -> Option<i32> {
        self.blocks.iter().copied().find(|&id| id > 0)
    }

    pub(crate) fn set_carriage(&mut self, axis: u8, angle: f32, scheduled: bool) {
        self.carriage_flywheel = Some((axis, angle));
        self.has_schedule = scheduled;
    }

    pub(crate) fn has_doors(&mut self, blocks: &Blocks) -> bool {
        !self
            .door_panels
            .get_or_insert_with(|| MountedDoor::collect(blocks))
            .is_empty()
    }

    pub(crate) fn control_doors(
        &mut self,
        world: World<'_>,
        blocks: &mut Blocks,
        frame: Frame,
        mode: DoorControl,
        first_movement: bool,
    ) -> bool {
        let doors = self
            .door_panels
            .get_or_insert_with(|| MountedDoor::collect(blocks));
        let mut dirty = false;
        for door in doors {
            let outward = || {
                let [x, _, z] = frame.to_world(door.outward.map(f64::from));
                let [center_x, _, center_z] = frame.to_world([0.0; 3]);
                let [x, z] = [x - center_x, z - center_z];
                if x.abs() > z.abs() {
                    if x > 0.0 { 5 } else { 4 }
                } else if z > 0.0 {
                    3
                } else {
                    2
                }
            };
            let lower = door.halves[0];
            let entry = &blocks.palette[blocks.block_list[lower].palette_index()];
            let open = !blocks.disabled_actors.disables(&entry.name)
                && match mode {
                    DoorControl::All => true,
                    DoorControl::None => false,
                    direction => direction.matches(outward()),
                };
            if (first_movement && open)
                || blocks.block_list[lower].door_requested_open == Some(open)
            {
                continue;
            }
            let changes = sliding_door::is_open(entry) != Some(open);
            if changes {
                let Some(updates) = blocks.set_door_open(door.halves.into_iter(), open) else {
                    continue;
                };
                if (open || !door.showing)
                    && let Some(displays) = BLOCK_DISPLAYS.get()
                {
                    for (index, state) in updates {
                        if let Some(&entity) = self.blocks.get(index) {
                            displays.set_state(world, entity, state);
                        }
                    }
                }
                let face = outward();
                for half in door.halves {
                    let local = blocks.block_list[half]
                        .local_pos()
                        .map(|n| f64::from(n) + 0.5);
                    let [x, y, z] = frame.to_world(local).map(|n| n.floor() as i32);
                    let at = offset(Pos { x, y, z }, FACES[usize::from(face)]);
                    crate::door_control::sync_adjacent(world, at, face_axis(face), open);
                }
                if open && let Some(effects) = EFFECTS.get() {
                    let local = [door.pos.x, door.pos.y, door.pos.z].map(|n| f64::from(n) + 0.5);
                    effects.play_sound(
                        world,
                        frame.to_world(local),
                        "minecraft:block.iron_door.open",
                        SOUND_BLOCKS,
                        0.125,
                        1.0,
                    );
                }
            }
            blocks.block_list[lower].door_requested_open = Some(open);
            dirty = true;
        }
        dirty
    }

    pub fn apply_clicks(&mut self, world: World<'_>, blocks: &mut Blocks) -> bool {
        self.apply_clicks_inner(world, blocks, None, None, None, None)
    }

    pub(crate) fn apply_carriage_clicks(
        &mut self,
        world: World<'_>,
        blocks: &mut Blocks,
        door_toggles: &mut Vec<(Value, bool)>,
        seats: &mut Vec<([i32; 3], i32)>,
        train_cabs: &mut Vec<([i32; 3], i32)>,
    ) -> bool {
        self.apply_clicks_inner(
            world,
            blocks,
            Some(door_toggles),
            Some(seats),
            Some(train_cabs),
            None,
        )
    }

    pub(crate) fn apply_elevator_clicks(
        &mut self,
        world: World<'_>,
        blocks: &mut Blocks,
        pulley: Pos,
        motion: &crate::elevator::ElevatorMotion,
    ) -> bool {
        self.apply_clicks_inner(world, blocks, None, None, None, Some((pulley, motion)))
    }

    pub(crate) fn has_console(&self, display: i32) -> bool {
        self.control_views
            .iter()
            .flatten()
            .any(|control| self.blocks.get(control.index) == Some(&display))
    }

    fn apply_clicks_inner(
        &mut self,
        world: World<'_>,
        blocks: &mut Blocks,
        mut door_toggles: Option<&mut Vec<(Value, bool)>>,
        mut seats: Option<&mut Vec<([i32; 3], i32)>>,
        mut train_cabs: Option<&mut Vec<([i32; 3], i32)>>,
        elevator: Option<(Pos, &crate::elevator::ElevatorMotion)>,
    ) -> bool {
        let (Some(frame), Some(displays)) = (self.frame, BLOCK_DISPLAYS.get()) else {
            return false;
        };
        let mut changed = false;
        for &index in &self.clickable {
            let id = self.blocks[index];
            while let Some(event) = displays.next_click_with_player(world, id) {
                let click = event.click;
                if blocks.first_hit(frame.to_local(click.from), frame.to_local(click.to))
                    != Some(index)
                {
                    continue;
                }
                if let Some(train_cabs) = &mut train_cabs
                    && let Some(block) = blocks.block_list.get(index)
                    && blocks
                        .palette
                        .get(block.palette_index())
                        .is_some_and(|entry| entry.name == crate::trains::controls::ID)
                {
                    if event.player != 0 {
                        train_cabs.push((block.local_pos(), event.player));
                    }
                    continue;
                }
                if let Some(seats) = &mut seats
                    && let Some(block) = blocks.block_list.get(index)
                    && blocks
                        .palette
                        .get(block.palette_index())
                        .is_some_and(|entry| seat::is_seat(&entry.name))
                {
                    if event.player != 0 {
                        seats.push((block.local_pos(), event.player));
                    }
                    continue;
                }
                if let Some((pulley, motion)) = elevator
                    && let Some(control) = self
                        .control_views
                        .iter_mut()
                        .flatten()
                        .find(|control| control.index == index)
                {
                    if event.player != 0 {
                        crate::contraption_controls::floors::open(
                            world,
                            event.player,
                            pulley,
                            id,
                            motion,
                        );
                        control.view.press(world);
                        let local = blocks.block_list[index]
                            .local_pos()
                            .map(|coord| f64::from(coord) + 0.5);
                        crate::contraption_controls::click_sound(
                            world,
                            frame.to_world(local),
                            false,
                        );
                    }
                    continue;
                }
                if let Some((disabled, filter)) = blocks.toggle_actor_controls(index) {
                    let center = blocks.block_list[index]
                        .local_pos()
                        .map(|value| f64::from(value) + 0.5);
                    crate::contraption_controls::click_sound(
                        world,
                        frame.to_world(center),
                        disabled,
                    );
                    if let Some(control) = self
                        .control_views
                        .iter_mut()
                        .flatten()
                        .find(|control| control.index == index)
                    {
                        control.view.press(world);
                    }
                    if event.player != 0
                        && let Some(entities) = crate::ENTITIES.get()
                    {
                        entities.with_entity(world, event.player, |entity| {
                            if let Some(player) = entity.as_player() {
                                player.action_bar(&crate::contraption_controls::status(
                                    filter.as_ref(),
                                    !disabled,
                                ));
                            }
                        });
                    }
                    if let Some(filter) = filter.filter(crate::contraption_controls::is_door_filter)
                        && let Some(toggles) = &mut door_toggles
                    {
                        toggles.push((filter, disabled));
                    }
                    changed = true;
                    continue;
                }
                if let Some((updates, open)) = blocks.toggle_sliding_door(index) {
                    for (part, state) in updates {
                        if open
                            || self
                                .door_panels
                                .iter()
                                .flatten()
                                .all(|door| !door.halves.contains(&part))
                        {
                            displays.set_state(world, self.blocks[part], state);
                        }
                    }
                    if open && let Some(effects) = EFFECTS.get() {
                        effects.play_sound(
                            world,
                            click.player_position.map(|value| value.floor() + 0.5),
                            "minecraft:block.iron_door.open",
                            SOUND_BLOCKS,
                            0.3,
                            0.9 + RandomState::new().hash_one(id) as u32 as f32
                                * (0.1 / 4294967296.0),
                        );
                    }
                    changed = true;
                    continue;
                }
                let Some((state, open)) = blocks.toggle_trapdoor(index) else {
                    continue;
                };
                displays.set_state(world, id, state);
                if let Some(effects) = EFFECTS.get() {
                    let sound = if open {
                        "minecraft:block.wooden_trapdoor.open"
                    } else {
                        "minecraft:block.wooden_trapdoor.close"
                    };
                    let random = RandomState::new().hash_one(id) >> 40;
                    let pitch = 0.9 + random as f32 * (0.1 / 16_777_216.0);
                    effects.play_sound(
                        world,
                        click.player_position.map(|value| value.floor() + 0.5),
                        sound,
                        SOUND_BLOCKS,
                        0.3,
                        pitch,
                    );
                }
                changed = true;
            }
        }
        changed
    }

    pub fn clear(&mut self, world: World<'_>) {
        self.clickable.clear();
        self.frame = None;
        self.windmill_timing = None;
        if let Some(burners) = self.mounted_burners.take() {
            for mut burner in burners {
                burner.clear(world);
            }
        }
        if let Some(rotors) = self.addon_rotors.take() {
            for mut rotor in rotors.into_values() {
                rotor.clear(world);
            }
        }
        if let Some(doors) = self.door_panels.take() {
            for mut door in doors {
                door.panels.clear(world);
            }
        }
        if let Some(displays) = BLOCK_DISPLAYS.get() {
            for id in self.blocks.drain(..).filter(|&id| id != 0) {
                displays.remove(world, id);
            }
        }
        if let Some(shaped) = self.shaped.take() {
            for mut block in shaped.into_values() {
                block.display.clear(world);
            }
        }
        if let Some(blades) = self.saw_blades.take() {
            for (_, _, mut display) in blades {
                display.clear(world);
            }
        }
        if let Some(filters) = self.pipe_filters.take() {
            for filter in filters {
                filter.clear(world);
            }
        }
        if let Some(links) = self.link_frequencies.take() {
            for link in links {
                link.clear(world);
            }
        }
        if let Some(samples) = self.crate_samples.take() {
            for sample in samples {
                sample.clear(world);
            }
        }
        if let Some(fittings) = self.pipe_fittings.take() {
            for fitting in fittings.parts {
                fitting.clear(world);
            }
        }
        if let Some(interfaces) = self.portable_interfaces.take() {
            for mut interface in interfaces {
                interface.clear(world);
            }
        }
        if let Some(depots) = self.depots.take() {
            for (_, mut display) in depots {
                display.clear(world);
            }
        }
        if let Some(cogs) = self.pump_cogs.take() {
            for (_, _, mut display) in cogs {
                display.clear(world);
            }
        }
        if let Some(valves) = self.fluid_valves.take() {
            for valve in valves {
                valve.clear(world);
            }
        }
        if let Some(brackets) = self.brackets.take() {
            for (_, _, mut display) in brackets {
                display.clear(world);
            }
        }
        if let Some(cogs) = self.encased_cogwheels.take() {
            for (_, _, mut parts) in cogs {
                parts.clear(world);
            }
        }
        if let Some(gearshifts) = self.gearshifts.take() {
            for (_, _, mut shafts) in gearshifts {
                shafts.clear(world);
            }
        }
        if let Some(controls) = self.control_views.take() {
            for mut control in controls {
                control.view.clear(world);
            }
        }
        if let Some(belts) = self.belts.take() {
            for (_, inventory) in belts {
                belt_inventory::remove_displays(world, &inventory);
            }
        }
    }

    pub fn show(
        &mut self,
        world: World<'_>,
        blocks: &Blocks,
        transform: StructureTransform,
        translation: [f32; 3],
    ) {
        self.render(world, blocks, transform, translation, false, 1);
    }

    pub(crate) fn show_windmill(
        &mut self,
        world: World<'_>,
        blocks: &Blocks,
        mut transform: StructureTransform,
        step: f32,
    ) {
        if self.blocks.is_empty() {
            self.show(world, blocks, transform, [0.0; 3]);
            return;
        }
        let timing = self.windmill_timing.get_or_insert_with(|| {
            let axis = usize::from(transform.axis);
            let can_interpolate = blocks.breakers.is_empty()
                && self.clickable.is_empty()
                && self.shaped.as_ref().is_none_or(HashMap::is_empty)
                && self.addon_rotors.as_ref().is_none_or(HashMap::is_empty)
                && self.mounted_burners.as_ref().is_none_or(Vec::is_empty)
                && self.belts.as_ref().is_none_or(Vec::is_empty);
            let radius = can_interpolate.then(|| {
                let u = (axis + 1) % 3;
                let v = (axis + 2) % 3;
                blocks.block_list.iter().fold(0.0_f32, |r, block| {
                    let pos = block.local_pos();
                    let x = pos[u].unsigned_abs() as f32 + 0.5;
                    let y = pos[v].unsigned_abs() as f32 + 0.5;
                    r.max(x.hypot(y))
                })
            });
            WindmillDisplayTiming {
                radius,
                ..WindmillDisplayTiming::default()
            }
        });
        let Some(radius) = timing.radius else {
            self.show(world, blocks, transform, [0.0; 3]);
            return;
        };
        let Some(interval) = timing.next(step, radius) else {
            return;
        };
        transform.angle = (transform.angle + step * (interval - 1) as f32) % 360.0;
        self.render(world, blocks, transform, [0.0; 3], false, interval);
    }

    pub(crate) fn show_moving(
        &mut self,
        world: World<'_>,
        blocks: &Blocks,
        transform: StructureTransform,
        translation: [f32; 3],
    ) {
        self.render(world, blocks, transform, translation, true, 1);
    }

    pub(crate) fn animate_docked_doors(
        &mut self,
        world: World<'_>,
        blocks: &Blocks,
        transform: StructureTransform,
        translation: [f32; 3],
    ) {
        self.show_mounted_parts(world, blocks, transform, translation);
        if self
            .door_panels
            .as_ref()
            .is_some_and(|doors| !doors.is_empty())
        {
            self.show_door_panels(world, blocks, transform, translation, false);
        }
    }

    fn show_mounted_parts(
        &mut self,
        world: World<'_>,
        blocks: &Blocks,
        transform: StructureTransform,
        translation: [f32; 3],
    ) {
        let burners = self
            .mounted_burners
            .get_or_insert_with(|| crate::mounted_burners::collect(blocks));
        let axis = self
            .carriage_flywheel
            .filter(|_| self.has_schedule)
            .map(|(axis, _)| axis);
        for burner in burners {
            burner.show(world, transform, translation, axis);
        }
        let rotors = self
            .addon_rotors
            .get_or_insert_with(|| crate::addon_contraption::MountedRotor::collect(blocks));
        if !rotors.is_empty()
            && let Some(time) = world.game_time()
        {
            for rotor in rotors.values_mut() {
                rotor.show(world, transform, translation, time);
            }
        }
    }

    fn show_door_panels(
        &mut self,
        world: World<'_>,
        blocks: &Blocks,
        transform: StructureTransform,
        translation: [f32; 3],
        redraw: bool,
    ) {
        let Some(displays) = BLOCK_DISPLAYS.get() else {
            return;
        };
        let door_panels = self
            .door_panels
            .get_or_insert_with(|| MountedDoor::collect(blocks));
        for door in door_panels {
            let lower = door.halves[0];
            let entry = &blocks.palette[blocks.block_list[lower].palette_index()];
            let open = sliding_door::is_open(entry).unwrap_or(false);
            if !redraw && !door.panels.needs_tick(open) && door.showing == open {
                continue;
            }
            if open || door.panels.needs_tick(false) {
                door.panels.advance(open);
                door.panels.show(world, door.pose, door.pos, |shown| {
                    transform.item_display(shown, translation)
                });
                door.showing = true;
            } else if std::mem::take(&mut door.showing) {
                door.panels.clear(world);
                for half in door.halves {
                    let entry = &blocks.palette[blocks.block_list[half].palette_index()];
                    if let Some(state) = sliding_door::display_state(entry) {
                        displays.set_state(world, self.blocks[half], state);
                    }
                }
                if let Some(effects) = EFFECTS.get() {
                    let local = [door.pos.x, door.pos.y, door.pos.z].map(|n| f64::from(n) + 0.5);
                    let frame = transform.physical_frame(translation);
                    effects.play_sound(
                        world,
                        frame.to_world(local),
                        "minecraft:block.iron_door.close",
                        SOUND_BLOCKS,
                        0.125,
                        1.0,
                    );
                }
            }
        }
    }

    fn render(
        &mut self,
        world: World<'_>,
        blocks: &Blocks,
        transform: StructureTransform,
        translation: [f32; 3],
        moving: bool,
        interpolation: i32,
    ) {
        let Some(displays) = BLOCK_DISPLAYS.get() else {
            return;
        };
        self.show_mounted_parts(world, blocks, transform, translation);
        let shaped = self.shaped.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .enumerate()
                .filter_map(|(i, block)| {
                    let entry = blocks.palette.get(block.palette_index())?;
                    Some((i, ShapedBlockDisplay::new(entry)?))
                })
                .collect()
        });
        let pipe_fittings = self
            .pipe_fittings
            .get_or_insert_with(|| runtime::mounted_fittings(blocks));
        self.blocks.resize(blocks.block_list.len(), 0);
        self.clickable.retain(|&index| index < self.blocks.len());
        for (i, (block, id)) in blocks.block_list.iter().zip(&mut self.blocks).enumerate() {
            if self
                .addon_rotors
                .as_ref()
                .and_then(|rotors| rotors.get(&i))
                .is_some_and(crate::addon_contraption::MountedRotor::replaces_block_display)
            {
                continue;
            }
            if let Some(part) = shaped.get_mut(&i) {
                let mut rotation = part.rotation;
                if let (Some(axis), Some((assembly, angle))) =
                    (part.flywheel_axis, self.carriage_flywheel)
                    && axis != 1
                    && axis != assembly
                {
                    let (sin, cos) = (angle.to_radians() / 2.0).sin_cos();
                    rotation = crate::steam_engine::compose(rotation, [0.0, sin, 0.0, cos]);
                }
                let shown = ItemDisplay {
                    position: block.local_pos().map(|coord| f64::from(coord) + 0.5),
                    rotation,
                    scale: 1.0,
                    context: 0,
                    interpolation: 1,
                };
                part.display.show_stack(
                    world,
                    &part.model,
                    &part.item,
                    &transform.item_display(shown, translation),
                );
                continue;
            }
            let mut shown = transform.block_display(block.local_pos());
            shown.transform_interpolation = interpolation;
            if moving {
                for (position, shift) in shown.position.iter_mut().zip(translation) {
                    *position += f64::from(shift);
                }
                shown.position_interpolation = 1;
            } else {
                for (offset, shift) in shown.translation.iter_mut().zip(translation) {
                    *offset += shift;
                }
            }
            if *id == 0 || !displays.update(world, *id, &shown) {
                self.clickable.remove(&i);
                if let Some(entry) = blocks.palette.get(block.palette_index())
                    && let Some(state) = if sliding_door::is_door(&entry.name) {
                        sliding_door::display_state(entry)
                    } else {
                        pipe_fittings
                            .visual_states
                            .get(&i)
                            .copied()
                            .or_else(|| entry.state())
                    }
                {
                    *id = displays.spawn(world, state, &shown).unwrap_or(0);
                    if (train_trapdoor::is_trapdoor(&entry.name)
                        || (self.carriage_flywheel.is_some()
                            && (seat::is_seat(&entry.name)
                                || entry.name == crate::trains::controls::ID))
                        || sliding_door::is_door(&entry.name)
                        || entry.name == crate::contraption_controls::ID)
                        && displays.enable_use(world, *id)
                    {
                        self.clickable.insert(i);
                    }
                }
            }
        }

        self.show_door_panels(world, blocks, transform, translation, true);
        let brackets = self.brackets.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    let bracket = crate::bracket::Attachment::saved(block.nbt.as_ref()?)?;
                    Some((block.local_pos(), bracket, ModelDisplay::default()))
                })
                .collect()
        });
        for (local, bracket, display) in brackets {
            crate::bracket::render_moved(world, *local, *bracket, display, transform, translation);
        }
        let filters = self.pipe_filters.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    smart_pipe::MountedFilter::capture(
                        block.local_pos(),
                        blocks.palette.get(block.palette_index())?,
                        block.nbt.as_ref()?,
                    )
                })
                .collect()
        });
        for filter in filters {
            filter.show(world, transform, translation, interpolation);
        }
        let links = self.link_frequencies.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    crate::redstone_link::MountedFrequencies::capture(
                        block.local_pos(),
                        blocks.palette.get(block.palette_index())?,
                        block.nbt.as_ref()?,
                    )
                })
                .collect()
        });
        for link in links {
            link.show(world, transform, translation, interpolation);
        }
        let samples = self.crate_samples.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    crate::creative_crate::MountedSample::capture(
                        block.local_pos(),
                        blocks.palette.get(block.palette_index())?,
                        block.nbt.as_ref()?,
                    )
                })
                .collect()
        });
        for sample in samples {
            sample.show(world, transform, translation, interpolation);
        }
        for fitting in &mut self
            .pipe_fittings
            .get_or_insert_with(|| runtime::mounted_fittings(blocks))
            .parts
        {
            fitting.show(world, transform, translation, interpolation);
        }
        let interfaces = self.portable_interfaces.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .enumerate()
                .filter_map(|(index, block)| {
                    crate::portable_interface::Mounted::capture(
                        index,
                        block.local_pos(),
                        blocks.palette.get(block.palette_index())?,
                    )
                })
                .collect()
        });
        for interface in interfaces {
            interface.show(world, transform, translation, interpolation, blocks);
        }
        let depots = self.depots.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .enumerate()
                .filter_map(|(index, block)| {
                    (blocks.palette.get(block.palette_index())?.name == crate::depot::ID)
                        .then_some((index, crate::depot::MountedDisplay::default()))
                })
                .collect()
        });
        for (index, display) in depots {
            if let Some(block) = blocks.block_list.get(*index) {
                display.show(
                    world,
                    block.nbt.as_ref().and_then(|tag| tag.get("HeldItem")),
                    block.local_pos(),
                    interpolation,
                    |shown| transform.item_display(shown, translation),
                );
            }
        }
        let pump_cogs = self.pump_cogs.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    let entry = &blocks.palette[block.palette_index()];
                    (entry.name == PUMP).then_some(())?;
                    Some((block.local_pos(), entry.facing()?, ModelDisplay::default()))
                })
                .collect()
        });
        for (local, face, display) in pump_cogs {
            let cog = ItemDisplay {
                position: local.map(|coord| f64::from(coord) + 0.5),
                rotation: motor_orientation(*face),
                scale: 1.0,
                context: 0,
                interpolation,
            };
            display.show(
                world,
                "create:moddedmc/parts/mechanical_pump/cog",
                &transform.item_display(cog, translation),
            );
        }
        let valves = self.fluid_valves.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    valve::Mounted::capture(
                        block.local_pos(),
                        blocks.palette.get(block.palette_index())?,
                        block.nbt.as_ref()?,
                    )
                })
                .collect()
        });
        for valve in valves {
            valve.show(world, transform, translation, interpolation);
        }
        let cogs = self.encased_cogwheels.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    let cog = crate::encased_cogwheel::from_palette(
                        blocks.palette.get(block.palette_index())?,
                    )?;
                    Some((
                        block.local_pos(),
                        cog,
                        crate::encased_cogwheel::Parts::default(),
                    ))
                })
                .collect()
        });
        for (local, cog, parts) in cogs {
            parts.show(
                world,
                *cog,
                ItemDisplay {
                    position: local.map(|coord| f64::from(coord) + 0.5),
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                    context: 0,
                    interpolation: 1,
                },
                0.0,
                |shown| transform.item_display(shown, translation),
            );
        }
        let gearshifts = self.gearshifts.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    let gear = crate::sequenced_gearshift::from_palette(
                        blocks.palette.get(block.palette_index())?,
                    )?;
                    Some((
                        block.local_pos(),
                        gear,
                        crate::sequenced_gearshift::ShaftHalves::default(),
                    ))
                })
                .collect()
        });
        for (pos, gear, shafts) in gearshifts {
            shafts.show_mounted(
                world,
                *gear,
                ItemDisplay {
                    position: pos.map(|coord| f64::from(coord) + 0.5),
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                    context: 0,
                    interpolation,
                },
                |shown| transform.item_display(shown, translation),
            );
        }
        let controls = self.control_views.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .enumerate()
                .filter_map(|(index, block)| {
                    let entry = blocks.palette.get(block.palette_index())?;
                    if entry.name != crate::contraption_controls::ID {
                        return None;
                    }
                    let control = *states()?.contraption_controls.get(&entry.state()?)?;
                    let data = crate::contraption_controls::Data::decode(block.nbt.as_ref()?)?;
                    Some(crate::contraption_controls::MountedView {
                        index,
                        control,
                        filter: data.filter,
                        view: Default::default(),
                    })
                })
                .collect()
        });
        for crate::contraption_controls::MountedView {
            index,
            control,
            filter,
            view,
        } in controls
        {
            let disabled = blocks.disabled_actors.contains(filter.as_ref());
            view.show(
                world,
                *control,
                (disabled, filter.as_ref()),
                ItemDisplay {
                    position: blocks.block_list[*index]
                        .local_pos()
                        .map(|coord| f64::from(coord) + 0.5),
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                    context: 0,
                    interpolation,
                },
                |shown| transform.item_display(shown, translation),
            );
        }
        if !self.clickable.is_empty() {
            self.frame = Some(transform.physical_frame(translation));
        }
        let (Some(&stacks), Some(&displays)) = (STACKS.get(), DISPLAYS.get()) else {
            return;
        };
        let saw_blades = self.saw_blades.get_or_insert_with(|| {
            blocks
                .breakers
                .iter()
                .enumerate()
                .filter_map(|(index, actor)| {
                    if !actor.saw {
                        return None;
                    }
                    let state = blocks
                        .block_list
                        .iter()
                        .find(|block| block.local_pos() == actor.local)
                        .and_then(|block| blocks.palette[block.palette_index()].state())?;
                    let Kind::Saw(block) = states()?.kind(state)? else {
                        return None;
                    };
                    Some((index, block, ModelDisplay::default()))
                })
                .collect()
        });
        for (index, block, display) in saw_blades {
            let actor = &blocks.breakers[*index];
            let [x, y, z] = actor.local;
            let rpm = if actor.moving { 1.0 } else { 0.0 };
            let (model, mut shown) = saw::blade(Pos { x, y, z }, *block, rpm);
            shown.interpolation = 1;
            display.show(world, model, &transform.item_display(shown, translation));
        }
        let belts = self.belts.get_or_insert_with(|| {
            blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    let entry = blocks.palette.get(block.palette_index())?;
                    if entry.name != BELT {
                        return None;
                    }
                    let Some(Kind::Belt(belt)) = states()?.kind(entry.state()?) else {
                        return None;
                    };
                    let inventory = block.belt_inventory()?;
                    let [x, y, z] = block.local_pos();
                    let Value::Int(length) = *block.nbt.as_ref()?.get("Length")? else {
                        return None;
                    };
                    Some((
                        Chain {
                            pos: Pos { x, y, z },
                            belt,
                            length,
                            speed: 0.0,
                        },
                        inventory,
                    ))
                })
                .collect()
        });
        for (chain, inventory) in belts {
            belt_inventory::render(world, stacks, displays, *chain, inventory, |shown| {
                transform.item_display(shown, translation)
            });
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "PascalCase")]
pub struct PaletteEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) properties: BTreeMap<String, String>,
}

impl PaletteEntry {
    fn can_ride_native_cart(&self, has_nbt: bool) -> bool {
        // Only the plain Contact is a released actor that is entirely a block
        // state. Its elevator variant has separate floor data and is not allowed.
        if self.name == crate::elevator::CONTACT {
            return !has_nbt;
        }
        self.name.starts_with("minecraft:")
            && self.brittle_attachment_face().is_none()
            && !self.is_pane_or_bars()
            && !self.name.ends_with("_wall")
            && !self.name.ends_with("_stairs")
            && !self.name.ends_with("_fence")
            // Native cargo can transport the complete original Barrel, not an arbitrary BE.
            && (!has_nbt || self.name == "minecraft:barrel")
    }

    pub(crate) fn facing(&self) -> Option<u8> {
        let facing = self.properties.get("facing")?;
        DIRECTIONS
            .iter()
            .position(|name| *name == facing)
            .map(|face| face as u8)
    }

    pub(crate) fn brittle_attachment_face(&self) -> Option<u8> {
        if self.name == crate::steam_whistle::ID {
            return if self
                .properties
                .get("wall")
                .is_some_and(|wall| wall == "true")
            {
                self.facing().map(|face| face ^ 1)
            } else {
                Some(1)
            };
        }
        if self.name == crate::steam_whistle::EXTENSION {
            return Some(1);
        }
        if self.name == crate::redstone_link::ID {
            return self.facing();
        }
        if self.name == smart_pipe::ID {
            return smart_pipe::support_face(self);
        }
        if matches!(
            self.name.as_str(),
            "minecraft:bell" | "create:peculiar_bell" | "create:haunted_bell"
        ) {
            return match self.properties.get("attachment")?.as_str() {
                "floor" => Some(1),
                "ceiling" => Some(0),
                "single_wall" | "double_wall" => self.facing().map(|face| face ^ 1),
                _ => None,
            };
        }
        match self.name.strip_prefix("minecraft:")? {
            "torch" | "soul_torch" | "copper_torch" | "redstone_torch" => Some(1),
            "wall_torch"
            | "soul_wall_torch"
            | "copper_wall_torch"
            | "redstone_wall_torch"
            | "ladder" => {
                let facing = self.properties.get("facing")?;
                DIRECTIONS
                    .iter()
                    .position(|direction| *direction == facing)
                    .map(|face| face as u8)
            }
            _ => None,
        }
    }

    fn is_vanilla_waterloggable_building_block(&self) -> bool {
        self.name
            .strip_prefix("minecraft:")
            .and_then(|path| path.rsplit_once('_'))
            .is_some_and(|(_, suffix)| matches!(suffix, "slab" | "stairs" | "wall" | "fence"))
    }

    fn is_pane_or_bars(&self) -> bool {
        if self.name.ends_with("_pane") {
            TAGS.get()
                .is_some_and(|tags| tags.contains("block", "c:glass_panes", &self.name))
        } else if self.name.ends_with("_bars") {
            TAGS.get()
                .is_some_and(|tags| tags.contains("block", "minecraft:bars", &self.name))
        } else {
            false
        }
    }

    fn can_waterlog_on_placement(&self) -> bool {
        matches!(
            self.name.as_str(),
            BELT | drill::ID
                | crate::desk_bell::ID
                | harvester::ID
                | plough::ID
                | controls::ID
                | crate::contraption_controls::ID
                | PIPE
                | GLASS_PIPE
                | PUMP
                | smart_pipe::ID
                | valve::ID
        ) || seat::is_seat(&self.name)
            || bogey::is_bogey(&self.name)
            || decor::is_palette_partial(&self.name)
            || self.name == "minecraft:ladder"
            || crate::mounted_campfires::is_campfire(&self.name)
            || self.is_vanilla_waterloggable_building_block()
            || self.is_pane_or_bars()
            || train_trapdoor::is_trapdoor(&self.name)
            || self.is_mounted_chest()
            || crate::toolbox::blocks().any(|id| id == self.name)
    }

    fn bogey_axis(&self) -> Option<u8> {
        if !bogey::is_bogey(&self.name) {
            return None;
        }
        match self.properties.get("axis")?.as_str() {
            "x" => Some(0),
            "z" => Some(2),
            _ => None,
        }
    }

    pub(crate) fn is_not_supportive(&self, face: u8) -> bool {
        sticker::blocks_attachment(self, face)
            || crate::sail::plane(self) == Some(face_axis(face))
            || matches!(
                self.name.as_str(),
                drill::ID | saw::ID | harvester::ID | plough::ID
            ) && self
                .properties
                .get("facing")
                .is_some_and(|facing| facing == DIRECTIONS[usize::from(face)])
    }

    pub(crate) fn parse(selector: &str) -> Self {
        let (name, properties) = selector
            .strip_suffix(']')
            .and_then(|selector| selector.split_once('['))
            .unwrap_or((selector, ""));
        Self {
            name: name.to_owned(),
            properties: properties
                .split(',')
                .filter_map(|pair| pair.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
        }
    }

    pub fn state(&self) -> Option<u32> {
        let content = CONTENT.get()?;
        if self.properties.is_empty() {
            return content.state(&self.name);
        }
        let mut selector = self.name.clone();
        selector.push('[');
        for (index, (key, value)) in self.properties.iter().enumerate() {
            if index > 0 {
                selector.push(',');
            }
            selector.push_str(key);
            selector.push('=');
            selector.push_str(value);
        }
        selector.push(']');
        content.state(&selector)
    }
    fn is_mounted_chest(&self) -> bool {
        matches!(
            self.name.as_str(),
            "minecraft:chest" | "minecraft:trapped_chest"
        )
    }

    pub(crate) fn is_simple_mounted_storage(&self) -> bool {
        self.is_mounted_chest()
            || self.name == "minecraft:barrel"
            || self
                .name
                .strip_prefix("minecraft:")
                .is_some_and(|id| id.ends_with("shulker_box"))
    }

    fn connected_chest(&self, position: Pos) -> Option<Pos> {
        if !self.is_mounted_chest() {
            return None;
        }
        let clockwise_steps = match self.properties.get("type")?.as_str() {
            "left" => 1,
            "right" => 3,
            _ => return None,
        };
        let horizontal = [2, 5, 3, 4];
        let facing = horizontal.iter().position(|&face| {
            self.properties
                .get("facing")
                .is_some_and(|value| value == DIRECTIONS[face])
        })?;
        Some(offset(
            position,
            FACES[horizontal[(facing + clockwise_steps) % horizontal.len()]],
        ))
    }

    fn has_storage(&self) -> bool {
        self.name == "minecraft:furnace"
            || self.is_simple_mounted_storage()
            || crate::mounted_dispensing::is_dispensing_storage(&self.name)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct StructureBlockInfo {
    pos: i64,
    state: i32,
    #[serde(rename = "Data", default, skip_serializing_if = "Option::is_none")]
    pub nbt: Option<HashMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shapes: Option<Vec<Collider>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    door_requested_open: Option<bool>,
}

impl StructureBlockInfo {
    fn belt_inventory(&self) -> Option<BeltInventory> {
        fastnbt::from_value(self.nbt.as_ref()?.get("Inventory")?).ok()
    }

    pub const fn palette_index(&self) -> usize {
        self.state as usize
    }

    pub const fn local_pos(&self) -> [i32; 3] {
        [
            (self.pos >> 38) as i32,
            (self.pos << 52 >> 52) as i32,
            (self.pos << 26 >> 38) as i32,
        ]
    }
}

impl Contraption {
    fn search_moved_structure(
        bearing: Pos,
        facing: u8,
        world: Option<World<'_>>,
        mut get: impl FnMut(Pos) -> Option<BlockMovement>,
        attachments: impl FnMut(Pos, &PaletteEntry) -> Option<Vec<Pos>>,
    ) -> Option<Self> {
        let anchor = offset(bearing, FACES[usize::from(facing)]);
        let BlockMovement::Movable(entry) = get(anchor)? else {
            return None;
        };
        let (blocks, _) = Blocks::collect_attached(
            anchor,
            world,
            VecDeque::from([(anchor, entry)]),
            HashSet::from([bearing]),
            get,
            attachments,
        )?;
        let axis = usize::from(face_axis(facing));
        let mut along = [0, 0];
        let mut radius_squared = 0;
        for block in &blocks.block_list {
            let local = block.local_pos();
            along[0] = along[0].min(local[axis]);
            along[1] = along[1].max(local[axis] + 1);
            let u = local[(axis + 1) % 3];
            let v = local[(axis + 2) % 3];
            radius_squared = radius_squared.max(u * u + v * v);
        }
        let radius = f64::from(radius_squared).sqrt().ceil();
        let mut bounds = vec![-radius - 1.0; 3];
        bounds.extend([radius + 2.0; 3]);
        bounds[axis] = f64::from(along[0]);
        bounds[axis + 3] = f64::from(along[1]);
        Some(Self {
            anchor: IntArray::new(vec![anchor.x, anchor.y, anchor.z]),
            blocks,
            bounds_front: bounds,
            facing,
            sails: 0,
        })
    }

    pub fn anchor(&self) -> Option<Pos> {
        let [x, y, z] = *self.anchor else {
            return None;
        };
        Some(Pos { x, y, z })
    }
}

fn can_stick(first: &str, second: &str) -> bool {
    const SLIME: &str = "minecraft:slime_block";
    const HONEY: &str = "minecraft:honey_block";
    match (first, second) {
        (SLIME, HONEY) | (HONEY, SLIME) => false,
        (SLIME | HONEY, _) | (_, SLIME | HONEY) => true,
        _ => false,
    }
}

#[derive(Clone, Copy)]
pub struct StructureTransform {
    /// An ordinary train's body pitch in its original assembly axes, before yaw.
    pub incline: Option<(u8, f32)>,
    pub anchor: Pos,
    pub axis: u8,
    pub angle: f32,
}

impl StructureTransform {
    pub(crate) fn physical_frame(self, translation: [f32; 3]) -> Frame {
        let frame = match self.incline {
            Some((axis, pitch)) => Frame::inclined(self.anchor, axis, pitch, self.angle),
            None => Frame::rotating(self.anchor, self.axis, self.angle),
        };
        frame.with_offset(translation.map(f64::from))
    }

    pub(crate) fn item_display(self, mut shown: ItemDisplay, translation: [f32; 3]) -> ItemDisplay {
        if let Some((axis, angle)) = self.incline {
            let local = Self {
                anchor: Pos { x: 0, y: 0, z: 0 },
                axis,
                angle,
                incline: None,
            };
            shown = local.item_display(shown, [0.0; 3]);
        }
        let axis = usize::from(self.axis);
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        let angle = self.angle.to_radians();
        let (sin, cos) = f64::from(angle).sin_cos();
        let mut position = shown.position.map(|n| n - 0.5);
        let (a, b) = (position[u], position[v]);
        position[u] = a * cos - b * sin;
        position[v] = a * sin + b * cos;
        let anchor = [self.anchor.x, self.anchor.y, self.anchor.z];
        shown.position = std::array::from_fn(|i| {
            f64::from(anchor[i]) + 0.5 + position[i] + f64::from(translation[i])
        });
        let (s, c) = (angle * 0.5).sin_cos();
        let rotation = shown.rotation;
        shown.rotation[axis] = c * rotation[axis] + s * rotation[3];
        shown.rotation[u] = c * rotation[u] - s * rotation[v];
        shown.rotation[v] = c * rotation[v] + s * rotation[u];
        shown.rotation[3] = c * rotation[3] - s * rotation[axis];
        shown
    }

    pub(crate) fn quarter_turns(self) -> i32 {
        ((self.angle / 90.0 + 0.5).floor() as i32).rem_euclid(4)
    }

    /// Create snaps the current angle to the nearest quarter-turn on disassembly.
    pub fn apply(self, local: [i32; 3]) -> Pos {
        offset(self.anchor, self.rotate(local))
    }

    fn rotate(self, mut local: [i32; 3]) -> [i32; 3] {
        let u = usize::from((self.axis + 1) % 3);
        let v = usize::from((self.axis + 2) % 3);
        for _ in 0..self.quarter_turns() {
            (local[u], local[v]) = (-local[v], local[u]);
        }
        local
    }

    pub fn rotate_face(self, face: u8) -> u8 {
        let direction = self.rotate(FACES[usize::from(face)]);
        FACES
            .iter()
            .position(|&step| step == direction)
            .map_or(face, |index| index as u8)
    }

    pub fn block_state(self, entry: &PaletteEntry) -> PaletteEntry {
        let mut rotated = entry.clone();
        if crate::portable_interface::is_interface(&entry.name) {
            rotated.properties.remove("connected");
        }
        let turns = self.quarter_turns();
        if self.axis == 1
            && matches!(
                entry.name.as_str(),
                "minecraft:bell" | "create:peculiar_bell" | "create:haunted_bell"
            )
            && rotated
                .properties
                .get("attachment")
                .is_some_and(|value| value == "double_wall")
        {
            rotated
                .properties
                .insert("attachment".into(), "single_wall".into());
        }
        if turns == 0 {
            return rotated;
        }
        if chassis::is_chassis(&entry.name) {
            return chassis::apply_rotation(entry, self).unwrap_or(rotated);
        }
        if entry.name == sticker::ID {
            return sticker::apply_rotation(entry, self).unwrap_or(rotated);
        }
        if let Some(pipe) = smart_pipe::transform(entry, self) {
            return pipe;
        }
        if let Some(valve) = valve::transform(entry, self) {
            return valve;
        }
        if let Some(chain) = crate::chain_drive::transform(entry, self) {
            return chain;
        }
        if let Some(cog) = crate::encased_cogwheel::transform(entry, self) {
            return cog;
        }
        if entry.name == crate::sequenced_gearshift::ID && self.axis != 1 {
            if turns % 2 == 1 {
                let same_axis = rotated
                    .properties
                    .get("axis")
                    .is_some_and(|axis| axis == AXES[usize::from(self.axis)]);
                let vertical = rotated
                    .properties
                    .get("vertical")
                    .is_some_and(|value| value == "true");
                if !same_axis || vertical {
                    rotated
                        .properties
                        .insert("vertical".into(), (!vertical).to_string());
                    if vertical && same_axis {
                        rotated
                            .properties
                            .insert("axis".into(), AXES[usize::from(self.axis ^ 2)].into());
                    }
                }
            }
            return rotated;
        }
        if matches!(entry.name.as_str(), PIPE | ENCASED_PIPE) {
            for (face, direction) in DIRECTIONS.into_iter().enumerate() {
                if let Some(open) = entry.properties.get(direction) {
                    let target = DIRECTIONS[usize::from(self.rotate_face(face as u8))];
                    rotated.properties.insert(target.into(), open.clone());
                }
            }
            return rotated;
        }
        if entry.name == BELT {
            return crate::belt::transform(rotated, self, turns).unwrap_or_else(|| entry.clone());
        }
        if let Some(axis) = rotated.properties.get_mut("axis")
            && let Some(index) = AXES.iter().position(|name| *name == axis)
        {
            let mut step = [0; 3];
            step[index] = 1;
            if let Some(index) = self.rotate(step).iter().position(|&step| step != 0) {
                *axis = AXES[index].to_owned();
            }
        }
        if self.axis != 1
            && turns == 2
            && entry.name.ends_with("_slab")
            && let Some(slab_type) = rotated.properties.get_mut("type")
        {
            match slab_type.as_str() {
                "bottom" => *slab_type = "top".into(),
                "top" => *slab_type = "bottom".into(),
                _ => {}
            }
        }
        let Some(mut face) = entry.facing() else {
            return rotated;
        };
        let stair = entry.name.ends_with("_stairs");
        if matches!(entry.name.as_str(), PUMP | crate::desk_bell::ID)
            || crate::portable_interface::is_interface(&entry.name)
        {
            face = self.rotate_face(face);
        } else if self.axis == 1 || (turns == 2 && !stair) {
            if self.axis == 1 || face_axis(face) != self.axis {
                let rotated_face =
                    StructureTransform { axis: 1, ..self }.rotate(FACES[usize::from(face)]);
                if let Some(index) = FACES.iter().position(|&step| step == rotated_face) {
                    face = index as u8;
                }
            }
        } else if stair && let Some(half) = rotated.properties.get_mut("half") {
            let mut bottom = half == "bottom";
            if face_axis(face) != self.axis {
                // StructureTransform.transformStairs iterates Rotation.ordinal() clockwise steps.
                for _ in 0..(4 - turns) {
                    if positive(face) ^ bottom ^ (face_axis(face) == 2) {
                        bottom = !bottom;
                    } else {
                        face ^= 1;
                    }
                }
            } else if turns == 2 {
                bottom = !bottom;
            }
            *half = if bottom { "bottom" } else { "top" }.to_owned();
        }
        rotated
            .properties
            .insert("facing".into(), DIRECTIONS[usize::from(face)].into());
        rotated
    }

    pub fn block_display(self, local: [i32; 3]) -> moddedmc_api::block_displays::BlockDisplay {
        let axis = usize::from(self.axis);
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        let radians = self.angle.to_radians();
        let (sin, cos) = radians.sin_cos();
        let (half_sin, half_cos) = (radians * 0.5).sin_cos();
        let mut rotation = [0.0, 0.0, 0.0, half_cos];
        rotation[axis] = half_sin;
        let mut translation = local.map(|c| c as f32 - 0.5);
        if let Some((pitch_axis, pitch)) = self.incline {
            let local_pitch =
                crate::steam_engine::spin(usize::from(pitch_axis), pitch.to_radians());
            translation = crate::steam_engine::rotate_vector(local_pitch, translation);
            rotation = crate::steam_engine::compose(rotation, local_pitch);
        }
        let [a, b] = [translation[u], translation[v]];
        translation[u] = a * cos - b * sin;
        translation[v] = a * sin + b * cos;
        moddedmc_api::block_displays::BlockDisplay {
            position: [self.anchor.x, self.anchor.y, self.anchor.z].map(|n| f64::from(n) + 0.5),
            translation,
            rotation,
            scale: [1.0; 3],
            transform_interpolation: 1,
            position_interpolation: 0,
            brightness: -1,
        }
    }
}

#[cfg(test)]
mod inclined_frame_tests {
    use super::*;

    #[test]
    fn mounted_model_nozzle_and_inverse_hit_ray_share_the_inclined_carriage_pose() {
        let close = |a: [f64; 3], b: [f64; 3]| {
            assert!(
                (0..3).all(|i| (a[i] - b[i]).abs() < 1.0e-5),
                "{a:?} vs {b:?}"
            );
        };
        for (pitch_axis, pitch, yaw) in [(2, -19.0, 0.0), (0, 19.0, 83.0), (2, 19.0, -91.0)] {
            let transform = StructureTransform {
                anchor: Pos { x: 2, y: 6, z: -4 },
                incline: Some((pitch_axis, pitch)),
                axis: 1,
                angle: yaw,
            };
            let local = [5, 1, 2];
            let center = local.map(|v| f64::from(v) + 0.5);
            let frame = transform.physical_frame([0.0; 3]);
            let model = transform.block_display(local);
            let half = crate::steam_engine::rotate_vector(model.rotation, [0.5; 3]);
            let shown = std::array::from_fn(|i| {
                model.position[i] + f64::from(model.translation[i] + half[i])
            });
            close(shown, frame.to_world(center));
            close(frame.to_local(shown), center);
            let attached = transform.item_display(
                ItemDisplay {
                    position: center,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                    context: 0,
                    interpolation: 1,
                },
                [0.0; 3],
            );
            close(attached.position, shown);
            for face in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
                let nozzle = frame.to_world_direction(face);
                close(
                    crate::steam_engine::rotate_vector(model.rotation, face.map(|v| v as f32))
                        .map(f64::from),
                    nozzle,
                );
                close(
                    crate::steam_engine::rotate_vector(attached.rotation, face.map(|v| v as f32))
                        .map(f64::from),
                    nozzle,
                );
            }
        }
    }
}

#[cfg(test)]
mod mounted_mail_tests {
    use super::*;

    fn item(id: &str, count: i32) -> Value {
        Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ]))
    }

    fn container(name: &str, nbt: HashMap<String, Value>) -> Blocks {
        let mut blocks = Blocks::default();
        blocks
            .push(
                Pos { x: 0, y: 0, z: 0 },
                PaletteEntry::parse(name),
                &mut HashMap::new(),
            )
            .nbt = Some(nbt);
        blocks
    }

    #[test]
    fn loaded_barrel_and_colored_shulker_keep_unrelated_physical_cargo() {
        let package = item("create:cardboard_package_12x12", 1);
        for name in ["minecraft:barrel", "minecraft:blue_shulker_box"] {
            let Value::Compound(mut keeper) = item("minecraft:gold_ingot", 4) else {
                unreachable!()
            };
            keeper.insert("Slot".into(), Value::Byte(26));
            let before =
                HashMap::from([("Items".into(), Value::List(vec![Value::Compound(keeper)]))]);
            let mut body = container(name, before.clone());
            assert!(body.insert_mail(&package));
            assert!(
                body.any_mail(|mail| crate::processing_recipes::item_id(mail)
                    == Some("create:cardboard_package_12x12"))
            );
            body.unload_mail(|_| false);
            assert!(body.any_mail(|_| true));
            let mut calls = 0;
            body.unload_mail(|mail| {
                calls += 1;
                assert_eq!(mail, &package);
                true
            });
            assert_eq!(calls, 1);
            assert_eq!(body.block_list[0].nbt.as_ref(), Some(&before));
        }
    }

    #[test]
    fn failed_delivery_names_the_lowest_actual_slot_even_when_nbt_is_out_of_order() {
        let mut addressed = Vec::new();
        for (slot, address) in [(12i8, "Later slot"), (1, "First slot")] {
            let mut stack = item("create:cardboard_package_12x12", 1);
            crate::logistics_package::set_address(&mut stack, address).unwrap();
            if let Value::Compound(fields) = &mut stack {
                fields.insert("Slot".into(), Value::Byte(slot));
            }
            addressed.push(stack);
        }
        let mut tag = HashMap::from([("Items".into(), Value::List(addressed))]);
        assert_eq!(
            container("minecraft:barrel", tag.clone())
                .first_mail_address()
                .as_deref(),
            Some("First slot")
        );
        tag.insert(
            "LootTable".into(),
            Value::String("minecraft:chests/simple_dungeon".into()),
        );
        assert!(
            container("minecraft:barrel", tag)
                .first_mail_address()
                .is_none()
        );
    }

    #[test]
    fn unresolved_loot_full_and_duplicate_slots_never_change_mail_custody() {
        let package = item("create:cardboard_package_12x12", 1);
        let stacked = item("create:cardboard_package_12x12", 2);
        let Value::Compound(contents) = package.clone() else {
            unreachable!()
        };
        let slotted = |slot| {
            let mut fields = contents.clone();
            fields.insert("Slot".into(), Value::Byte(slot));
            Value::Compound(fields)
        };
        let opaque = HashMap::from([(
            "LootTable".into(),
            Value::String("minecraft:chests/simple_dungeon".into()),
        )]);
        let full = HashMap::from([("Items".into(), Value::List((0..27).map(slotted).collect()))]);
        let malformed =
            HashMap::from([("Items".into(), Value::List(vec![slotted(2), slotted(2)]))]);
        for (preimage, visible) in [(opaque, false), (full, true), (malformed, false)] {
            let mut body = container("minecraft:barrel", preimage.clone());
            assert!(!body.insert_mail(&package));
            assert!(!body.insert_mail(&stacked));
            assert_eq!(body.any_mail(|_| true), visible);
            body.unload_mail(|_| false);
            assert_eq!(body.block_list[0].nbt.as_ref(), Some(&preimage));
        }
    }
}

//! Loaded fluid cells and scheduled ticks for drop-in mods.

use moddedmc_api::abi::{self, Pos, Sink, Str, WorldRef};
use moddedmc_api::services::fluid_handlers::{
    PLAN_VERSION, PlanTable, ResourceTable, Table, TankVisit,
};
use pumpkin_data::{
    Block, BlockDirection, BlockState, BlockStateId, HorizontalFacingExt,
    block_properties::{WaterCauldronLikeProperties, blocks_movement},
    content::{fluid_at_state, fluid_family},
    fluid::Fluid,
};
use pumpkin_util::math::{boundingbox::BoundingBox, position::BlockPos, vector3::Vector3};
use pumpkin_util::resource_location::ToResourceLocation;
use pumpkin_world::tick::TickPriority;
use pumpkin_world::world::BlockFlags;
use std::ffi::c_void;

use crate::content::{block_pos, world};

/// `Shapes.EPSILON`.
const EPSILON: f64 = 1.0e-7;

pub static FLUID_HANDLERS: ResourceTable = ResourceTable {
    base: Table {
        size: size_of::<ResourceTable>(),
        query: query_tanks,
        transfer: transfer_fluid,
    },
    query_resources,
};

pub static MIXED_FLUID_TRANSFER: abi::MixedFluidTransferV1 = abi::MixedFluidTransferV1 {
    size: size_of::<abi::MixedFluidTransferV1>(),
    compare: compare_mixed,
};

pub static FLUID_PROVIDER_PLANS: abi::MixedFluidTransferV2 = abi::MixedFluidTransferV2 {
    base: abi::MixedFluidTransferV1 {
        size: size_of::<abi::MixedFluidTransferV2>(),
        compare: compare_mixed,
    },
    plan: plan_provider_exchange,
};

pub static PLAYER_FLUID_TRANSFER: abi::MixedFluidTransferV3 = abi::MixedFluidTransferV3 {
    base: abi::MixedFluidTransferV2 {
        base: abi::MixedFluidTransferV1 {
            size: size_of::<abi::MixedFluidTransferV3>(),
            compare: compare_mixed,
        },
        plan: plan_provider_exchange,
    },
    compare_player,
};

unsafe extern "C" fn compare_player(
    raw: WorldRef,
    actor: abi::EntityRef,
    edit: *const abi::PlayerFluidCell,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
) -> bool {
    use pumpkin_core::block::registry::{JournaledPlacementCell, player_block_allowed};
    use pumpkin_core::entity::EntityBase;
    // SAFETY: the ABI supplies borrowed world, entity, and fluid edit handles.
    let (Some(world), Some(player), Some(edit)) = (unsafe {
        (
            world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            edit.as_ref(),
        )
    }) else {
        return false;
    };
    if edit.fluid.len == 0 || edit.fluid.len > 1024 || edit.fluid.ptr.is_null() {
        return false;
    }
    // SAFETY: the caller borrows the resource ID until this function returns.
    let id = unsafe { edit.fluid.str() };
    let Some(fluid) = registered_fluid(id) else {
        return false;
    };
    let pos = block_pos(edit.position);
    let Some(before) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    if before.as_u32() != edit.state
        || !std::ptr::eq(world, player.world().as_ref())
        || !player.may_build()
        || !crate::lock(&world.worldborder).contains_block(edit.position.x, edit.position.z)
        || world.is_in_spawn_protection(player, &pos)
        || !player_block_allowed(world, player, pos, before, edit.insert)
    {
        return false;
    }
    let Some(after) = player_fluid_state(before, fluid, id, edit.insert) else {
        return false;
    };
    let evaporates =
        edit.insert && fluid.matches_type(&Fluid::WATER) && world.dimension.water_evaporates;
    let cell = (!evaporates).then_some(JournaledPlacementCell {
        position: pos,
        before,
        after,
        entity: None,
    });
    // SAFETY: the caller lends the slot array until return, and the cell is validated above.
    if !unsafe {
        crate::player_transactions::compare_player_plain_cell(raw, actor, slots, count, cell)
    } {
        return false;
    }
    if edit.insert && !evaporates && !Fluid::fluid_state_of(after).1.is_empty {
        let flowing = fluid.to_flowing();
        let delay = flowing.flow_in(world.dimension.fast_lava).tick_delay;
        world.schedule_fluid_tick(flowing, pos, delay, TickPriority::Normal);
    }
    true
}

fn player_fluid_state(
    before: BlockStateId,
    fluid: &Fluid,
    id: &str,
    insert: bool,
) -> Option<BlockStateId> {
    let state = before.to_state();
    if state.has_block_entity() {
        return None;
    }
    if fluid.matches_type(&Fluid::WATER)
        && state.is_waterlogged() != insert
        && let Some(after) = before.to_block().set_waterlogged(before, insert)
    {
        return (before != after).then_some(after);
    }
    if insert && (state.is_air() || state.is_liquid()) {
        let (existing, contents) = Fluid::fluid_state_of(before);
        if contents.is_empty || !contents.is_source && fluid.matches_type(existing) {
            return Some(fluid.default_state().block_state_id);
        }
        return None;
    }
    exact_world_transfer(before, id, BUCKET, insert)
}

unsafe extern "C" fn plan_provider_exchange(
    raw: WorldRef,
    edit: *const abi::FluidProviderEdit,
    out: Sink,
) -> bool {
    // SAFETY: these descriptors are borrowed by the caller until return.
    let (Some(world), Some(edit)) = (unsafe { world(raw) }, unsafe { edit.as_ref() }) else {
        return false;
    };
    if edit.face >= 6
        || edit.amount == 0
        || edit.incarnation == 0
        || edit.expected.len == 0
        || edit.expected.len > abi::MAX_BLOCK_ENTITY_BYTES
        || edit.expected.ptr.is_null()
        || edit.fluid.ptr.is_null()
        || edit.fluid.len == 0
        || edit.fluid.len > 1024
        || edit.components.len > abi::MAX_STACK_BYTES
        || (edit.components.len != 0 && edit.components.ptr.is_null())
    {
        return false;
    }
    let Some(state) = world.get_block_state_id_if_loaded(&block_pos(edit.position)) else {
        return false;
    };
    if state.as_u32() != edit.state {
        return false;
    }
    let Some(bytes) = provider_postimage(state, edit) else {
        return false;
    };
    // SAFETY: the caller lends this sink and bytes are live until it returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

fn provider_postimage(state: BlockStateId, edit: &abi::FluidProviderEdit) -> Option<Vec<u8>> {
    let table = plan_provider(state.to_block())?;
    let mut plan = crate::containers::PlannedEntity::default();
    let sink = Sink {
        ctx: (&raw mut plan).cast(),
        put: crate::containers::collect_plan,
    };
    // SAFETY: callers validate the borrowed descriptor lengths and pointers.
    let accepted = unsafe {
        (table.plan)(
            edit.state,
            edit.face,
            edit.expected,
            edit.fluid,
            edit.components,
            edit.amount,
            edit.insert,
            sink,
        )
    };
    (accepted && !plan.invalid).then_some(plan.bytes).flatten()
}

fn plan_provider(block: &Block) -> Option<&'static PlanTable> {
    let owner = crate::content::block_owner(block)?;
    let raw = crate::services::lookup(&format!("{owner}:fluid_transfer_plan"), PLAN_VERSION);
    // SAFETY: published service tables have an immutable readable size header.
    if raw.is_null() || unsafe { raw.cast::<usize>().read() } < size_of::<PlanTable>() {
        return None;
    }
    // SAFETY: the owner-scoped service name identifies this size-checked table.
    unsafe { raw.cast::<PlanTable>().as_ref() }
}

fn exact_world_transfer(
    state: BlockStateId,
    id: &str,
    amount: u32,
    insert: bool,
) -> Option<BlockStateId> {
    // Filling a flowing cell requires a block-added fluid callback, which
    // the journal cannot replay. Only cauldron fills and source drains are
    // admitted until scheduled fluid placement is itself journaled.
    if insert
        && !matches!(
            state.to_block().name,
            "cauldron" | "water_cauldron" | "lava_cauldron"
        )
    {
        return None;
    }
    let (_, stored) = world_tank(state)?;
    let (next, accepted) = if let Some((fluid, _)) = fluid_at_state(state) {
        native_transfer(fluid, stored, id, amount, insert)?
    } else {
        vanilla_transfer(state, id, amount, insert)?
    };
    (accepted == amount && amount != 0).then_some(next)
}

#[cfg(test)]
#[test]
fn mixed_world_fluid_requires_exact_representable_amounts() {
    let empty = Block::CAULDRON.default_state.id;
    let one = water_level(1);
    let two = water_level(2);
    let full = water_level(3);
    assert_eq!(exact_world_transfer(empty, WATER, 333, true), Some(one));
    assert_eq!(exact_world_transfer(empty, WATER, 334, true), None);
    assert_eq!(exact_world_transfer(two, WATER, 334, true), Some(full));
    assert_eq!(exact_world_transfer(full, WATER, 334, false), Some(two));
    assert_eq!(exact_world_transfer(full, WATER, 333, false), None);
    assert_eq!(exact_world_transfer(full, LAVA, 1000, false), None);
    assert_eq!(exact_world_transfer(full, WATER, 1, true), None);
    assert_eq!(
        exact_world_transfer(Block::WATER.default_state.id, WATER, 1000, false),
        Some(BlockStateId::AIR)
    );
    assert_eq!(
        exact_world_transfer(Block::WATER.default_state.id, WATER, 1000, true),
        None
    );
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
unsafe extern "C" fn compare_mixed(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    expected_state: u32,
    incarnation: u64,
    expected_entity: Str,
    fluid: Str,
    components: Str,
    amount: u32,
    insert: bool,
    entities: *const abi::ContentEntityEdit,
    count: usize,
) -> bool {
    use crate::menu_checkpoint::transfer::block::{
        decode_participant, settle_content_entities, settle_placement,
    };
    let max = abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - usize::from(incarnation != 0);
    if raw.is_null()
        || entities.is_null()
        || !(1..=max).contains(&count)
        || face >= 6
        || amount == 0
        || fluid.len == 0
        || fluid.len > 1024
        || fluid.ptr.is_null()
        || components.len > abi::MAX_STACK_BYTES
        || (components.len != 0 && components.ptr.is_null())
        || expected_entity.len > abi::MAX_BLOCK_ENTITY_BYTES
        || (expected_entity.len != 0 && expected_entity.ptr.is_null())
    {
        return false;
    }
    // SAFETY: all descriptors are borrowed for this synchronous call.
    let (Some(world), id, entities) = (unsafe {
        (
            world(raw),
            fluid.str(),
            std::slice::from_raw_parts(entities, count),
        )
    }) else {
        return false;
    };
    if id.is_empty() || !id.contains(':') {
        return false;
    }
    let Some(state) = world.get_block_state_id_if_loaded(&block_pos(pos)) else {
        return false;
    };
    if state.as_u32() != expected_state {
        return false;
    }
    let Some(mut cells) = entities
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if !cells
        .iter()
        .any(|cell| cell.expected.entity.as_ref() != Some(&cell.replacement))
    {
        return false;
    }
    if world_tank(state).is_some() {
        if incarnation != 0 || expected_entity.len != 0 || components.len != 0 {
            return false;
        }
        let Some(next) = exact_world_transfer(state, id, amount, insert) else {
            return false;
        };
        let Ok(changes) = settle_placement(world, &cells, block_pos(pos), state, next) else {
            return false;
        };
        for change in changes {
            change.publish(world);
        }
        return true;
    }
    if incarnation == 0 || expected_entity.len == 0 {
        return false;
    }
    let edit = abi::FluidProviderEdit {
        position: pos,
        face,
        state: expected_state,
        incarnation,
        expected: expected_entity,
        fluid,
        components,
        amount,
        insert,
    };
    let Some(bytes) = provider_postimage(state, &edit) else {
        return false;
    };
    let Some(provider) = decode_participant(&abi::ContentEntityEdit {
        position: pos,
        state: expected_state,
        incarnation,
        expected: expected_entity,
        replacement: Str::new(&bytes),
    }) else {
        return false;
    };
    if provider.expected.entity.as_ref() == Some(&provider.replacement) {
        return false;
    }
    cells.push(provider);
    settle_content_entities(world, &cells).is_ok()
}

const WATER: &str = "minecraft:water";
const LAVA: &str = "minecraft:lava";
const BUCKET: u32 = 1000;
const LEVELS: [u32; 4] = [0, 333, 666, BUCKET];

fn provider(owner: &str) -> Option<&'static Table> {
    let raw = crate::services::lookup(&format!("{owner}:fluid_handlers"), 1);
    // SAFETY: registered service tables are immutable, process-lifetime C
    // tables with a readable size header; the name identifies this layout.
    if raw.is_null() || unsafe { raw.cast::<usize>().read() } < size_of::<Table>() {
        return None;
    }
    // SAFETY: the complete table was size-checked above.
    unsafe { raw.cast::<Table>().as_ref() }
}

fn vanilla_tank(state: BlockStateId) -> Option<(&'static str, u32)> {
    let block = state.to_block();
    match block.name {
        "water_cauldron" => {
            let level = usize::from(WaterCauldronLikeProperties::from_state_id(state).level);
            Some((WATER, *LEVELS.get(level)?))
        }
        "lava_cauldron" => Some((LAVA, BUCKET)),
        "water" if state == Block::WATER.default_state.id => Some((WATER, BUCKET)),
        "lava" if state == Block::LAVA.default_state.id => Some((LAVA, BUCKET)),
        "cauldron" | "water" | "lava" => Some(("", 0)),
        _ => None,
    }
}

fn world_tank(state: BlockStateId) -> Option<(&'static str, u32)> {
    if let Some((fluid, state)) = fluid_at_state(state) {
        let family = fluid_family(fluid.id)?;
        return Some(if state.is_source {
            (family.source.name, BUCKET)
        } else {
            ("", 0)
        });
    }
    vanilla_tank(state)
}

fn native_transfer(
    fluid: &Fluid,
    amount: u32,
    requested_fluid: &str,
    requested: u32,
    insert: bool,
) -> Option<(BlockStateId, u32)> {
    let source = fluid_family(fluid.id)?.source;
    if requested_fluid != source.name || requested < BUCKET {
        return None;
    }
    match (insert, amount) {
        (true, 0) => Some((source.default_state().block_state_id, BUCKET)),
        (false, BUCKET) => Some((BlockStateId::AIR, BUCKET)),
        _ => None,
    }
}

fn water_level(level: usize) -> BlockStateId {
    if level == 0 {
        return Block::CAULDRON.default_state.id;
    }
    let mut properties = WaterCauldronLikeProperties::default(&Block::WATER_CAULDRON);
    properties.level = u8::try_from(level).unwrap_or(3);
    properties.to_state_id(&Block::WATER_CAULDRON)
}

/// Select only changes representable by a vanilla block state. In particular,
/// a bucket source and lava cauldron cannot store fractional buckets.
fn vanilla_transfer(
    state: BlockStateId,
    fluid: &str,
    requested: u32,
    insert: bool,
) -> Option<(BlockStateId, u32)> {
    let (current, amount) = vanilla_tank(state)?;
    if (!current.is_empty() && current != fluid) || requested == 0 {
        return None;
    }
    match state.to_block().name {
        "cauldron" | "water_cauldron" if fluid == WATER => {
            let (level, next) = if insert {
                LEVELS
                    .iter()
                    .copied()
                    .enumerate()
                    .rev()
                    .find(|(_, next)| *next > amount && *next - amount <= requested)?
            } else {
                LEVELS
                    .iter()
                    .copied()
                    .enumerate()
                    .find(|(_, next)| *next < amount && amount - *next <= requested)?
            };
            Some((water_level(level), amount.abs_diff(next)))
        }
        "cauldron" if fluid == LAVA && insert && requested >= BUCKET => {
            Some((Block::LAVA_CAULDRON.default_state.id, BUCKET))
        }
        "lava_cauldron" if !insert && requested >= BUCKET => {
            Some((Block::CAULDRON.default_state.id, BUCKET))
        }
        "water" | "lava" if requested >= BUCKET => {
            let block = state.to_block();
            let expected = if block.name == "water" { WATER } else { LAVA };
            if fluid != expected {
                return None;
            }
            if insert && amount == 0 {
                Some((block.default_state.id, BUCKET))
            } else if !insert && amount == BUCKET {
                Some((Block::AIR.default_state.id, BUCKET))
            } else {
                None
            }
        }
        _ => None,
    }
}

unsafe extern "C" fn query_tanks(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut c_void,
    visit: TankVisit,
) -> bool {
    if face >= 6 {
        return false;
    }
    // SAFETY: world and visitor context are borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(state) = world.get_block_state_id_if_loaded(&block_pos(pos)) else {
        return false;
    };
    if let Some((id, amount)) = world_tank(state) {
        // SAFETY: the fluid id and visitor context are live for this call.
        unsafe { visit(ctx, Str::from(id), amount, BUCKET) };
        return true;
    }
    let Some(owner) = crate::content::block_owner(state.to_block()) else {
        return false;
    };
    // SAFETY: the loaded block and all borrowed callback arguments are live.
    unsafe { query_provider(owner, raw, pos, face, ctx, visit) }
}

unsafe fn query_provider(
    owner: &str,
    raw: WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut c_void,
    visit: TankVisit,
) -> bool {
    provider(owner).is_some_and(|table| {
        // SAFETY: all arguments are forwarded for the synchronous provider call.
        unsafe { (table.query)(raw, pos, face, ctx, visit) }
    })
}

unsafe extern "C" fn query_resources(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut c_void,
    visit: moddedmc_api::services::item_fluid::Visit,
) -> bool {
    if face >= 6 {
        return false;
    }
    // SAFETY: the world is borrowed for this synchronous query.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(state) = world.get_block_state_id_if_loaded(&block_pos(pos)) else {
        return false;
    };
    if let Some((id, amount)) = world_tank(state) {
        // SAFETY: the visitor arguments live for this call.
        unsafe { visit(ctx, Str::from(id), Str::new(&[]), amount, BUCKET) };
        return true;
    }
    let Some(owner) = crate::content::block_owner(state.to_block()) else {
        return false;
    };
    let table = crate::services::lookup(&format!("{owner}:fluid_handlers"), 1);
    // SAFETY: registered service tables are immutable process-lifetime C tables.
    if table.is_null() || unsafe { table.cast::<usize>().read() } < size_of::<ResourceTable>() {
        return false;
    }
    // SAFETY: the extended table was size-checked and the visitor is borrowed.
    unsafe { ((*table.cast::<ResourceTable>()).query_resources)(raw, pos, face, ctx, visit) }
}

unsafe extern "C" fn transfer_fluid(
    raw: WorldRef,
    pos: Pos,
    face: u8,
    fluid: Str,
    requested: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    if face >= 6 || requested == 0 || fluid.len == 0 || fluid.len > 1024 {
        return 0;
    }
    // SAFETY: world and fluid id are borrowed for this call.
    let (Some(world), id) = (unsafe { world(raw) }, unsafe { fluid.str() }) else {
        return 0;
    };
    if id.is_empty() {
        return 0;
    }
    let Some(state) = world.get_block_state_id_if_loaded(&block_pos(pos)) else {
        return 0;
    };
    if let Some((_, amount)) = world_tank(state) {
        let transfer = if let Some((fluid, _)) = fluid_at_state(state) {
            native_transfer(fluid, amount, id, requested, insert)
        } else {
            vanilla_transfer(state, id, requested, insert)
        };
        let Some((next, accepted)) = transfer else {
            return 0;
        };
        if simulate {
            return accepted;
        }
        return crate::content::shared(world).map_or(0, |world| {
            commit_vanilla(&world, pos, state, next, accepted)
        });
    }
    let Some(owner) = crate::content::block_owner(state.to_block()) else {
        return 0;
    };
    // SAFETY: the loaded block and all borrowed callback arguments are live.
    unsafe { transfer_provider(owner, raw, pos, face, fluid, requested, insert, simulate) }
}

#[allow(clippy::too_many_arguments)]
unsafe fn transfer_provider(
    owner: &str,
    raw: WorldRef,
    pos: Pos,
    face: u8,
    fluid: Str,
    requested: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    provider(owner).map_or(0, |table| {
        // SAFETY: all arguments are forwarded for the synchronous provider call.
        let accepted =
            unsafe { (table.transfer)(raw, pos, face, fluid, requested, insert, simulate) };
        if accepted <= requested { accepted } else { 0 }
    })
}

fn commit_vanilla(
    world: &std::sync::Arc<pumpkin_core::world::World>,
    pos: Pos,
    expected: BlockStateId,
    next: BlockStateId,
    amount: u32,
) -> u32 {
    if world
        .set_block_state_if(
            &block_pos(pos),
            next,
            BlockFlags::NOTIFY_ALL | BlockFlags::SKIP_DROPS,
            |current| current == expected,
        )
        .is_some()
    {
        amount
    } else {
        0
    }
}

pub static FLUID_WORLD: abi::FluidWorldV1Placement = abi::FluidWorldV1Placement {
    base: abi::FluidWorldV1BucketVaporize {
        base: abi::FluidWorldV1Contact {
            base: abi::FluidWorldV1Native {
                base: FLUID_WORLD_GEOMETRY,
                register: crate::content::register_native_fluid,
                definition: crate::content::native_fluid_definition,
            },
            source_outline: crate::content::source_outline,
            volume,
        },
        set_bucket_vaporize: crate::content::set_fluid_bucket_vaporize,
    },
    register_v2: crate::content::register_native_fluid_v2,
    definition_v2: crate::content::native_fluid_definition_v2,
    place: place_native_fluid,
};

const FLUID_WORLD_GEOMETRY: abi::FluidWorldV1Geometry = abi::FluidWorldV1Geometry {
    base: abi::FluidWorldV1Registration {
        base: abi::FluidWorldV1Registry {
            base: abi::FluidWorldV1Flow {
                base: abi::FluidWorldV1TickControl {
                    base: abi::FluidWorldV1 {
                        size: size_of::<abi::FluidWorldV1Placement>(),
                        inspect,
                        schedule_tick,
                        would_regenerate_source,
                        water_evaporates,
                    },
                    clear_ticks,
                },
                velocity,
            },
            registry_id,
            registry_name,
        },
        register_pair: crate::content::register_fluid_pair,
        identity: crate::content::fluid_identity,
    },
    heights,
    clip,
};

unsafe extern "C" fn place_native_fluid(
    raw: WorldRef,
    id: Str,
    pos: Pos,
    amount: u32,
    source: u8,
    simulate: bool,
    out: *mut abi::NativeFluidPlacementOutcome,
) -> bool {
    // SAFETY: the world and output are borrowed for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    // SAFETY: the fluid identifier is borrowed for this call.
    let id = unsafe { id.str() };
    let Some(fluid) = Fluid::from_registry_key(id) else {
        return false;
    };
    if source == abi::NATIVE_FLUID_SOURCE_PLAYER_BUCKET {
        *out = abi::NativeFluidPlacementOutcome {
            status: abi::NATIVE_FLUID_OUTCOME_REFUSED,
            amount: 0,
        };
        return true;
    }
    let source = match source {
        abi::NATIVE_FLUID_SOURCE_DISPENSER => {
            pumpkin_core::item::items::bucket::NativeFluidPlacementSource::Dispenser
        }
        abi::NATIVE_FLUID_SOURCE_API => {
            pumpkin_core::item::items::bucket::NativeFluidPlacementSource::Api
        }
        _ => return false,
    };
    let Some(world) = crate::content::shared(world) else {
        return false;
    };
    let result = pumpkin_core::item::items::bucket::place_native_fluid(
        &world,
        fluid,
        block_pos(pos),
        amount,
        source,
        None,
        simulate,
    );
    let status = match result.status {
        pumpkin_core::item::items::bucket::NativeFluidPlacementStatus::Placed => {
            abi::NATIVE_FLUID_OUTCOME_PLACED
        }
        pumpkin_core::item::items::bucket::NativeFluidPlacementStatus::Handled => {
            abi::NATIVE_FLUID_OUTCOME_HANDLED
        }
        pumpkin_core::item::items::bucket::NativeFluidPlacementStatus::Refused => {
            abi::NATIVE_FLUID_OUTCOME_REFUSED
        }
    };
    *out = abi::NativeFluidPlacementOutcome {
        status,
        amount: result.amount,
    };
    true
}

fn loaded_heights(world: &pumpkin_core::world::World, pos: Pos) -> Option<abi::FluidHeights> {
    let pos = block_pos(pos);
    let (fluid, state) = Fluid::fluid_state_of(world.get_block_state_id_if_loaded(&pos)?);
    if state.is_empty {
        return Some(abi::FluidHeights::default());
    }
    let above = pos.up();
    // Match get_fluid_height without fetching unloaded terrain.
    let same_above = if world.is_in_height_limit(above.0.y) {
        fluid.matches_type(Fluid::of_block_state(
            world.get_block_state_id_if_loaded(&above)?,
        ))
    } else {
        false
    };
    Some(abi::FluidHeights {
        own: state.height,
        height: if same_above { 1.0 } else { state.height },
    })
}

pub fn outline_hit(
    world: &pumpkin_core::world::World,
    pos: &BlockPos,
    state: BlockStateId,
    from: Vector3<f64>,
    to: Vector3<f64>,
) -> Option<pumpkin_world::clip::BlockHitResult> {
    use pumpkin_world::clip::{BlockHitResult, intersects_aabb_with_hit};

    if Fluid::fluid_state_of(state).1.is_empty {
        return None;
    }
    let height = loaded_heights(world, crate::native::pos(*pos))?.height;
    let min = pos.0.to_f64();
    let max = min + Vector3::new(1.0, f64::from(height), 1.0);
    let delta = to - from;
    if delta.length_squared() < EPSILON {
        return None;
    }
    let probe = from + delta * 0.001;
    if BoundingBox::new(min, max).contains(probe) {
        let face = pumpkin_data::BlockDirection::get_nearest(-delta.x, -delta.y, -delta.z);
        return Some(BlockHitResult::hit(probe, face, *pos, true));
    }
    let (_, face, location, _) = intersects_aabb_with_hit(from, to, min, max)?;
    Some(BlockHitResult::hit(location, face, *pos, false))
}

unsafe extern "C" fn heights(raw: WorldRef, pos: Pos, out: *mut abi::FluidHeights) -> bool {
    // SAFETY: the world is borrowed for the call.
    let (Some(world), false) = (unsafe { world(raw) }, out.is_null()) else {
        return false;
    };
    let Some(heights) = loaded_heights(world, pos) else {
        return false;
    };
    // SAFETY: the caller supplies a live, aligned output pointer.
    unsafe { out.write(heights) };
    true
}

fn clip_shape(pos: Pos, height: f32, from: abi::Vec3, to: abi::Vec3) -> Option<abi::Vec3> {
    if height <= 0.0 || !from.0.into_iter().chain(to.0).all(f64::is_finite) {
        return None;
    }
    let [x, y, z] = from.0;
    let from = Vector3::new(x, y, z);
    let [x, y, z] = to.0;
    let to = Vector3::new(x, y, z);
    let delta = to - from;
    if delta.length_squared() < EPSILON {
        return None;
    }
    let origin = Vector3::new(f64::from(pos.x), f64::from(pos.y), f64::from(pos.z));
    let bounds = BoundingBox::new(origin, origin + Vector3::new(1.0, f64::from(height), 1.0));
    // Vanilla VoxelShape.clip first probes slightly along the ray for an inside hit.
    let probe = from + delta * 0.001;
    let hit = if bounds.contains(probe) {
        probe
    } else {
        bounds.clip(from, to)?
    };
    Some(abi::Vec3([hit.x, hit.y, hit.z]))
}

unsafe extern "C" fn clip(
    raw: WorldRef,
    pos: Pos,
    from: abi::Vec3,
    to: abi::Vec3,
    out: *mut abi::Vec3,
) -> bool {
    // SAFETY: the world is borrowed for the call.
    let (Some(world), false) = (unsafe { world(raw) }, out.is_null()) else {
        return false;
    };
    let Some(hit) =
        loaded_heights(world, pos).and_then(|heights| clip_shape(pos, heights.height, from, to))
    else {
        return false;
    };
    // SAFETY: the caller supplies a live, aligned output pointer.
    unsafe { out.write(hit) };
    true
}

/// The caller has already validated the segment and observed the loaded state.
pub fn clip_source(
    world: &pumpkin_core::world::World,
    pos: &BlockPos,
    state: BlockStateId,
    from: Vector3<f64>,
    to: Vector3<f64>,
) -> Option<pumpkin_world::clip::BlockHitResult> {
    use pumpkin_world::clip::{BlockHitResult, intersects_aabb_with_hit};

    let (_, fluid) = Fluid::fluid_state_of(state);
    if !fluid.is_source || fluid.is_empty {
        return None;
    }
    let height = loaded_heights(world, crate::native::pos(*pos))?.height;
    let min = pos.0.to_f64();
    let max = min.add_raw(1.0, f64::from(height), 1.0);
    let delta = to - from;
    let probe = from + delta * 0.001;
    let bounds = BoundingBox::new(min, max);
    if bounds.contains(probe) {
        let face = BlockDirection::get_nearest(-delta.x, -delta.y, -delta.z);
        return Some(BlockHitResult::hit(probe, face, *pos, true));
    }
    let (_, face, point, inside) = intersects_aabb_with_hit(from, to, min, max)?;
    Some(BlockHitResult::hit(point, face, *pos, inside))
}

fn contact_cells(bounds: abi::CollisionBox) -> Option<([i32; 3], [i32; 3])> {
    if !bounds
        .min
        .into_iter()
        .zip(bounds.max)
        .all(|(min, max)| min < max && min >= -30_000_000.0 && max <= 30_000_000.0)
    {
        return None;
    }
    let start = bounds.min.map(|min| min.floor() as i32);
    let end = bounds.max.map(|max| max.ceil() as i32);
    let count: i64 = start
        .into_iter()
        .zip(end)
        .try_fold(1i64, |total, (start, end)| {
            total.checked_mul(i64::from(end - start))
        })?;
    (count <= 4096).then_some((start, end))
}

fn fluid_volume(
    world: &pumpkin_core::world::World,
    fluid: &Fluid,
    bounds: abi::CollisionBox,
) -> Option<f64> {
    let ([x0, y0, z0], [x1, y1, z1]) = contact_cells(bounds)?;
    let mut volume = 0.0;
    for y in (y0..y1).filter(|y| world.is_in_height_limit(*y)) {
        for x in x0..x1 {
            for z in z0..z1 {
                let pos = Pos { x, y, z };
                let id = world.get_block_state_id_if_loaded(&block_pos(pos))?;
                let (candidate, state) = Fluid::fluid_state_of(id);
                if !state.is_empty && candidate.matches_type(fluid) {
                    let height = loaded_heights(world, pos)?.height;
                    let from = [f64::from(x), f64::from(y), f64::from(z)];
                    let extents = [1.0, f64::from(height), 1.0];
                    volume += (0..3)
                        .map(|axis| {
                            (bounds.max[axis].min(from[axis] + extents[axis])
                                - bounds.min[axis].max(from[axis]))
                            .max(0.0)
                        })
                        .product::<f64>();
                }
            }
        }
    }
    Some(volume)
}

unsafe extern "C" fn volume(
    raw: WorldRef,
    fluid: Str,
    bounds: abi::CollisionBox,
    out: *mut f64,
) -> bool {
    // SAFETY: the world, fluid id and output are borrowed for this call.
    let (Some(world), Some(out)) = (unsafe { world(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    if fluid.len == 0 || fluid.len > 1024 || fluid.ptr.is_null() {
        return false;
    }
    // SAFETY: the caller lends the identifier for the call.
    let Some(result) = registered_fluid(unsafe { fluid.str() })
        .and_then(|fluid| fluid_volume(world, fluid, bounds))
    else {
        return false;
    };
    *out = result;
    true
}

unsafe extern "C" fn registry_id(name: Str) -> i32 {
    // SAFETY: the caller lends the identifier for the call.
    let name = unsafe { name.str() };
    if !name.contains(':') {
        return -1;
    }
    Fluid::from_registry_key(name).map_or(-1, |fluid| i32::from(fluid.id))
}

unsafe extern "C" fn registry_name(id: u32, out: Sink) -> bool {
    let Some(fluid) = u16::try_from(id).ok().and_then(Fluid::from_id) else {
        return false;
    };
    let name = fluid.to_resource_location();
    // SAFETY: the identifier is borrowed by the synchronous sink.
    unsafe { (out.put)(out.ctx, 0, Str::from(name.as_str())) };
    true
}

unsafe extern "C" fn velocity(raw: WorldRef, pos: Pos, out: *mut abi::Vec3) -> bool {
    // SAFETY: the world is borrowed for the call.
    let (Some(world), false) = (unsafe { world(raw) }, out.is_null()) else {
        return false;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return false;
    }
    let (fluid, state) = world.get_fluid_and_fluid_state(&pos);
    let flow = if state.is_empty {
        [0.0; 3]
    } else {
        let flow = world.get_fluid_velocity(pos, fluid, &state);
        [flow.x, flow.y, flow.z]
    };
    // SAFETY: the caller supplies a live, aligned output pointer.
    unsafe { out.write(abi::Vec3(flow)) };
    true
}

unsafe extern "C" fn clear_ticks(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the world is borrowed for the call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    world
        .level
        .read_chunk_sync(&pos.chunk_position(), |chunk| {
            chunk.fluid_ticks.clear_area(&pos, &pos.add(1, 1, 1));
        })
        .is_some()
}

unsafe extern "C" fn inspect(
    raw: WorldRef,
    pos: Pos,
    result: *mut abi::FluidCell,
    out: Sink,
) -> bool {
    // SAFETY: the world is borrowed for the call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let pos = block_pos(pos);
    let Some(id) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    if result.is_null() {
        return false;
    }
    let block = id.to_block();
    let state = BlockState::from_id(id);
    let (fluid, fluid_state) = world.get_fluid_and_fluid_state(&pos);
    let mut flags = 0;
    if state.replaceable() {
        flags |= abi::FLUID_REPLACEABLE;
    }
    if block.has_property("waterlogged")
        || pumpkin_data::content::state(id.as_u32())
            .is_some_and(|entry| entry.properties.contains_key("waterlogged"))
    {
        flags |= abi::FLUID_HAS_WATERLOGGED;
    }
    if state.is_waterlogged() {
        flags |= abi::FLUID_WATERLOGGED;
    }
    if fluid_state.is_source {
        flags |= abi::FLUID_SOURCE;
    }
    if state.is_liquid() {
        flags |= abi::FLUID_LIQUID_BLOCK;
    }
    if blocks_movement(state, block.id) {
        flags |= abi::FLUID_BLOCKS_MOTION;
    }
    if !fluid_state.is_empty {
        let still = if fluid.matches_type(&Fluid::WATER) {
            &Fluid::WATER
        } else if fluid.matches_type(&Fluid::LAVA) {
            &Fluid::LAVA
        } else {
            fluid_family(fluid.id).map_or(fluid, |family| family.source)
        };
        let id = still.to_resource_location();
        // SAFETY: the id is borrowed by this synchronous sink call.
        unsafe { (out.put)(out.ctx, 0, Str::from(id.as_str())) };
    }
    // SAFETY: the caller supplies a live, aligned output pointer.
    unsafe {
        result.write(abi::FluidCell {
            state: id.as_u32(),
            flags,
        });
    };
    true
}

fn registered_fluid(name: &str) -> Option<&'static Fluid> {
    if !name.contains(':') {
        return None;
    }
    Fluid::from_registry_key(name).filter(|fluid| fluid.id != Fluid::EMPTY.id)
}

unsafe extern "C" fn schedule_tick(raw: WorldRef, pos: Pos, name: Str, delay: u32) -> bool {
    // SAFETY: world and fluid name are borrowed for the call.
    let (Some(world), Some(fluid)) = (
        unsafe { world(raw) },
        registered_fluid(unsafe { name.str() }),
    ) else {
        return false;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return false;
    }
    let fluid = fluid.to_flowing();
    let delay = if delay == abi::DEFAULT_FLUID_TICK_DELAY {
        fluid.flow_in(world.dimension.fast_lava).tick_delay
    } else {
        let Ok(delay) = u8::try_from(delay) else {
            return false;
        };
        delay
    };
    world.schedule_fluid_tick(fluid, pos, delay, TickPriority::Normal);
    true
}

/// The horizontal collision face of a neighbor against an empty liquid shape.
fn seals_face(state: &BlockState, pos: &BlockPos, direction: BlockDirection) -> bool {
    let mut slices = Vec::new();
    for shape in state.get_block_collision_shapes_at(pos) {
        let (min, max) = (shape.min, shape.max);
        let (normal, edge, a, b) = match direction {
            BlockDirection::North => (min.z, 0.0, [min.x, max.x], [min.y, max.y]),
            BlockDirection::South => (max.z, 1.0, [min.x, max.x], [min.y, max.y]),
            BlockDirection::West => (min.x, 0.0, [min.z, max.z], [min.y, max.y]),
            BlockDirection::East => (max.x, 1.0, [min.z, max.z], [min.y, max.y]),
            _ => return false,
        };
        if (normal - edge).abs() >= EPSILON {
            continue;
        }
        if a[0] <= 0.0 && a[1] >= 1.0 && b[0] <= 0.0 && b[1] >= 1.0 {
            return true;
        }
        slices.push((a, b));
    }
    if slices.is_empty() {
        return false;
    }
    let mut edges = vec![0.0, 1.0];
    for (a, _) in &slices {
        edges.extend(a.map(|value| value.clamp(0.0, 1.0)));
    }
    edges.sort_by(f64::total_cmp);
    slices.sort_by(|(_, a), (_, b)| a[0].total_cmp(&b[0]));
    edges.windows(2).all(|pair| {
        let (low, high) = (pair[0], pair[1]);
        if high <= low {
            return true;
        }
        let mut covered: f64 = 0.0;
        for (a, b) in &slices {
            if a[0] <= low && a[1] >= high {
                if b[0] > covered {
                    break;
                }
                covered = covered.max(b[1]);
            }
        }
        covered >= 1.0
    })
}

/// Source conversion branch of Java 26.3 FlowingFluid.getNewLiquid. The hypothetical block
/// is a flowing liquid with an empty collision shape.
unsafe extern "C" fn would_regenerate_source(raw: WorldRef, pos: Pos, name: Str) -> i32 {
    // SAFETY: world and fluid name are borrowed for the call.
    let (Some(world), Some(fluid)) = (
        unsafe { world(raw) },
        registered_fluid(unsafe { name.str() }),
    ) else {
        return -1;
    };
    let pos = block_pos(pos);
    if world.get_block_state_id_if_loaded(&pos).is_none() {
        return -1;
    }
    let info = world.level_info.load();
    let rules = &info.game_rules;
    let conversion = if fluid.matches_type(&Fluid::WATER) {
        rules.water_source_conversion
    } else if fluid.matches_type(&Fluid::LAVA) {
        rules.lava_source_conversion
    } else {
        fluid_family(fluid.id).is_some_and(|family| family.source_conversion)
    };
    if !conversion {
        return 0;
    }
    let mut sources = 0;
    let mut unavailable = 0;
    for facing in BlockDirection::horizontal_worldgen() {
        let direction = facing.to_block_direction();
        let neighbor = pos.offset(direction.to_offset());
        let Some(id) = world.get_block_state_id_if_loaded(&neighbor) else {
            unavailable += 1;
            continue;
        };
        let (other, state) = world.get_fluid_and_fluid_state(&neighbor);
        if state.is_source
            && fluid.matches_type(other)
            && !seals_face(BlockState::from_id(id), &neighbor, direction.opposite())
        {
            sources += 1;
        }
    }
    if sources + unavailable < 2 {
        return 0;
    }
    let below = pos.down();
    let Some(id) = world.get_block_state_id_if_loaded(&below) else {
        return -1;
    };
    let (other, state) = world.get_fluid_and_fluid_state(&below);
    if !(BlockState::from_id(id).is_solid() || state.is_source && fluid.matches_type(other)) {
        return 0;
    }
    if sources >= 2 { 1 } else { -1 }
}

unsafe extern "C" fn water_evaporates(raw: WorldRef, pos: Pos) -> bool {
    // SAFETY: the world is borrowed for this call.
    unsafe { world(raw) }.is_some_and(|world| {
        world.dimension.water_evaporates
            && world
                .get_block_state_id_if_loaded(&block_pos(pos))
                .is_some()
    })
}

#[cfg(test)]
mod handler_tests {
    use super::*;
    use pumpkin_config::world::LevelConfig;
    use pumpkin_core::{block::registry::default_registry, world::World};
    use pumpkin_data::dimension::Dimension;
    use pumpkin_util::{math::vector2::Vector2, world_seed::Seed};
    use pumpkin_world::{chunk::ChunkData, level::Level, world_info::LevelData};
    use std::sync::{Arc, Mutex, Weak};

    #[test]
    fn fluid_registry_ids_round_trip() {
        unsafe extern "C" fn collect(ctx: *mut c_void, _: u64, name: Str) {
            // SAFETY: the test supplies a live String and a borrowed identifier.
            unsafe { *ctx.cast::<String>() = name.str().to_owned() };
        }
        for (name, fluid) in [
            ("minecraft:empty", &Fluid::EMPTY),
            ("minecraft:water", &Fluid::WATER),
            ("minecraft:flowing_water", &Fluid::FLOWING_WATER),
            ("minecraft:lava", &Fluid::LAVA),
            ("minecraft:flowing_lava", &Fluid::FLOWING_LAVA),
        ] {
            let mut out = String::new();
            let sink = Sink {
                ctx: (&raw mut out).cast(),
                put: collect,
            };
            // SAFETY: the identifier and sink are borrowed for these calls.
            unsafe {
                assert_eq!(
                    (FLUID_WORLD_GEOMETRY.base.base.registry_id)(Str::from(name)),
                    i32::from(fluid.id)
                );
                assert!((FLUID_WORLD_GEOMETRY.base.base.registry_name)(
                    u32::from(fluid.id),
                    sink
                ));
            };
            assert_eq!(out, name);
        }
        let mut out = String::new();
        let sink = Sink {
            ctx: (&raw mut out).cast(),
            put: collect,
        };
        // SAFETY: the identifier and sink are borrowed for these calls.
        unsafe {
            assert_eq!(
                (FLUID_WORLD_GEOMETRY.base.base.registry_id)(Str::from("minecraft:missing")),
                -1
            );
            assert_eq!(
                (FLUID_WORLD_GEOMETRY.base.base.registry_id)(Str::from("missing:water")),
                -1
            );
            assert!(!(FLUID_WORLD_GEOMETRY.base.base.registry_name)(
                u32::MAX,
                sink
            ));
        };
        assert!(out.is_empty());
    }

    #[tokio::test]
    async fn vanilla_fluid_heights_and_surface_clip() -> std::io::Result<()> {
        use pumpkin_data::block_properties::WaterLikeProperties;

        let folder = std::env::temp_dir().join(format!("moddedmc-fluid-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::OVERWORLD.clone();
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.clone(),
                0,
                dimension.clone(),
            ),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            default_registry(),
            Weak::new(),
        );
        let pos = Pos { x: 8, y: 64, z: 8 };
        let chunk = ChunkData::empty_sync(0, 0);
        for (x, level) in [(8, 0), (9, 1), (10, 8), (12, 4), (15, 7)] {
            let id = WaterLikeProperties { level }.to_state_id(&Block::WATER);
            chunk.set_block_absolute_y(x, 64, 8, id);
        }
        chunk.set_block_absolute_y(8, 65, 8, Block::AIR.default_state.id);
        chunk.set_block_absolute_y(9, 65, 8, Block::WATER.default_state.id);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        for (x, own, height) in [(8, 8u8, 8u8), (9, 7, 9), (10, 8, 8), (12, 4, 4), (15, 1, 1)] {
            let pos = Pos { x, ..pos };
            let heights =
                loaded_heights(&world, pos).ok_or_else(|| std::io::Error::other("loaded fluid"))?;
            assert!((heights.own - f32::from(own) / 9.0).abs() < f32::EPSILON);
            assert!((heights.height - f32::from(height) / 9.0).abs() < f32::EPSILON);
            let x = f64::from(x) + 0.5;
            let hit = clip_shape(
                pos,
                heights.height,
                abi::Vec3([x, 66.0, 8.5]),
                abi::Vec3([x, 64.0, 8.5]),
            )
            .ok_or_else(|| std::io::Error::other("expected surface hit"))?;
            assert!((hit.0[1] - (64.0 + f64::from(heights.height))).abs() < EPSILON);
            if height != 9 {
                let mut outline = abi::OutlineHit::default();
                // SAFETY: the world and output remain live for the trace.
                assert!(unsafe {
                    (crate::content::WORLD.outline_with_fluids)(
                        std::ptr::from_ref(world.as_ref()).cast(),
                        abi::Vec3([x, 66.0, 8.5]),
                        abi::Vec3([x, 63.0, 8.5]),
                        &raw mut outline,
                    )
                });
                assert!(outline.hit);
                assert_eq!(outline.face, BlockDirection::Up as u8);
                assert!(
                    (outline.location.0[1] - (64.0 + f64::from(heights.height))).abs() < EPSILON
                );
            }
        }
        let world_ref = std::ptr::from_ref(world.as_ref()).cast();
        let mut hit = abi::OutlineHit::default();
        for (x, expected) in [(8.5, true), (9.5, false)] {
            // SAFETY: the world and output live for the call.
            assert!(unsafe {
                (FLUID_WORLD.base.base.source_outline)(
                    world_ref,
                    abi::Vec3([x, 64.95, 8.5]),
                    abi::Vec3([x, 64.1, 8.5]),
                    &raw mut hit,
                )
            });
            assert_eq!(hit.hit, expected);
            if expected {
                assert_eq!(hit.face, BlockDirection::Up.to_index());
                assert!((hit.location.0[1] - (64.0 + f64::from(8.0f32 / 9.0))).abs() < EPSILON);
            }
        }
        let mut bounds = abi::CollisionBox {
            min: [12.25, 64.25, 8.5],
            max: [12.75, 64.75, 9.0],
        };
        let expected = (f64::from(4.0f32 / 9.0) - 0.25) * 0.25;
        assert_eq!(fluid_volume(&world, &Fluid::WATER, bounds), Some(expected));
        assert_eq!(fluid_volume(&world, &Fluid::LAVA, bounds), Some(0.0));
        bounds.min[1] = 64.5;
        assert_eq!(fluid_volume(&world, &Fluid::WATER, bounds), Some(0.0));
        bounds.max[0] = 16.25;
        assert_eq!(fluid_volume(&world, &Fluid::WATER, bounds), None);
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(folder)
    }

    #[tokio::test]
    async fn cauldron_insert_extract_preserves_fluid_and_preimage() -> std::io::Result<()> {
        let folder = std::env::temp_dir().join(format!("moddedmc-fluid-{}", uuid::Uuid::new_v4()));
        let dimension = Dimension::OVERWORLD.clone();
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.clone(),
                0,
                dimension.clone(),
            ),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            default_registry(),
            Weak::new(),
        );
        let pos = Pos { x: 8, y: 64, z: 8 };
        let empty = Block::CAULDRON.default_state.id;
        let chunk = ChunkData::empty_sync(0, 0);
        chunk.set_block_absolute_y(8, 64, 8, empty);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        let (filled, accepted) = vanilla_transfer(empty, WATER, 700, true)
            .ok_or_else(|| std::io::Error::other("expected cauldron fill"))?;
        assert_eq!(accepted, 666);
        assert_eq!(
            world.get_block_state_id_if_loaded(&block_pos(pos)),
            Some(empty)
        );
        assert_eq!(commit_vanilla(&world, pos, empty, filled, accepted), 666);
        assert_eq!(vanilla_tank(filled), Some((WATER, 666)));
        assert!(vanilla_transfer(filled, LAVA, 1000, true).is_none());
        let (next, extracted) = vanilla_transfer(filled, WATER, 1000, false)
            .ok_or_else(|| std::io::Error::other("expected cauldron drain"))?;
        assert_eq!(extracted, 666);
        assert_eq!(next, empty);
        assert_eq!(commit_vanilla(&world, pos, empty, filled, accepted), 0);
        assert_eq!(commit_vanilla(&world, pos, filled, next, extracted), 666);
        assert_eq!(
            world.get_block_state_id_if_loaded(&block_pos(pos)),
            Some(empty)
        );
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(folder)
    }

    static MOD_TANK: Mutex<u32> = Mutex::new(0);
    const OIL: &str = "fluid_test:oil";
    unsafe extern "C" fn mod_query(
        _: WorldRef,
        _: Pos,
        face: u8,
        ctx: *mut c_void,
        visit: TankVisit,
    ) -> bool {
        if face != 1 {
            return false;
        }
        let amount = *crate::lock(&MOD_TANK);
        // SAFETY: the query supplied a live visitor and context.
        unsafe {
            visit(
                ctx,
                Str::from(if amount == 0 { "" } else { OIL }),
                amount,
                2000,
            );
        };
        true
    }
    unsafe extern "C" fn mod_transfer(
        _: WorldRef,
        _: Pos,
        face: u8,
        fluid: Str,
        requested: u32,
        insert: bool,
        simulate: bool,
    ) -> u32 {
        // SAFETY: the caller lends the fluid id.
        if face != 1 || unsafe { fluid.str() } != OIL {
            return 0;
        }
        let mut stored = crate::lock(&MOD_TANK);
        let accepted = requested.min(if insert { 2000 - *stored } else { *stored });
        if !simulate {
            if insert {
                *stored += accepted;
            } else {
                *stored -= accepted;
            }
        }
        accepted
    }
    static TEST_TABLE: Table = Table {
        size: size_of::<Table>(),
        query: mod_query,
        transfer: mod_transfer,
    };
    unsafe extern "C" fn collect_test(ctx: *mut c_void, fluid: Str, amount: u32, capacity: u32) {
        // SAFETY: the test supplies a live tuple and borrowed fluid id.
        unsafe { *ctx.cast::<(String, u32, u32)>() = (fluid.str().to_owned(), amount, capacity) };
    }

    #[test]
    fn published_mod_tank_routes_sided_transfers_and_simulation() {
        crate::services::commit(vec![crate::services::Registration {
            name: "fluid_test:fluid_handlers".into(),
            version: 1,
            table: (&raw const TEST_TABLE) as usize,
        }]);
        let pos = Pos::default();
        let owner = "fluid_test";
        let raw = std::ptr::null();
        let mut tank = (String::new(), 0u32, 0u32);
        let ctx = (&raw mut tank).cast();
        // SAFETY: the test provider ignores the world and all other arguments are live.
        unsafe {
            assert!(!query_provider(owner, raw, pos, 0, ctx, collect_test));
            assert!(query_provider(owner, raw, pos, 1, ctx, collect_test));
            assert_eq!(tank, (String::new(), 0, 2000));
            assert_eq!(
                transfer_provider(owner, raw, pos, 1, Str::from(OIL), 3000, true, true),
                2000
            );
            assert_eq!(*crate::lock(&MOD_TANK), 0);
            assert_eq!(
                transfer_provider(owner, raw, pos, 1, Str::from(OIL), 3000, true, false),
                2000
            );
            assert!(query_provider(owner, raw, pos, 1, ctx, collect_test));
            assert_eq!(tank, (OIL.into(), 2000, 2000));
            assert_eq!(
                transfer_provider(owner, raw, pos, 0, Str::from(OIL), 500, false, false),
                0
            );
            assert_eq!(
                transfer_provider(owner, raw, pos, 1, Str::from(WATER), 500, false, false),
                0
            );
            assert_eq!(
                transfer_provider(owner, raw, pos, 1, Str::from(OIL), 500, false, true),
                500
            );
            assert_eq!(*crate::lock(&MOD_TANK), 2000);
            assert_eq!(
                transfer_provider(owner, raw, pos, 1, Str::from(OIL), 500, false, false),
                500
            );
            assert!(query_provider(owner, raw, pos, 1, ctx, collect_test));
            assert_eq!(tank, (OIL.into(), 1500, 2000));
        }
    }
}

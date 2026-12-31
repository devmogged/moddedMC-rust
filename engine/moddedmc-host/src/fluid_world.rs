//! Loaded fluid cells and scheduled ticks for drop-in mods.

pub mod archive_bucket;
mod linked_cauldron;
pub mod live_provider;
pub mod stock_view;
pub use linked_cauldron::{
    LINKED_FLUID_TRANSFER, LINKED_FLUID_TRANSFER_V3, LINKED_FLUID_TRANSFER_V4,
    LINKED_FLUID_TRANSFER_V5, LINKED_FLUID_TRANSFER_V6,
};
pub use live_provider::TABLE as LIVE_PROVIDER_TRANSFER;

use moddedmc_api::abi::{self, Pos, Sink, Str, WorldRef};
use moddedmc_api::services::fluid_handlers::{
    PLAN_VERSION, PlanTable, ResourceTable, Table, TankVisit,
};
use pumpkin_core::block::entities::campfire::CampfireBlockEntity;
use pumpkin_core::item::items::bucket::{
    BucketWaterlogging, bucket_can_replace, bucket_waterlogging,
};
use pumpkin_data::{
    Block, BlockDirection, BlockState, BlockStateId, HorizontalFacingExt,
    block_properties::{
        DoubleBlockHalf, TallSeagrassLikeProperties, WaterCauldronLikeProperties, blocks_movement,
    },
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

pub static SOURCE_PLACEMENT: abi::MixedFluidTransferV4 =
    source_placement(size_of::<abi::MixedFluidTransferV4>());
pub static MACHINE_SOURCE_PLACEMENT: abi::MixedFluidTransferV5 = abi::MixedFluidTransferV5 {
    base: source_placement(size_of::<abi::MixedFluidTransferV5>()),
    place_machine_source: place_source::<true>,
};

const fn source_placement(size: usize) -> abi::MixedFluidTransferV4 {
    abi::MixedFluidTransferV4 {
        base: abi::MixedFluidTransferV3 {
            base: abi::MixedFluidTransferV2 {
                base: abi::MixedFluidTransferV1 {
                    size,
                    compare: compare_mixed,
                },
                plan: plan_provider_exchange,
            },
            compare_player,
        },
        place_source: place_source::<false>,
    }
}

fn machine_waterlogging(before: BlockStateId) -> Option<BucketWaterlogging> {
    // Campfires use a native checkpoint which preserves their live cooking
    // state. Other block entities are not valid destinations for this plan.
    if (before.to_state().has_block_entity() && !CampfireBlockEntity::is_campfire(before))
        || pumpkin_core::world::is_protected_cell(before)
    {
        return None;
    }
    bucket_waterlogging(before).filter(|fill| {
        fill.state != before
            && fill.state.is_waterlogged()
            && fill.state.to_block().id == before.to_block().id
    })
}

/// Fabric checks the *fluid state* of the existing cell. A waterlogged
/// candle or a submerged plant is already a full source of a different
/// physical block; neither water nor lava may harvest or replace it.
fn contains_source(before: BlockStateId) -> bool {
    let (fluid, state) = Fluid::fluid_state_of(before);
    fluid.id != Fluid::EMPTY.id && state.is_source
}

/// Ordinary native registered source placement is deliberately limited to
/// loaded air or the same actual non-falling flowing fluid. No custom
/// displacement, retained/waterlogged block, callback or block entity.
fn registered_machine_transition(before: BlockStateId, after: BlockStateId) -> bool {
    let Some((fluid, state)) = fluid_at_state(after) else {
        return false;
    };
    if !state.is_source
        || state.block_state_id != after
        || crate::content::ordinary_native_machine_source(fluid.name) != Some(after)
        || before.to_state().has_block_entity()
        || pumpkin_core::world::is_protected_cell(before)
    {
        return false;
    }
    if before.to_state().is_air() {
        return true;
    }
    fluid_at_state(before).is_some_and(|(old, flow)| {
        before.to_state().is_liquid()
            && !flow.is_source
            && !flow.falling
            && flow.block_state_id == before
            && fluid.matches_type(old)
    })
}

/// Only rederive transitions the machine could actually have paid for.
pub fn admitted_machine_source(before: BlockStateId, after: BlockStateId) -> bool {
    if contains_source(before) {
        return false;
    }
    if fluid_at_state(after).is_some() {
        return registered_machine_transition(before, after);
    }
    plain_source(before, after)
        || machine_waterlogging(before).is_some_and(|fill| fill.state == after)
        || replaceable_machine_flow(before, after)
        || machine_displacement(before, after)
}

/// The plain-cell subset of the original machine placement rules.
fn linked_plain_machine_source(before: BlockStateId, fluid: &str) -> Option<BlockStateId> {
    let source = match fluid {
        WATER => Block::WATER.default_state.id,
        LAVA => Block::LAVA.default_state.id,
        _ => return None,
    };
    (!contains_source(before)
        && (plain_source(before, source) || replaceable_machine_flow(before, source)))
    .then_some(source)
}

/// Fabric 3.2.1 checks the existing fluid for a source, not for a family
/// match. A real flowing liquid is replaced without running solid block loot;
/// never confuse a waterlogged or always-submerged block with a liquid block.
fn replaceable_machine_flow(before: BlockStateId, source: BlockStateId) -> bool {
    let block = before.to_block();
    (source == Block::WATER.default_state.id || source == Block::LAVA.default_state.id)
        && (block == &Block::WATER || block == &Block::LAVA)
        && !Fluid::fluid_state_of(before).1.is_source
        && bucket_can_replace(before)
}

/// Only the ordinary native two-half plants with the known counterpart rule.
/// The half is read from the actual state, never from a caller's replacement.
pub fn paired_flower_half(state: BlockStateId) -> Option<DoubleBlockHalf> {
    use pumpkin_data::BlockId;
    (state.is_vanilla()
        && matches!(
            state.to_block().id,
            BlockId::SUNFLOWER
                | BlockId::LILAC
                | BlockId::PEONY
                | BlockId::ROSE_BUSH
                | BlockId::TALL_GRASS
                | BlockId::LARGE_FERN
        ))
    .then(|| TallSeagrassLikeProperties::from_state_id(state).half)
}

fn paired_flower_position(position: BlockPos, before: BlockStateId) -> Option<BlockPos> {
    let y = match paired_flower_half(before)? {
        DoubleBlockHalf::Lower => position.0.y.checked_add(1)?,
        DoubleBlockHalf::Upper => position.0.y.checked_sub(1)?,
    };
    Some(BlockPos::new(position.0.x, y, position.0.z))
}

/// The same exact compound admission is used for the live destination and
/// the saved journal shape. Neither half can name another plant or cell.
pub fn paired_flower_matches(
    position: BlockPos,
    before: BlockStateId,
    source: BlockStateId,
    other_position: BlockPos,
    other: BlockStateId,
) -> bool {
    paired_flower_position(position, before) == Some(other_position)
        && paired_flower_position(other_position, other) == Some(position)
        && before.to_block().id == other.to_block().id
        && machine_displacement(before, source)
        && machine_displacement(other, source)
}

/// Do not invoke a custom break hook twice or remove a native inventory. A
/// liquid container wins over destruction when the released machine offers water.
fn machine_displacement(before: BlockStateId, source: BlockStateId) -> bool {
    let state = before.to_state();
    let id = before.to_block().id;
    // A tag override must not turn an arbitrary attached structure into a
    // paid one-cell harvest. Only the known paired plants also have an
    // exact counterpart plan below.
    let single_plant = pumpkin_data::tag::Block::MINECRAFT_SMALL_FLOWERS
        .1
        .contains(&id.as_u16())
        || matches!(
            id,
            pumpkin_data::BlockId::SHORT_GRASS
                | pumpkin_data::BlockId::FERN
                | pumpkin_data::BlockId::DEAD_BUSH
        );
    before.is_vanilla()
        && (single_plant || paired_flower_half(before).is_some())
        && (source == Block::WATER.default_state.id || source == Block::LAVA.default_state.id)
        && !state.is_air()
        && !state.is_liquid()
        && !state.has_block_entity()
        && !pumpkin_core::world::is_protected_cell(before)
        && !pumpkin_core::world::has_non_player_break_hook(before)
        && (source != Block::WATER.default_state.id || machine_waterlogging(before).is_none())
        && bucket_can_replace(before)
}

fn plain_displaced_cell(world: &pumpkin_core::world::World, pos: BlockPos) -> bool {
    world.get_block_entity(&pos).is_none()
        && crate::read_block_id(world, &pos).is_none()
        && world
            .custom_block_entity_data
            .get(&pos)
            .is_none_or(|data| data.is_empty())
}

fn paired_flower_plan(
    world: &pumpkin_core::world::World,
    position: BlockPos,
    before: BlockStateId,
    source: BlockStateId,
) -> Option<pumpkin_core::block::registry::JournaledPlacementCell> {
    let other_position = paired_flower_position(position, before)?;
    if !world.is_in_build_limit(other_position) || !plain_displaced_cell(world, other_position) {
        return None;
    }
    let other = world.get_block_state_id_if_loaded(&other_position)?;
    paired_flower_matches(position, before, source, other_position, other).then_some(
        pumpkin_core::block::registry::JournaledPlacementCell {
            position: other_position,
            before: other,
            after: Block::AIR.default_state.id,
            entity: None,
        },
    )
}

/// Quote the struck half exactly once. The counterpart is a bounded
/// native neighbor update; no provider or arbitrary break callback is replayed.
fn paid_displacement_plan(
    world: &pumpkin_core::world::World,
    raw: WorldRef,
    position: BlockPos,
    before: BlockStateId,
    source: BlockStateId,
    cells: &[crate::menu_checkpoint::transfer::block::ContentEntitySettlement],
) -> Option<(
    Option<pumpkin_core::block::registry::JournaledPlacementCell>,
    Vec<crate::menu_checkpoint::DropPlan>,
)> {
    let paired = if paired_flower_half(before).is_some() {
        // The existing ABI authorizes sources, not foreign replacements.
        // Leave room for both native cells under the same participant cap.
        if cells.len() + 2 > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
            || cells
                .iter()
                .any(|cell| !crate::content::owns_block_in_tick(raw, cell.expected.state))
        {
            return None;
        }
        Some(paired_flower_plan(world, position, before, source)?)
    } else {
        None
    };
    let drops = displaced_block_drops(world, position, before)?;
    if let Some(other) = &paired
        && (!plain_displaced_cell(world, position)
            || !plain_displaced_cell(world, other.position)
            || world.get_block_state_id_if_loaded(&position) != Some(before)
            || world.get_block_state_id_if_loaded(&other.position) != Some(other.before))
    {
        return None;
    }
    Some((paired, drops))
}

/// Run the native no-tool break event and real block loot roll once, before
/// settlement. Its exact item records then accompany the source and all debits;
/// neither live publication nor cold replay rerolls loot from a changed block.
fn displaced_block_drops(
    world: &pumpkin_core::world::World,
    pos: BlockPos,
    before: BlockStateId,
) -> Option<Vec<crate::menu_checkpoint::DropPlan>> {
    use pumpkin_core::{
        block::collect_loot, plugin::block::block_break::BlockBreakEvent,
        world::loot::LootContextParameters,
    };
    // Older ports may attach a tagged stand-in to a vanilla state. Its real
    // break handler can pay a different item immediately; never simulate that
    // callback, even if the static palette says the block has no entity.
    if !plain_displaced_cell(world, pos) {
        return None;
    }
    let shared = crate::content::shared(world)?;
    let server = world.server.upgrade()?;
    let block = before.to_block();
    let event = server.plugin_manager.fire_blocking(
        &server,
        BlockBreakEvent::new(shared.clone(), None, block, pos, 0, true),
    );
    if event.cancelled || world.get_block_state_id_if_loaded(&pos) != Some(before) {
        return None;
    }
    if !event.drop || !world.level_info.load().game_rules.block_drops {
        return Some(Vec::new());
    }
    let loot = collect_loot(
        &shared,
        block,
        &pos,
        &LootContextParameters {
            world: Some(&shared),
            block_state: Some(before.to_state()),
            position: Some(pos.to_f64()),
            killed_by_player: Some(false),
            ..Default::default()
        },
    );
    crate::block_output::native_block_drops(world, &pos, loot)
}

fn plain_source(before: BlockStateId, after: BlockStateId) -> bool {
    if after != Block::WATER.default_state.id && after != Block::LAVA.default_state.id {
        return false;
    }
    let state = before.to_state();
    let (wanted, _) = Fluid::fluid_state_of(after);
    let (fluid, contents) = Fluid::fluid_state_of(before);
    state.is_air() || (state.is_liquid() && fluid.matches_type(wanted) && !contents.is_source)
}

unsafe extern "C" fn place_source<const MACHINE: bool>(
    raw: WorldRef,
    position: Pos,
    expected_state: u32,
    fluid: Str,
    entities: *const abi::ContentEntityEdit,
    count: usize,
) -> bool {
    use crate::menu_checkpoint::transfer::block::{decode_participant, settle_fluid_source};
    if raw.is_null()
        || fluid.ptr.is_null()
        || !(1..=1024).contains(&fluid.len)
        || (!MACHINE && fluid.len != WATER.len() && fluid.len != LAVA.len())
        || entities.is_null()
        || !(1..abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
    {
        return false;
    }
    // SAFETY: the ABI lends the validated-length descriptors for this synchronous call.
    let (Some(world), Some(id), entities) = (unsafe {
        (
            world(raw),
            std::str::from_utf8(fluid.bytes()).ok(),
            std::slice::from_raw_parts(entities, count),
        )
    }) else {
        return false;
    };
    let pos = block_pos(position);
    let source = match id {
        WATER => Block::WATER.default_state.id,
        LAVA => Block::LAVA.default_state.id,
        _ if MACHINE => {
            let Some(source) = crate::content::ordinary_native_machine_source(id) else {
                return false;
            };
            source
        }
        _ => return false,
    };
    if !crate::lock(&world.worldborder).contains_block(position.x, position.z) {
        return false;
    }
    let Some(before) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    if before.as_u32() != expected_state
        || (MACHINE && contains_source(before))
        || (!MACHINE && id == WATER && world.water_evaporates(&pos))
    {
        return false;
    }
    let fill = (MACHINE && id == WATER)
        .then(|| machine_waterlogging(before))
        .flatten();
    let displace = MACHINE && fill.is_none() && machine_displacement(before, source);
    let after = if let Some(fill) = fill {
        fill.state
    } else if plain_source(before, source)
        || (MACHINE && replaceable_machine_flow(before, source))
        || (MACHINE && registered_machine_transition(before, source))
        || displace
    {
        source
    } else {
        return false;
    };
    let Some(cells) = entities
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
    let (paired, drops) = if displace {
        let Some(plan) = paid_displacement_plan(world, raw, pos, before, source, &cells) else {
            return false;
        };
        plan
    } else {
        (None, Vec::new())
    };
    let Ok(changes) = settle_fluid_source(world, &cells, pos, before, after, paired, &drops) else {
        return false;
    };
    world
        .level
        .chunks_with_scheduled_ticks
        .insert(pos.chunk_position());
    for change in changes {
        change.publish(world);
    }
    if let Some(fill) = fill {
        fill.publish(world, &pos);
    } else if displace {
        // Feedback is live-only; cold item publication cannot replay this effect.
        world.publish_displaced_block(&pos, before, after);
    }
    true
}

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

pub static FLUID_WORLD: abi::FluidWorldV1RetainedSources = abi::FluidWorldV1RetainedSources {
    base: abi::FluidWorldV1Placement {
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
    },
    register_retained_source: crate::content::register_retained_source,
};

const FLUID_WORLD_GEOMETRY: abi::FluidWorldV1Geometry = abi::FluidWorldV1Geometry {
    base: abi::FluidWorldV1Registration {
        base: abi::FluidWorldV1Registry {
            base: abi::FluidWorldV1Flow {
                base: abi::FluidWorldV1TickControl {
                    base: abi::FluidWorldV1 {
                        size: size_of::<abi::FluidWorldV1RetainedSources>(),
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
    let same_above = world.is_in_height_limit(above.0.y)
        && fluid.matches_type(Fluid::of_block_state(
            world.get_block_state_id_if_loaded(&above)?,
        ));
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
mod paired_flower_tests {
    use super::*;

    #[test]
    fn registered_source_route_does_not_admit_vanilla_or_an_unregistered_cell() {
        let air = Block::AIR.default_state.id;
        let water = Block::WATER.default_state.id;
        let lava = Block::LAVA.default_state.id;
        let stone = Block::STONE.default_state.id;
        assert!(admitted_machine_source(air, water));
        assert!(admitted_machine_source(air, lava));
        assert!(!registered_machine_transition(air, water));
        assert!(!registered_machine_transition(air, lava));
        assert!(!registered_machine_transition(air, stone));
        assert!(crate::content::ordinary_native_machine_source("minecraft:water").is_none());
        assert!(crate::content::ordinary_native_machine_source("missing:logical").is_none());
    }

    #[test]
    fn admits_only_an_exact_opposite_half_of_the_same_flower() {
        let position = BlockPos::new(8, 72, 9);
        let other = BlockPos::new(8, 73, 9);
        let mut properties =
            TallSeagrassLikeProperties::from_state_id(Block::SUNFLOWER.default_state.id);
        properties.half = DoubleBlockHalf::Lower;
        let lower = properties.to_state_id(&Block::SUNFLOWER);
        properties.half = DoubleBlockHalf::Upper;
        let upper = properties.to_state_id(&Block::SUNFLOWER);
        let different = properties.to_state_id(&Block::LILAC);
        let source = Block::WATER.default_state.id;
        assert!(paired_flower_matches(position, lower, source, other, upper));
        assert!(paired_flower_matches(other, upper, source, position, lower));
        assert!(!paired_flower_matches(
            position, lower, source, other, lower
        ));
        assert!(!paired_flower_matches(
            position, lower, source, other, different
        ));
        assert!(!paired_flower_matches(
            position, lower, source, position, upper
        ));
        assert!(!paired_flower_matches(
            position,
            lower,
            Block::STONE.default_state.id,
            other,
            upper
        ));
        assert!(paired_flower_half(Block::DANDELION.default_state.id).is_none());
        assert!(paired_flower_position(BlockPos::new(8, i32::MAX, 9), lower).is_none());
    }

    #[test]
    fn tall_grass_and_large_fern_need_their_own_adjacent_opposite_half() {
        let position = BlockPos::new(8, 72, 9);
        let other = BlockPos::new(8, 73, 9);
        let states = [&Block::TALL_GRASS, &Block::LARGE_FERN].map(|block| {
            let mut properties = TallSeagrassLikeProperties::from_state_id(block.default_state.id);
            properties.half = DoubleBlockHalf::Lower;
            let lower = properties.to_state_id(block);
            properties.half = DoubleBlockHalf::Upper;
            (lower, properties.to_state_id(block))
        });
        for (lower, upper) in states {
            assert!(matches!(
                paired_flower_half(lower),
                Some(DoubleBlockHalf::Lower)
            ));
            assert!(matches!(
                paired_flower_half(upper),
                Some(DoubleBlockHalf::Upper)
            ));
            for source in [Block::WATER.default_state.id, Block::LAVA.default_state.id] {
                assert!(paired_flower_matches(position, lower, source, other, upper));
                assert!(paired_flower_matches(other, upper, source, position, lower));
                assert!(!paired_flower_matches(
                    position, lower, source, other, lower
                ));
                assert!(!paired_flower_matches(
                    position,
                    lower,
                    source,
                    BlockPos::new(8, 74, 9),
                    upper
                ));
            }
        }
        assert!(!paired_flower_matches(
            position,
            states[0].0,
            Block::WATER.default_state.id,
            other,
            states[1].1
        ));
        assert!(paired_flower_half(Block::SHORT_GRASS.default_state.id).is_none());
        assert!(paired_flower_half(Block::FERN.default_state.id).is_none());
    }
}

//! Ordinary mounted-cart cargo decisions. The marker routes to its archive owner; it owns no cells.
use std::{cell::Cell, ptr};

use moddedmc_api::abi::{self, Pos, Reg, Str, WorldRef, code};
use pumpkin_core::{
    block::blocks::redstone::rails::rails_tag_shape,
    entity::{
        Entity, EntityBase,
        player::Player,
        vehicle::minecart::{AbstractMinecart, MinecartType, install_native_cart_pre_destroy},
    },
    world::{World, is_protected_cell},
};
use pumpkin_data::{
    Block, BlockStateId,
    block_properties::RailShape,
    tag::{self, Taggable},
};
use pumpkin_inventory::player::player_inventory::PlayerInventory;
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::{
    Hand,
    math::{position::BlockPos, vector3::Vector3},
};
use uuid::Uuid;

use crate::{
    block_output, content, entities, lock,
    menu_checkpoint::transfer::{Edit, Target, Transfer, block, entity as records},
    native,
    saved_data::{self, TransferOutcome},
};

pub(super) mod coupling_removal;

#[derive(Clone)]
pub struct Registration {
    owner: usize,
    pub(super) name: &'static str,
    pub(super) marker: String,
    pub(super) archive: u64,
    pub(super) portable: Option<super::portable::Registration>,
    click: Option<Click>,
    release: abi::NativeCartPreDestroyFn,
}

#[derive(Clone)]
struct Click {
    tools: [String; 2],
    archive: u64,
    callback: abi::NativeCartClickFn,
    removal: Option<abi::NativeCartPreDestroyFn>,
}

pub(super) static OWNERS: native::HookList<Registration> = native::HookList::new();

type Removal = (WorldRef, Uuid, usize);
thread_local! {
    static REMOVING: Cell<Option<Removal>> = const { Cell::new(None) };
}

pub fn install() {
    let _ = install_native_cart_pre_destroy(before_destroy);
}

pub unsafe extern "C" fn stage(
    raw: Reg,
    marker: Str,
    archive: u64,
    release: abi::NativeCartPreDestroyFn,
) -> i32 {
    // SAFETY: private registration handle and marker are borrowed.
    let staging = unsafe { native::staging(raw) };
    let (Some(module), Some(marker)) = (crate::module(staging.mod_idx), entities::data_key(marker))
    else {
        return code::INVALID_DEFINITION;
    };
    if marker
        .split_once(':')
        .is_none_or(|(prefix, name)| prefix != module.id || name.is_empty())
        || !staging.saved_keys.iter().any(|(key, _)| *key == archive)
    {
        return code::INVALID_DEFINITION;
    }
    if staging.native_cart_cargo.is_some() {
        return code::DUPLICATE_ID;
    }
    staging.native_cart_cargo = Some(Registration {
        owner: staging.mod_idx,
        name: module.id,
        portable: None,
        click: None,
        marker: marker.to_owned(),
        archive,
        release,
    });
    code::OK
}

pub unsafe extern "C" fn stage_click(
    raw: Reg,
    item: Str,
    wrench: Str,
    archive: u64,
    callback: abi::NativeCartClickFn,
) -> i32 {
    // SAFETY: startup borrows the live descriptor and both item keys.
    let (staging, primary, wrench) = unsafe { (native::staging(raw), item.str(), wrench.str()) };
    let Some(owner) = &mut staging.native_cart_cargo else {
        return code::INVALID_DEFINITION;
    };
    if !staging.saved_keys.iter().any(|(key, _)| *key == archive)
        || primary == wrench
        || [primary, wrench].iter().any(|id| {
            id.split_once(':').is_none_or(|(ns, _)| ns != owner.name)
                || !staging.content_item_index.contains_key(*id)
        })
    {
        return code::INVALID_DEFINITION;
    }
    if owner.click.is_some() {
        return code::DUPLICATE_ID;
    }
    owner.click = Some(Click {
        tools: [primary.to_owned(), wrench.to_owned()],
        archive,
        callback,
        removal: None,
    });
    code::OK
}

pub(super) fn on_click(player: &Player, cart: &AbstractMinecart, hand: Hand) -> bool {
    let Some(owners) = OWNERS.snapshot() else {
        return false;
    };
    let inventory = player.inventory();
    let held = inventory.get_stack_in_hand(hand);
    let item = held.item.registry_key;
    let Some(click) = owners
        .iter()
        .filter_map(|owner| owner.click.as_ref())
        .find(|click| click.tools.iter().any(|key| key == item))
    else {
        return false;
    };
    let world = player.world();
    if held.is_empty()
        || player.is_spectator()
        || !player.living_entity.is_alive()
        || !cart.get_entity().is_alive()
        || !ptr::eq(world.as_ref(), cart.get_entity().world.load().as_ref())
        || !player.can_interact_with_entity(cart, 1.0)
    {
        return false;
    }
    let slot = if hand == Hand::Right {
        u32::from(inventory.get_selected_slot())
    } else {
        PlayerInventory::OFF_HAND_SLOT as u32
    };
    let player_ref: &dyn EntityBase = player;
    let cart_ref: &dyn EntityBase = cart;
    let context = abi::NativeCartClick {
        world: ptr::from_ref(world.as_ref()).cast(),
        player: (&raw const player_ref).cast(),
        cart: (&raw const cart_ref).cast(),
        item: item.into(),
        slot,
        creative: player.is_creative(),
    };
    // SAFETY: the native event lends both actors, their world and the stack-local frame.
    unsafe { (click.callback)(&raw const context) }
}

fn may_move_linked(raw: WorldRef, world: &World, cart: &AbstractMinecart, key: u64) -> Option<()> {
    let owners = OWNERS.snapshot()?;
    let actor = cart.get_entity();
    (actor.is_alive()
        && !actor.is_removed()
        && !actor.has_vehicle()
        && ptr::eq(world, actor.world.load().as_ref())
        && ptr::eq(
            world.get_entity_by_uuid(actor.entity_uuid)?.get_entity(),
            actor,
        )
        && owners.iter().any(|owner| {
            owner
                .click
                .as_ref()
                .is_some_and(|click| click.archive == key)
                && content::in_owned_tick(raw, owner.owner)
        }))
    .then_some(())
}

fn loaded_rail(world: &World, cart: &AbstractMinecart) -> Option<RailShape> {
    let pos = cart.get_entity().block_pos.load();
    [pos.down(), pos].into_iter().find_map(|pos| {
        let state = world.get_block_state_id_if_loaded(&pos)?;
        rails_tag_shape(state.to_block(), state)
    })
}

fn rail_tangent(shape: RailShape) -> [f64; 3] {
    use std::f64::consts::FRAC_1_SQRT_2;
    match shape {
        RailShape::EastWest | RailShape::AscendingEast | RailShape::AscendingWest => {
            [1.0, 0.0, 0.0]
        }
        RailShape::NorthSouth | RailShape::AscendingNorth | RailShape::AscendingSouth => {
            [0.0, 0.0, 1.0]
        }
        RailShape::SouthEast | RailShape::NorthWest => [FRAC_1_SQRT_2, 0.0, -FRAC_1_SQRT_2],
        RailShape::SouthWest | RailShape::NorthEast => [FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2],
    }
}

pub unsafe extern "C" fn coupled_cart(
    raw: WorldRef,
    cart: abi::EntityRef,
    key: u64,
    out: *mut abi::NativeCoupledCart,
) -> bool {
    // SAFETY: the synchronous call lends the world, actor and writable result.
    let (Some(world), Some(cart), Some(out)) = (unsafe {
        (
            content::world(raw),
            content::entity(cart)
                .and_then(|base| base.cast_any().downcast_ref::<AbstractMinecart>()),
            out.as_mut(),
        )
    }) else {
        return false;
    };
    if may_move_linked(raw, world, cart, key).is_none() {
        return false;
    }
    let wet = cart.get_entity().is_in_water();
    let speed = if cart.uses_experimental_movement() {
        (world.level_info.load().game_rules.max_minecart_speed as f64)
            / if wet { 40.0 } else { 20.0 }
    } else {
        f64::from(if wet { 0.2f32 } else { 0.4f32 })
    };
    let has_furnace_push = if cart.minecart_type() == MinecartType::Furnace {
        let mut data = NbtCompound::new();
        cart.write_custom_nbt(&mut data);
        ["PushX", "PushZ"]
            .iter()
            .any(|key| data.get_double(key).unwrap_or(0.0).abs() >= 1.0e-5)
    } else {
        false
    };
    *out = abi::NativeCoupledCart {
        rail_axis: loaded_rail(world, cart).map_or([0.0; 3], rail_tangent),
        speed,
        has_furnace_push,
    };
    true
}

pub unsafe extern "C" fn move_coupled_cart(
    raw: WorldRef,
    cart: abi::EntityRef,
    key: u64,
    delta: abi::Vec3,
) -> bool {
    // SAFETY: the call lends a live cart and world for the collision step.
    let (Some(world), Some(cart)) = (unsafe {
        (
            content::world(raw),
            content::entity(cart)
                .and_then(|base| base.cast_any().downcast_ref::<AbstractMinecart>()),
        )
    }) else {
        return false;
    };
    let [x, y, z] = delta.0;
    if ![x, y, z].iter().all(|value| value.is_finite())
        || x * x + y * y + z * z > 1.75 * 1.75 + 1.0e-8
        || may_move_linked(raw, world, cart, key).is_none()
    {
        return false;
    }
    let slope_y = match loaded_rail(world, cart) {
        Some(RailShape::AscendingEast) => x,
        Some(RailShape::AscendingWest) => -x,
        Some(RailShape::AscendingNorth) => -z,
        Some(RailShape::AscendingSouth) => z,
        _ => 0.0,
    };
    cart.move_entity(cart, Vector3::new(x, y + slope_y, z));
    true
}

pub fn commit(entry: Option<Registration>) {
    if let Some(entry) = entry {
        OWNERS.push(entry);
    }
}

pub(super) fn marker_valid(
    tag: &pumpkin_nbt::compound::NbtCompound,
    actor: &Entity,
    world: &World,
) -> bool {
    tag.get_string("Cart")
        .and_then(|id| Uuid::parse_str(id).ok())
        == Some(actor.entity_uuid)
        && tag.get_string("Dimension") == Some(world.dimension.minecraft_name)
}

fn before_destroy(cart: &AbstractMinecart) -> bool {
    let Some(owners) = OWNERS.snapshot() else {
        return true;
    };
    let actor = cart.get_entity();
    let world = actor.world.load_full();
    let marker = lock(actor.custom_data());
    let mut found = owners
        .iter()
        .filter(|owner| marker.child_tags.contains_key(owner.marker.as_str()));
    let Some(owner) = found.next() else {
        drop(marker);
        return coupling_removal::before_destroy(cart, &world, &owners);
    };
    if found.next().is_some()
        || !marker
            .get_compound(&owner.marker)
            .is_some_and(|tag| marker_valid(tag, actor, &world))
    {
        return false;
    }
    drop(marker);

    let raw_world = ptr::from_ref(world.as_ref()).cast();
    let base: &dyn EntityBase = cart;
    REMOVING.with(|active| {
        let previous = active.replace(Some((raw_world, actor.entity_uuid, owner.owner)));
        // SAFETY: the exact real cart and world are live until its registered callback returns.
        let released = unsafe { (owner.release)(raw_world, (&raw const base).cast()) };
        active.set(previous);
        released
    })
}

const fn near_anchor(pos: BlockPos, anchor: Pos, limit: u32) -> bool {
    pos.0.x.abs_diff(anchor.x) <= limit
        && pos.0.z.abs_diff(anchor.z) <= limit
        && pos.0.y.abs_diff(anchor.y) <= 2
}

fn owned_rail(world: &World, anchor: Pos, name: &str) -> bool {
    let Some(state) = world.get_block_state_id_if_loaded(&content::block_pos(anchor)) else {
        return false;
    };
    let block = Block::from_state_id(state);
    content::native_rail_callback(block).is_some() && content::block_owner(block) == Some(name)
}

fn marker_matches(
    owners: &[Registration],
    owner: &Registration,
    actor: &Entity,
    world: &World,
) -> bool {
    let marker = lock(actor.custom_data());
    marker
        .get_compound(&owner.marker)
        .is_some_and(|tag| marker_valid(tag, actor, world))
        && owners.iter().all(|other| {
            other.archive == owner.archive || !marker.child_tags.contains_key(other.marker.as_str())
        })
}

fn furnace_owned(raw: WorldRef, world: &World, cart: &AbstractMinecart, key: u64) -> Option<()> {
    let owners = OWNERS.snapshot()?;
    let owner = owners.iter().find(|owner| owner.archive == key)?;
    let actor = cart.get_entity();
    (cart.minecart_type() == MinecartType::Furnace
        && content::in_owned_tick(raw, owner.owner)
        && actor.is_alive()
        && !actor.is_removed()
        && !actor.has_vehicle()
        && ptr::eq(world, actor.world.load().as_ref())
        && ptr::eq(
            world.get_entity_by_uuid(actor.entity_uuid)?.get_entity(),
            actor,
        )
        && marker_matches(&owners, owner, actor, world))
    .then_some(())
}

fn furnace_rail(world: &World, pos: BlockPos) -> bool {
    [pos.down(), pos].into_iter().any(|pos| {
        world
            .get_block_state_id_if_loaded(&pos)
            .is_some_and(|state| {
                state.to_block().has_tag(&tag::Block::MINECRAFT_RAILS)
                    || super::rail_axis(state).is_some()
            })
    })
}

pub unsafe extern "C" fn furnace_state(
    raw: WorldRef,
    cart: abi::EntityRef,
    key: u64,
    out: *mut abi::NativeFurnaceState,
) -> bool {
    // SAFETY: the synchronous call borrows the exact handles and writable out slot.
    let (Some(world), Some(cart), Some(out)) = (unsafe {
        (
            content::world(raw),
            content::entity(cart)
                .and_then(|base| base.cast_any().downcast_ref::<AbstractMinecart>()),
            out.as_mut(),
        )
    }) else {
        return false;
    };
    if furnace_owned(raw, world, cart, key).is_none() {
        return false;
    }
    let mut state = NbtCompound::new();
    cart.write_custom_nbt(&mut state);
    let Some(fuel) = state.get_short("Fuel") else {
        return false;
    };
    *out = abi::NativeFurnaceState {
        fuel,
        on_rail: furnace_rail(world, cart.get_entity().block_pos.load()),
    };
    true
}

fn settle_furnace(
    raw: WorldRef,
    world: &World,
    cart: &AbstractMinecart,
    expected_fuel: i16,
    archive: &abi::OutputArchiveEdit,
) -> Option<()> {
    const REFILL_THRESHOLD: i16 = 5;
    const FUEL_PER_ITEM: i16 = 3_600;
    if expected_fuel >= REFILL_THRESHOLD {
        return None;
    }
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let actor = cart.get_entity();
    let _mutation = actor.try_checkpoint_mutation()?;
    furnace_owned(raw, world, cart, archive.key)?;
    let debit = block_output::archive_edit(archive)?;
    debit.before.as_ref()?;
    let (mut storage, record) = records::checkpoint_root(&server, world, &gate, actor)?;
    if record.get_short("Fuel") != Some(expected_fuel) {
        return None;
    }
    let before = records::encode(&storage.dimension, storage.id, &record)?;
    let mut fueled = record;
    fueled.put_short("Fuel", expected_fuel + FUEL_PER_ITEM);
    let after = records::encode(&storage.dimension, storage.id, &fueled)?;
    let transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            debit,
            Edit {
                target: Target::Entity(storage.id),
                before: Some(before),
                after: Some(after),
            },
        ],
    };
    match saved_data::commit_transfer(&saved_data::world_save_path(world), &transfer, &mut storage)
    {
        TransferOutcome::Rejected(_) => None,
        TransferOutcome::Applied => {
            // The checkpoint already owns this fuel. Publish the matching live
            // reservoir without changing push, motion, display or passengers.
            cart.read_custom_nbt(&fueled);
            Some(())
        }
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("mounted furnace refill requires recovery")
        }
    }
}

pub unsafe extern "C" fn refill_furnace(
    raw: WorldRef,
    cart: abi::EntityRef,
    expected_fuel: i16,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the exact handles and both archive images are borrowed for this call.
    let (Some(world), Some(cart), Some(archive)) = (unsafe {
        (
            content::world(raw),
            content::entity(cart)
                .and_then(|base| base.cast_any().downcast_ref::<AbstractMinecart>()),
            archive.as_ref(),
        )
    }) else {
        return false;
    };
    settle_furnace(raw, world, cart, expected_fuel, archive).is_some()
}

fn decode_cargo(
    world: &World,
    anchor: Pos,
    action: u8,
    edit: &abi::OutputCellEdit,
) -> Option<block::CellSettlement> {
    const BODY_REACH: u32 = abi::NATIVE_CART_STRUCTURE_REACH;
    let pos = content::block_pos(edit.position);
    if pos.0.x.abs_diff(anchor.x) > BODY_REACH
        || pos.0.z.abs_diff(anchor.z) > BODY_REACH
        || pos.0.y <= anchor.y
        || pos.0.y.abs_diff(anchor.y) > BODY_REACH
        || !world.is_in_build_limit(pos)
        || !lock(&world.worldborder).contains_block(pos.0.x, pos.0.z)
    {
        return None;
    }
    let before = BlockStateId::from_runtime_id(edit.state)?;
    let after = BlockStateId::from_runtime_id(edit.replacement_state)?;
    if before == after
        || is_protected_cell(before)
        || is_protected_cell(after)
        || world.get_block_state_id_if_loaded(&pos) != Some(before)
    {
        return None;
    }
    match action {
        abi::NATIVE_CART_CAPTURE
            if !before.to_state().is_air()
                && edit.replacement.len == 0
                && after
                    == if before.is_waterlogged() {
                        Block::WATER.default_state.id
                    } else {
                        BlockStateId::AIR
                    } => {}
        abi::NATIVE_CART_PLACE | abi::NATIVE_CART_UNHOOK
            if before.to_state().is_air()
                && edit.incarnation == 0
                && edit.expected.len == 0
                && !after.to_state().is_air() => {}
        _ => return None,
    }
    block::decode_mounted_cell(edit, before, after)
}

fn settle_owned(
    raw: WorldRef,
    world: &World,
    participants: (&AbstractMinecart, Option<(&AbstractMinecart, Pos)>),
    anchor: Pos,
    action: u8,
    cells: &[abi::OutputCellEdit],
    archive: &abi::OutputArchiveEdit,
) -> Option<()> {
    let (cart, peer) = participants;
    let owners = OWNERS.snapshot()?;
    let owner = owners.iter().find(|owner| owner.archive == archive.key)?;
    let gate = world.try_entity_checkpoint()?;
    let actor = cart.get_entity();
    let mutation = actor.try_checkpoint_mutation()?;
    if !actor.is_alive()
        || actor.is_removed()
        || !matches!(
            cart.minecart_type(),
            MinecartType::Rideable | MinecartType::Chest | MinecartType::Furnace
        )
        || !ptr::eq(world, actor.world.load().as_ref())
        || !ptr::eq(
            world.get_entity_by_uuid(actor.entity_uuid)?.get_entity(),
            actor,
        )
    {
        return None;
    }
    if !marker_matches(&owners, owner, actor, world) {
        return None;
    }
    let removal =
        REMOVING.with(|active| active.get() == Some((raw, actor.entity_uuid, owner.owner)));
    let peer_mutation = if let Some((peer, peer_cell)) = peer {
        let other = peer.get_entity();
        if ptr::eq(actor, other) {
            return None;
        }
        let guard = other.try_checkpoint_mutation()?;
        if !other.is_alive()
            || other.is_removed()
            || !matches!(
                peer.minecart_type(),
                MinecartType::Rideable | MinecartType::Chest | MinecartType::Furnace
            )
            || !ptr::eq(world, other.world.load().as_ref())
            || !ptr::eq(
                world.get_entity_by_uuid(other.entity_uuid)?.get_entity(),
                other,
            )
            || other.block_pos.load() != content::block_pos(peer_cell)
            || (!removal
                && action != abi::NATIVE_CART_UNHOOK
                && !owned_rail(world, peer_cell, owner.name))
            || !marker_matches(&owners, owner, other, world)
        {
            return None;
        }
        Some(guard)
    } else {
        if action == abi::NATIVE_CART_UNHOOK {
            return None;
        }
        None
    };

    if removal {
        if action != abi::NATIVE_CART_PLACE || !near_anchor(actor.block_pos.load(), anchor, 1) {
            return None;
        }
    } else if !content::in_owned_tick(raw, owner.owner)
        || !near_anchor(actor.block_pos.load(), anchor, 4)
        || (action == abi::NATIVE_CART_UNHOOK && !near_anchor(actor.block_pos.load(), anchor, 1))
        || (action != abi::NATIVE_CART_UNHOOK && !owned_rail(world, anchor, owner.name))
    {
        return None;
    }

    let cells = cells
        .iter()
        .map(|cell| decode_cargo(world, anchor, action, cell))
        .collect::<Option<Vec<_>>>()?;
    let edit = block_output::archive_edit(archive)?;
    if edit.before.is_none() || edit.before == edit.after {
        return None;
    }
    let changes = block::settle_mounted_cargo(
        world,
        &gate,
        &cells,
        edit,
        action == abi::NATIVE_CART_CAPTURE,
    )
    .ok()?;
    drop(peer_mutation);
    drop(mutation);
    drop(gate);
    for change in changes {
        change.publish(world);
    }
    Some(())
}

pub unsafe extern "C" fn settle(
    raw: WorldRef,
    cart: abi::EntityRef,
    anchor: Pos,
    action: u8,
    cells: *const abi::OutputCellEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if !(1..=abi::MAX_NATIVE_CART_STRUCTURE_CELLS).contains(&count) || cells.is_null() {
        return false;
    }
    // SAFETY: call borrows the exact live references and a bounded initialized cell array.
    let (Some(world), Some(cart), Some(archive)) = (unsafe {
        (
            content::world(raw),
            content::entity(cart)
                .and_then(|base| base.cast_any().downcast_ref::<AbstractMinecart>()),
            archive.as_ref(),
        )
    }) else {
        return false;
    };
    // SAFETY: bounds and pointer checked above; caller lends initialized descriptors.
    let cells = unsafe { std::slice::from_raw_parts(cells, count) };
    settle_owned(raw, world, (cart, None), anchor, action, cells, archive).is_some()
}

pub unsafe extern "C" fn settle_pair(
    raw: WorldRef,
    pair: *const abi::NativeCartPair,
    cells: *const abi::OutputCellEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if !(1..=abi::MAX_NATIVE_CART_STRUCTURE_CELLS).contains(&count) || cells.is_null() {
        return false;
    }
    // SAFETY: the caller lends both descriptor pointers and a bounded initialized array.
    let (Some(world), Some(pair), Some(archive)) =
        (unsafe { (content::world(raw), pair.as_ref(), archive.as_ref()) })
    else {
        return false;
    };
    // SAFETY: the two distinct native handles are borrowed for this synchronous call.
    let (Some(cart), Some(peer)) = (unsafe {
        let native_cart = |handle| {
            content::entity(handle)
                .and_then(|actor| actor.cast_any().downcast_ref::<AbstractMinecart>())
        };
        (native_cart(pair.anchor_cart), native_cart(pair.peer))
    }) else {
        return false;
    };
    // SAFETY: non-null and bounded above; the caller provides all initialized cells.
    let cells = unsafe { std::slice::from_raw_parts(cells, count) };
    settle_owned(
        raw,
        world,
        (cart, Some((peer, pair.peer_cell))),
        pair.anchor,
        pair.action,
        cells,
        archive,
    )
    .is_some()
}

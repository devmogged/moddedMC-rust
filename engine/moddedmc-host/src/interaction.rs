//! `moddedmc:interaction`: item uses on blocks.

pub mod face_pattern;
pub mod map_waypoint;
mod melee_admission;
pub mod stored_placement;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ptr,
    sync::{Arc, OnceLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Str};
use pumpkin_core::{
    block::registry::BlockActionResult,
    entity::{
        EntityBase,
        player::{
            Player, install_block_attack_start_hook, install_brewed_potion_hook,
            install_entity_reach_from_blocks_hook, install_player_pre_attack_hook,
        },
    },
    item::{
        ContentItemUse, ItemBehaviour,
        registry::{PreUseRayResult, install_content_behaviour},
    },
    plugin::{
        BoxFuture, Cancellable, EventPriority, EventRwHandler,
        block::block_damage::BlockDamageEvent,
    },
    server::Server,
    world::World,
};
use pumpkin_data::{
    Block, BlockDirection, BlockStateId,
    data_component::DataComponent,
    data_component_impl::{CustomDataImpl, LodestoneTarget, LodestoneTrackerImpl},
    item::Item,
    item_stack::ItemStack,
};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_protocol::{codec::var_int::VarInt, java::server::play::SUseItemOn};
use pumpkin_util::{
    Hand,
    math::{position::BlockPos, vector3::Vector3},
};

use crate::content::{ItemUseCallback, item_use_callback, use_on_block_callbacks};
use pumpkin_world::clip::{ClipBlock, ClipContext, ClipFluid};

pub static PLAYER_SWING: abi::PlayerSwingV1 = abi::PlayerSwingV1 {
    size: size_of::<abi::PlayerSwingV1>(),
    swing: swing_player_hand,
};

unsafe extern "C" fn swing_player_hand(raw: abi::PlayerRef, main_hand: bool) -> bool {
    // SAFETY: the player is borrowed from the active callback.
    let Some(player) = (unsafe { crate::native::player(raw) }) else {
        return false;
    };
    player.try_swing_hand(if main_hand { Hand::Right } else { Hand::Left }, true)
}

pub static INTERACTION: abi::InteractionV1 = abi::InteractionV1 {
    size: size_of::<abi::InteractionV1>(),
    on_use_on_block: crate::content::on_use_on_block,
    stack_count,
    stack_shrink,
    stack_data,
    set_stack_data,
    cooldown,
    on_use_block: crate::content::on_use_block_content,
    stack_read,
    stack_write,
    give,
    on_player_will_destroy: crate::content::on_player_will_destroy,
    on_redstone: crate::content::on_redstone,
    on_vanilla_use_on_block: crate::content::on_vanilla_use_on_block,
    place_held_block,
    on_item_use: crate::content::on_item_use,
    item_use_animation: crate::content::item_use_animation,
    action_bar,
    on_use_mob: crate::mob_ai::on_use_mob,
    on_melee_damage: crate::content::on_melee_damage,
    on_use_item: crate::content::on_use_item,
    on_player_placed: crate::content::on_player_placed,
    add_exhaustion,
    player_sneaking,
    stack_set_lodestone,
    on_brewed_potion,
    on_pre_use_on_block: crate::content::on_pre_use_on_block,
    on_player_destroyed: crate::content::on_player_destroyed,
    on_use_actor: crate::native_entity::on_use_actor,
    on_player_block_permission: crate::content::on_player_block_permission,
    on_bonemeal: crate::content::on_bonemeal,
    on_pre_mine,
    on_pre_attack,
    compare_hand_block,
    compare_hand_entity,
    stack_write_journaled: crate::player_transactions::compare_borrowed_stack_archive,
    on_use_living: crate::content::on_use_living,
    on_block_item_placed: crate::content::on_block_item_placed,
    on_item_use_stages: crate::content::on_item_use_stages,
    on_block_attack_start,
    on_pre_use_living: crate::content::on_pre_use_living,
    on_pre_use_ray,
    on_global_block_permission,
    on_explosion_blocks,
    on_item_use_control: crate::content::on_item_use_control,
    compare_hand_block_state,
    on_recipe_taken,
    on_explosion_resistance,
    on_recipe_permission,
    on_recipe_dropped,
    capture_mob,
    start_held_block_use,
    held_block_use_ticks,
    on_entity_block_placement,
    on_player_mined_loot,
    exchange_at_use_ray,
    capture_target_mob,
    restore_held_mob,
    block_use_hand_side,
    block_use_allowed,
    entity_use_hit,
    on_player_melee_action: melee_admission::register,
    settle_growth_at_use_ray,
    register_entity_reach_from_blocks,
};

pub static HOTBAR_PLACEMENT: abi::HotbarPlacementV1 = abi::HotbarPlacementV1 {
    size: size_of::<abi::HotbarPlacementV1>(),
    is_block_item,
    place: place_hotbar_item,
};

pub static BLOCK_REPLACEMENT_SELECTION: abi::BlockReplacementSelectionV1Destination =
    abi::BlockReplacementSelectionV1Destination {
        base: abi::BlockReplacementSelectionV1 {
            size: size_of::<abi::BlockReplacementSelectionV1Destination>(),
            select: select_block_replacement,
        },
        select_plain_at: select_plain_replacement_at,
    };

fn timed_use_matches(
    expected: &ItemStack,
    held: &ItemStack,
    original_slot: u8,
    selected_slot: u8,
) -> bool {
    (original_slot == u8::MAX || original_slot == selected_slot)
        && !held.is_empty()
        && held.item_count == expected.item_count
        && held.are_items_and_components_equal(expected)
}

fn elapsed_use_ticks(duration: i32, remaining: i32, tick: bool) -> u32 {
    duration
        .saturating_sub(remaining)
        .saturating_add(i32::from(tick))
        .max(0) as u32
}

fn use_start_duration(callback: ItemUseCallback, result: i32) -> Option<i32> {
    (result > 0
        && (matches!(callback, ItemUseCallback::Control(_)) || result <= i32::from(u16::MAX)))
    .then_some(result)
}

#[derive(Default)]
pub struct PreActions {
    mine: Option<abi::PreMineFn>,
    mined_loot: Option<(String, abi::PlayerMinedLootFn)>,
    attack: Option<abi::PreAttackFn>,
    melee_admission: Option<abi::PlayerMeleeActionFn>,
    block_attack_start: Option<abi::BlockAttackStartFn>,
    pre_use_ray: Option<abi::PreUseRayFn>,
    entity_reach_from_blocks: Option<String>,
    pub(crate) native_item_uses: Vec<(u16, abi::NativeItemUseFn)>,
    pub(crate) stack_interactions: Vec<crate::stack_interactions::Rule>,
    pub(crate) archive_clicks: Vec<crate::stack_interactions::archived::Rule>,
    pub(crate) archive_binding_grants: Vec<crate::stack_interactions::archived::PeerGrant>,
    pub(crate) archive_observers: Vec<crate::stack_interactions::archived::CommitObserver>,
    pub(crate) archive_feedback: Vec<crate::stack_interactions::archived::FeedbackObserver>,
    global_block_permission: Option<abi::GlobalBlockPermissionFn>,
    entity_block_placement: Option<abi::EntityBlockPlacementFn>,
    explosion_blocks: Option<abi::ExplosionBlocksFn>,
    recipe_taken: Option<abi::RecipeTakenFn>,
    explosion_resistance: Option<abi::ExplosionResistanceFn>,
    recipe_permission: Option<abi::RecipePermissionFn>,
    recipe_dropped: Option<abi::RecipeDroppedFn>,
}

static MINED_LOOT: RwLock<BTreeMap<String, abi::PlayerMinedLootFn>> = RwLock::new(BTreeMap::new());
static ENTITY_REACH_FROM_BLOCKS: crate::native::HookList<String> = crate::native::HookList::new();

static ENTITY_BLOCK_PLACEMENTS: crate::native::HookList<abi::EntityBlockPlacementFn> =
    crate::native::HookList::new();
static GLOBAL_BLOCK_PERMISSIONS: crate::native::HookList<abi::GlobalBlockPermissionFn> =
    crate::native::HookList::new();
static EXPLOSION_BLOCK_FILTERS: crate::native::HookList<abi::ExplosionBlocksFn> =
    crate::native::HookList::new();
static RECIPE_TAKEN_CALLBACKS: crate::native::HookList<abi::RecipeTakenFn> =
    crate::native::HookList::new();
static RECIPE_DROPPED_CALLBACKS: crate::native::HookList<abi::RecipeDroppedFn> =
    crate::native::HookList::new();
static RECIPE_OBSERVER_INSTALLED: OnceLock<bool> = OnceLock::new();
static RECIPE_PERMISSIONS: crate::native::HookList<abi::RecipePermissionFn> =
    crate::native::HookList::new();
static EXPLOSION_RESISTANCE_CALLBACKS: crate::native::HookList<abi::ExplosionResistanceFn> =
    crate::native::HookList::new();

unsafe extern "C" fn register_entity_reach_from_blocks(reg: abi::Reg, item: Str) -> i32 {
    // SAFETY: reg is the active registration, and the item string is borrowed.
    let staging = unsafe { crate::native::staging(reg) };
    // SAFETY: the ABI borrows the item identifier for this registration call.
    let item = unsafe { item.str() };
    // Only the exact item created by this registration may be admitted.
    if !staging.content_item_index.contains_key(item) {
        return abi::code::INVALID_DEFINITION;
    }
    let slot = &mut staging.pre_actions.entity_reach_from_blocks;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(item.into());
    abi::code::OK
}

fn within_block_reach(distance_squared: f64, block_reach: f64, visible: bool) -> bool {
    let reach = if visible {
        block_reach
    } else {
        block_reach - 3.0
    };
    let bound = reach * reach;
    distance_squared.is_finite()
        && bound.is_finite()
        && distance_squared >= 0.0
        && reach > 0.0
        && distance_squared <= bound
}

fn dispatch_entity_reach_from_blocks(player: &Player, target: &dyn EntityBase) -> bool {
    let Some(items) = ENTITY_REACH_FROM_BLOCKS.snapshot() else {
        return false;
    };
    let inventory = player.inventory();
    let main = inventory.get_stack_in_hand(Hand::Right);
    let off = inventory.get_stack_in_hand(Hand::Left);
    if !items.iter().any(|item| {
        [&main, &off]
            .into_iter()
            .any(|stack| !stack.is_empty() && stack.item.registry_key == item.as_str())
    }) {
        return false;
    }
    let player_entity = player.get_entity();
    let target = target.get_entity();
    // The owner packet endpoint already checked identity, world and ordinary admission.
    within_block_reach(
        player_entity
            .pos
            .load()
            .squared_distance_to_vec(&target.pos.load()),
        player.block_interaction_range(),
        player_entity.has_line_of_sight(target),
    )
}

#[test]
fn entity_reach_from_blocks_has_closed_center_and_occlusion_bounds() {
    assert!(within_block_reach(7.5 * 7.5, 7.5, true));
    assert!(!within_block_reach(7.51 * 7.51, 7.5, true));
    assert!(within_block_reach(4.5 * 4.5, 7.5, false));
    assert!(!within_block_reach(4.51 * 4.51, 7.5, false));
    assert!(!within_block_reach(1.0, 2.0, false));
    assert!(!within_block_reach(f64::NAN, 7.5, true));
    assert!(!within_block_reach(1.0, f64::INFINITY, true));
}

unsafe extern "C" fn on_recipe_taken(reg: abi::Reg, callback: abi::RecipeTakenFn) -> i32 {
    // SAFETY: reg is the active registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .recipe_taken;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

unsafe extern "C" fn on_recipe_permission(reg: abi::Reg, callback: abi::RecipePermissionFn) -> i32 {
    // SAFETY: reg is the active registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .recipe_permission;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

unsafe extern "C" fn on_recipe_dropped(reg: abi::Reg, callback: abi::RecipeDroppedFn) -> i32 {
    // SAFETY: reg is the active registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .recipe_dropped;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

fn dispatch_recipe_permission(player: &Player, inputs: &[ItemStack], result: &ItemStack) -> bool {
    let Some(callbacks) = RECIPE_PERMISSIONS.snapshot() else {
        return true;
    };
    let Some(result) = result.to_nbt() else {
        return true;
    };
    let result = pumpkin_nbt::Nbt::from(result).write_canonical();
    let world = player.world();
    let player: &dyn EntityBase = player;
    inputs
        .iter()
        .filter(|stack| !stack.is_empty())
        .all(|input| {
            let Some(saved) = input.to_nbt() else {
                return false;
            };
            let saved = pumpkin_nbt::Nbt::from(saved).write_canonical();
            callbacks.iter().all(|callback| {
                // SAFETY: world, player and both saved stacks are borrowed synchronously.
                unsafe {
                    callback(
                        Arc::as_ptr(&world).cast(),
                        (&raw const player).cast(),
                        Str::new(&saved),
                        Str::new(&result),
                    )
                }
            })
        })
}

unsafe extern "C" fn on_explosion_resistance(
    reg: abi::Reg,
    callback: abi::ExplosionResistanceFn,
) -> i32 {
    // SAFETY: reg is the active registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .explosion_resistance;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

fn dispatch_recipe_taken(player: &Player, stack: &ItemStack, dropped: Option<i32>) {
    let taken = RECIPE_TAKEN_CALLBACKS.snapshot();
    let dropped_callbacks = dropped
        .is_some()
        .then(|| RECIPE_DROPPED_CALLBACKS.snapshot())
        .flatten();
    if taken.is_none() && dropped_callbacks.is_none() {
        return;
    }
    let Some(saved) = stack
        .to_nbt()
        .map(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical())
    else {
        return;
    };
    let world = player.world();
    let player: &dyn EntityBase = player;
    if let Some(callbacks) = taken {
        for &callback in callbacks.iter() {
            // SAFETY: world, player and saved stack are live during the call.
            unsafe {
                callback(
                    Arc::as_ptr(&world).cast(),
                    (&raw const player).cast(),
                    Str::new(&saved),
                );
            };
        }
    }
    if let Some(callbacks) = dropped_callbacks
        && let Some(item) = dropped.and_then(|id| world.get_entity_by_id(id))
    {
        let item: &dyn EntityBase = item.as_ref();
        if item.get_item_entity().is_some() {
            for &callback in callbacks.iter() {
                // SAFETY: world, player, item and stack are borrowed during the callback.
                unsafe {
                    callback(
                        Arc::as_ptr(&world).cast(),
                        (&raw const player).cast(),
                        (&raw const item).cast(),
                        Str::new(&saved),
                    );
                }
            }
        }
    }
}

unsafe extern "C" fn put_resistance(
    ctx: *mut std::ffi::c_void,
    position: abi::Pos,
    resistance: f32,
) {
    if !resistance.is_finite() || resistance < 0.0 {
        return;
    }
    // SAFETY: the synchronous host dispatch owns the output vector.
    let output = unsafe { &mut *ctx.cast::<Vec<(BlockPos, f32)>>() };
    output.push((crate::content::block_pos(position), resistance));
}

fn gather_explosion_resistance(world: &World) -> Vec<(BlockPos, f32)> {
    let Some(callbacks) = EXPLOSION_RESISTANCE_CALLBACKS.snapshot() else {
        return Vec::new();
    };
    let mut output = Vec::new();
    for &callback in callbacks.iter() {
        // SAFETY: world and output are borrowed for the synchronous callback.
        unsafe {
            callback(
                ptr::from_ref(world).cast(),
                (&raw mut output).cast(),
                put_resistance,
            );
        };
    }
    output
}

unsafe extern "C" fn on_player_mined_loot(
    reg: abi::Reg,
    tool: Str,
    callback: abi::PlayerMinedLootFn,
) -> i32 {
    if tool.len == 0 || tool.len > 255 || tool.ptr.is_null() {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: the tool ID and staging are borrowed for this registration.
    let Ok(tool) = std::str::from_utf8(unsafe { tool.bytes() }) else {
        return abi::code::INVALID_DEFINITION;
    };
    let Some((namespace, name)) = tool.split_once(':') else {
        return abi::code::INVALID_DEFINITION;
    };
    if namespace.is_empty() || name.is_empty() {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: registration remains active during this call.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .mined_loot;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some((
        tool.strip_prefix("minecraft:").unwrap_or(tool).to_owned(),
        callback,
    ));
    abi::code::OK
}

fn intercepts_mined_loot(tool: &ItemStack) -> bool {
    MINED_LOOT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(tool.item.registry_key)
}

fn dispatch_mined_loot(
    world: &World,
    player: &Player,
    position: BlockPos,
    state: BlockStateId,
    tool: &ItemStack,
    drops: &mut [ItemStack],
) {
    let Some(callback) = MINED_LOOT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(tool.item.registry_key)
        .copied()
    else {
        return;
    };
    let encode = |stack: &ItemStack| {
        stack
            .to_nbt()
            .map(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical())
            .filter(|saved| saved.len() <= abi::MAX_STACK_BYTES)
    };
    let Some(tool) = encode(tool) else { return };
    let Some(saved) = drops.iter().map(encode).collect::<Option<Vec<_>>>() else {
        return;
    };
    let raw: Vec<_> = saved.iter().map(|stack| Str::new(stack)).collect();
    let mut consumed = vec![0; raw.len()];
    let player: &dyn EntityBase = player;
    // SAFETY: world, player and stack descriptors stay live and consumed is disjoint.
    let accepted = unsafe {
        callback(
            ptr::from_ref(world).cast(),
            ptr::from_ref(&player).cast(),
            abi::Pos {
                x: position.0.x,
                y: position.0.y,
                z: position.0.z,
            },
            state.as_u32(),
            Str::new(&tool),
            raw.as_ptr(),
            consumed.as_mut_ptr(),
            raw.len(),
        )
    };
    if accepted
        && drops
            .iter()
            .zip(&consumed)
            .all(|(stack, &count)| count <= stack.item_count)
    {
        for (stack, count) in drops.iter_mut().zip(consumed) {
            stack.set_count(stack.item_count - count);
        }
    }
}

unsafe extern "C" fn on_entity_block_placement(
    reg: abi::Reg,
    callback: abi::EntityBlockPlacementFn,
) -> i32 {
    // SAFETY: registration is active for this call.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .entity_block_placement;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

fn dispatch_entity_block_placement(
    world: &World,
    source: Option<&dyn EntityBase>,
    position: BlockPos,
    state: pumpkin_data::BlockStateId,
) -> bool {
    let Some(callbacks) = ENTITY_BLOCK_PLACEMENTS.snapshot() else {
        return true;
    };
    let source = source
        .as_ref()
        .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast());
    callbacks.iter().all(|callback| {
        // SAFETY: world and optional source are borrowed until the callback returns.
        unsafe {
            callback(
                ptr::from_ref(world).cast(),
                source,
                abi::Pos {
                    x: position.0.x,
                    y: position.0.y,
                    z: position.0.z,
                },
                state.as_u32(),
            )
        }
    })
}

unsafe extern "C" fn on_global_block_permission(
    reg: abi::Reg,
    callback: abi::GlobalBlockPermissionFn,
) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .global_block_permission;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

unsafe extern "C" fn on_explosion_blocks(reg: abi::Reg, callback: abi::ExplosionBlocksFn) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .explosion_blocks;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

pub fn dispatch_global_block_permission(
    world: &World,
    player: &Player,
    pos: BlockPos,
    state: pumpkin_data::BlockStateId,
    placing: bool,
) -> bool {
    let Some(callbacks) = GLOBAL_BLOCK_PERMISSIONS.snapshot() else {
        return true;
    };
    let entity: &dyn EntityBase = player;
    let context = abi::GlobalBlockPermissionContext {
        world: ptr::from_ref(world).cast(),
        player: ptr::from_ref(&entity).cast(),
        position: abi::Pos {
            x: pos.0.x,
            y: pos.0.y,
            z: pos.0.z,
        },
        state: state.as_u32(),
        placing,
        creative: player.is_creative(),
        sneaking: player.get_entity().is_sneaking(),
        creative_operator: player.can_use_game_master_blocks(),
    };
    callbacks.iter().all(|callback| {
        // SAFETY: context and handles remain borrowed for the synchronous decision.
        unsafe { callback(&raw const context) }
    })
}

fn dispatch_explosion_blocks(
    world: &World,
    source: Option<&dyn EntityBase>,
    blocks: &mut Vec<BlockPos>,
) {
    let Some(callbacks) = EXPLOSION_BLOCK_FILTERS.snapshot() else {
        return;
    };
    let creative_operator = source
        .and_then(EntityBase::get_player)
        .is_some_and(Player::can_use_game_master_blocks);
    let source_raw = source
        .as_ref()
        .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast());
    for &callback in callbacks.iter() {
        if blocks.is_empty() {
            break;
        }
        let positions: Vec<_> = blocks
            .iter()
            .map(|pos| abi::Pos {
                x: pos.0.x,
                y: pos.0.y,
                z: pos.0.z,
            })
            .collect();
        let mut allowed = vec![1u8; positions.len()];
        // SAFETY: the handles and both disjoint arrays are valid during the callback.
        if !unsafe {
            callback(
                ptr::from_ref(world).cast(),
                source_raw,
                creative_operator,
                positions.as_ptr(),
                allowed.as_mut_ptr(),
                positions.len(),
            )
        } {
            blocks.clear();
            break;
        }
        let mut mask = allowed.into_iter();
        blocks.retain(|_| mask.next() == Some(1));
    }
}

static PRE_MINE_CALLBACKS: crate::native::HookList<abi::PreMineFn> = crate::native::HookList::new();
static PRE_ATTACK_CALLBACKS: crate::native::HookList<abi::PreAttackFn> =
    crate::native::HookList::new();
static BLOCK_ATTACK_START_CALLBACKS: crate::native::HookList<abi::BlockAttackStartFn> =
    crate::native::HookList::new();
static PRE_USE_RAY_CALLBACKS: crate::native::HookList<abi::PreUseRayFn> =
    crate::native::HookList::new();

#[derive(Clone, Copy)]
struct UseRayHit {
    actor: i32,
    hand: Hand,
    slot: usize,
    block: BlockPos,
    face: BlockDirection,
    position: Vector3<f64>,
}

thread_local! {
    static ACTIVE_USE_RAY: Cell<Option<UseRayHit>> = const { Cell::new(None) };
    // The current synchronous ray target until its narrow fence binder takes over.
    static NATIVE_FENCE_FALLBACK: Cell<Option<(i32, BlockPos)>> = const { Cell::new(None) };
}

pub fn skip_native_fence_fallback(player: &Player, pos: BlockPos) {
    if NATIVE_FENCE_FALLBACK.get() == Some((player.entity_id(), pos)) {
        NATIVE_FENCE_FALLBACK.set(None);
    }
}

pub fn use_gestures_enabled() -> bool {
    pumpkin_data::content::has_equippable_block_items() || PRE_USE_RAY_CALLBACKS.has_any()
}

unsafe extern "C" fn on_pre_use_ray(reg: abi::Reg, callback: abi::PreUseRayFn) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .pre_use_ray;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

fn dispatch_pre_use_ray(
    player: &Player,
    hand: Hand,
    eye: Vector3<f64>,
    reach: f64,
    hit: &pumpkin_world::clip::BlockHitResult,
) -> PreUseRayResult {
    let Some(callbacks) = PRE_USE_RAY_CALLBACKS.snapshot() else {
        return PreUseRayResult::Pass;
    };
    let world = player.world();
    let held = player.inventory().get_stack_in_hand(hand);
    let bytes = if held.is_empty() {
        Vec::new()
    } else {
        let Some(saved) = held.to_nbt() else {
            return PreUseRayResult::Pass;
        };
        pumpkin_nbt::Nbt::from(saved).write_canonical().to_vec()
    };
    let entity: &dyn EntityBase = player;
    let context = abi::PreUseRayContext {
        world: Arc::as_ptr(&world).cast(),
        player: ptr::from_ref(&entity).cast(),
        stack: Str::new(&bytes),
        eye: [eye.x, eye.y, eye.z],
        end: [hit.location.x, hit.location.y, hit.location.z],
        reach,
        block: abi::Pos {
            x: hit.block_pos.0.x,
            y: hit.block_pos.0.y,
            z: hit.block_pos.0.z,
        },
        face: hit.direction.to_index(),
        block_hit: !hit.is_miss,
        main_hand: hand == Hand::Right,
        sneaking: player.get_entity().is_sneaking(),
        may_build: player.may_build(),
    };
    let target = (!hit.is_miss).then_some((player.entity_id(), hit.block_pos));
    let previous_ray = ACTIVE_USE_RAY.replace(target.map(|(actor, block)| UseRayHit {
        actor,
        hand,
        slot: if hand == Hand::Right {
            usize::from(player.inventory().get_selected_slot())
        } else {
            pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT
        },
        block,
        face: hit.direction,
        position: hit.location,
    }));
    let previous = NATIVE_FENCE_FALLBACK.replace(target);
    let handled = callbacks.iter().any(|callback| {
        // SAFETY: all context handles and snapshot bytes are borrowed for this call.
        unsafe { callback(&raw const context) }
    });
    ACTIVE_USE_RAY.set(previous_ray);
    let fallback = NATIVE_FENCE_FALLBACK.replace(previous);
    if handled {
        PreUseRayResult::Handled
    } else if fallback != target {
        PreUseRayResult::SkipFenceLeash
    } else {
        PreUseRayResult::Pass
    }
}

pub static SECONDARY_USE: abi::SecondaryBlockUseV1 = abi::SecondaryBlockUseV1 {
    size: size_of::<abi::SecondaryBlockUseV1>(),
    use_at: secondary_use_at,
};

unsafe extern "C" fn secondary_use_at(
    raw: abi::WorldRef,
    actor: abi::EntityRef,
    target: abi::Pos,
    expected: u32,
    main_hand: bool,
) -> bool {
    let Some(UseRayHit {
        actor: id,
        hand,
        block: origin,
        ..
    }) = ACTIVE_USE_RAY.get()
    else {
        return false;
    };
    // SAFETY: the active use callback lends the world and player.
    let (Some(world), Some(player)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(actor) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let pos = crate::content::block_pos(target);
    if id != player.entity_id()
        || main_hand != (hand == Hand::Right)
        || !ptr::eq(world, player.world().as_ref())
        || !player.living_entity.is_alive()
        || player.is_spectator()
        || origin.0.x.abs_diff(target.x) > 4
        || origin.0.z.abs_diff(target.z) > 4
        || origin.0.y.abs_diff(target.y) > 1
    {
        return false;
    }
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    if state.as_u32() != expected
        || pumpkin_core::world::is_protected_cell(state)
        || world.is_in_spawn_protection(player, &pos)
        || !crate::lock(&world.worldborder).is_within_bounds(
            f64::from(target.x) + 0.5,
            f64::from(target.z) + 0.5,
            0.0,
        )
        || !dispatch_global_block_permission(world, player, pos, state, false)
        || !crate::content::player_block_permission(world, player, pos, state, false)
    {
        return false;
    }
    let Some(live) = world.get_player_by_uuid(player.gameprofile.id) else {
        return false;
    };
    if !ptr::eq(player, live.as_ref()) {
        return false;
    }
    let active = ACTIVE_USE_RAY.take();
    let consumed =
        pumpkin_core::net::java::JavaClient::use_secondary_block(&live, hand, pos, state);
    ACTIVE_USE_RAY.set(active);
    consumed
}

unsafe extern "C" fn settle_growth_at_use_ray(
    raw: abi::WorldRef,
    actor: abi::EntityRef,
    edit: *const abi::UseRayGrowth,
) -> bool {
    let Some(hit) = ACTIVE_USE_RAY.get() else {
        return false;
    };
    // SAFETY: the active use ray lends the handles and this descriptor.
    let (Some(world), Some(player), Some(edit)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
            edit.as_ref(),
        )
    }) else {
        return false;
    };
    if player.entity_id() != hit.actor
        || !ptr::eq(world, player.world().as_ref())
        || !player.may_build()
        || !player.living_entity.is_alive()
    {
        return false;
    }
    if !crate::player_transactions::settle_growth(
        world,
        player,
        hit.slot,
        hit.block,
        hit.position,
        edit,
    ) {
        return false;
    }
    // Vanilla 1505 data 0 uses the standard count and samples the grown cell.
    world.sync_world_event(
        pumpkin_data::world::WorldEvent::ParticlesAndSoundPlantGrowth,
        hit.block,
        0,
    );
    true
}

unsafe extern "C" fn exchange_at_use_ray(
    raw: abi::WorldRef,
    player: abi::EntityRef,
    target: abi::Pos,
    expected_state: u32,
    main_hand: bool,
    expected: Str,
    output: Str,
) -> bool {
    // SAFETY: the current use callback lends the world and player.
    let (Some(world), Some(player)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let pos = crate::content::block_pos(target);
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return false;
    };
    if !ptr::eq(world, player.world().as_ref())
        || state.as_u32() != expected_state
        || player.is_spectator()
        || world.is_in_spawn_protection(player, &pos)
        || !crate::lock(&world.worldborder).is_within_bounds(
            f64::from(target.x) + 0.5,
            f64::from(target.z) + 0.5,
            -0.3,
        )
        || !dispatch_global_block_permission(world, player, pos, state, false)
    {
        return false;
    }
    let hand = if main_hand { Hand::Right } else { Hand::Left };
    // SAFETY: the callback lends the exact held and output stack images.
    if !unsafe { crate::player_transactions::exchange_hand(world, player, hand, expected, output) }
    {
        return false;
    }
    player.swing_hand(hand, true);
    true
}

unsafe extern "C" fn on_block_attack_start(
    reg: abi::Reg,
    callback: abi::BlockAttackStartFn,
) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .block_attack_start;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

unsafe extern "C" fn on_pre_mine(reg: abi::Reg, callback: abi::PreMineFn) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { crate::native::staging(reg) }.pre_actions.mine;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

unsafe extern "C" fn on_pre_attack(reg: abi::Reg, callback: abi::PreAttackFn) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { crate::native::staging(reg) }.pre_actions.attack;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

fn register_recipe_actions(actions: &PreActions) {
    if let Some(callback) = actions.recipe_permission
        && !RECIPE_PERMISSIONS.push_if_installed(callback, || {
            pumpkin_core::entity::player::install_recipe_permission_hook(dispatch_recipe_permission)
        })
    {
        tracing::error!("moddedmc: recipe permission hook is already installed");
    }
    if let Some(callback) = actions.recipe_taken {
        if *RECIPE_OBSERVER_INSTALLED.get_or_init(|| {
            pumpkin_core::entity::player::install_recipe_taken_hook(dispatch_recipe_taken)
        }) {
            RECIPE_TAKEN_CALLBACKS.push(callback);
        } else {
            tracing::error!("moddedmc: recipe take hook is already installed");
        }
    }
    if let Some(callback) = actions.recipe_dropped {
        if *RECIPE_OBSERVER_INSTALLED.get_or_init(|| {
            pumpkin_core::entity::player::install_recipe_taken_hook(dispatch_recipe_taken)
        }) {
            RECIPE_DROPPED_CALLBACKS.push(callback);
        } else {
            tracing::error!("moddedmc: recipe take hook is already installed");
        }
    }
}

fn register_mined_loot(actions: &PreActions) {
    let Some((tool, callback)) = &actions.mined_loot else {
        return;
    };
    let mut callbacks = MINED_LOOT.write().unwrap_or_else(PoisonError::into_inner);
    if callbacks.is_empty()
        && !pumpkin_core::block::install_player_mined_loot(
            intercepts_mined_loot,
            dispatch_mined_loot,
        )
    {
        tracing::error!("moddedmc: player mined loot hook is already installed");
    } else if let std::collections::btree_map::Entry::Vacant(entry) = callbacks.entry(tool.clone())
    {
        entry.insert(*callback);
    } else {
        tracing::warn!(%tool, "moddedmc: duplicate player mined loot hook");
    }
}

pub fn register_pre_actions(actions: &PreActions) {
    melee_admission::commit(actions.melee_admission);
    if let Some(item) = &actions.entity_reach_from_blocks
        && !ENTITY_REACH_FROM_BLOCKS.push_if_installed(item.clone(), || {
            install_entity_reach_from_blocks_hook(dispatch_entity_reach_from_blocks)
        })
    {
        tracing::error!("moddedmc: entity reach from blocks hook is already installed");
    }
    crate::native_item_use::commit(&actions.native_item_uses);
    crate::stack_interactions::commit(&actions.stack_interactions);
    crate::stack_interactions::archived::commit(
        &actions.archive_clicks,
        &actions.archive_binding_grants,
        &actions.archive_observers,
        &actions.archive_feedback,
    );
    register_recipe_actions(actions);
    register_mined_loot(actions);
    if let Some(callback) = actions.explosion_resistance
        && !EXPLOSION_RESISTANCE_CALLBACKS.push_if_installed(callback, || {
            pumpkin_core::world::explosion::install_explosion_resistance_hook(|world, values| {
                for (position, resistance) in gather_explosion_resistance(world) {
                    values
                        .entry(position)
                        .and_modify(|previous| *previous = previous.max(resistance))
                        .or_insert(resistance);
                }
            })
        })
    {
        tracing::error!("moddedmc: explosion resistance hook is already installed");
    }
    if let Some(callback) = actions.entity_block_placement
        && !ENTITY_BLOCK_PLACEMENTS.push_if_installed(callback, || {
            pumpkin_core::block::registry::install_entity_block_placement_hook(
                dispatch_entity_block_placement,
            )
        })
    {
        tracing::error!("moddedmc: entity block placement hook is already installed");
    }
    if let Some(callback) = actions.global_block_permission
        && !GLOBAL_BLOCK_PERMISSIONS.push_if_installed(callback, || {
            pumpkin_core::block::registry::install_global_player_block_permission_hook(
                dispatch_global_block_permission,
            )
        })
    {
        tracing::error!("moddedmc: global block permission hook is already installed");
    }
    if let Some(callback) = actions.explosion_blocks
        && !EXPLOSION_BLOCK_FILTERS.push_if_installed(callback, || {
            pumpkin_core::world::explosion::install_explosion_block_filter(
                dispatch_explosion_blocks,
            )
        })
    {
        tracing::error!("moddedmc: explosion block filter is already installed");
    }
    if let Some(callback) = actions.pre_use_ray
        && !PRE_USE_RAY_CALLBACKS.push_if_installed(callback, || {
            pumpkin_core::item::registry::install_pre_use_ray_hook(dispatch_pre_use_ray)
        })
    {
        tracing::error!("moddedmc: pre-use ray hook is already installed");
    }
    if let Some(callback) = actions.block_attack_start
        && !BLOCK_ATTACK_START_CALLBACKS.push_if_installed(callback, || {
            install_block_attack_start_hook(dispatch_block_attack_start)
        })
    {
        tracing::error!("moddedmc: block attack start hook is already installed");
    }
    if let Some(callback) = actions.mine {
        PRE_MINE_CALLBACKS.push(callback);
    }
    if let Some(callback) = actions.attack
        && !PRE_ATTACK_CALLBACKS.push_if_installed(callback, || {
            install_player_pre_attack_hook(dispatch_pre_attack)
        })
    {
        tracing::error!("moddedmc: pre-attack hook is already installed");
    }
}

fn dispatch_block_attack_start(
    player: &Player,
    position: BlockPos,
    state: &pumpkin_data::BlockState,
    face: BlockDirection,
) -> bool {
    let Some(callbacks) = BLOCK_ATTACK_START_CALLBACKS.snapshot() else {
        return false;
    };
    let world = player.world();
    let held = player.inventory().held_item();
    let bytes = held.to_nbt().map_or_else(Vec::new, |saved| {
        pumpkin_nbt::Nbt::from(saved).write_canonical().to_vec()
    });
    let sneaking = player
        .get_entity()
        .sneaking
        .load(std::sync::atomic::Ordering::Relaxed);
    let entity: &dyn EntityBase = player;
    // SAFETY: the world, player and snapshot bytes outlive the synchronous callbacks.
    unsafe {
        dispatch_block_attack_start_callbacks(
            &callbacks,
            &abi::BlockAttackStartContext {
                world: Arc::as_ptr(&world).cast(),
                player: ptr::from_ref(&entity).cast(),
                position: abi::Pos {
                    x: position.0.x,
                    y: position.0.y,
                    z: position.0.z,
                },
                state: state.id.as_u32(),
                face: face.to_index(),
                stack: Str::new(&bytes),
                sneaking,
            },
        )
    }
}

unsafe fn dispatch_block_attack_start_callbacks(
    callbacks: &[abi::BlockAttackStartFn],
    context: &abi::BlockAttackStartContext,
) -> bool {
    callbacks.iter().any(|callback| {
        // SAFETY: the caller keeps the borrowed handles and bytes live for every callback.
        unsafe { callback(context) }
    })
}

pub fn attach_pre_mine(server: &Arc<Server>) {
    server
        .plugin_manager
        .register_blocking::<BlockDamageEvent, _>(
            Arc::new(PreMineHandler),
            EventPriority::Lowest,
            None,
        );
}

struct PreMineHandler;

impl EventRwHandler<BlockDamageEvent> for PreMineHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<Server>,
        event: &'a mut BlockDamageEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled() || event.player.is_spectator() {
                return;
            }
            let Some(callbacks) = PRE_MINE_CALLBACKS.snapshot() else {
                return;
            };
            let world = event.player.world();
            let Some(state) = world.get_block_state_if_loaded(&event.block_pos) else {
                return;
            };
            if state.is_air() {
                return;
            }
            let player: &dyn EntityBase = event.player.as_ref();
            let position = abi::Pos {
                x: event.block_pos.0.x,
                y: event.block_pos.0.y,
                z: event.block_pos.0.z,
            };
            // SAFETY: world and player are borrowed until the synchronous dispatch returns.
            unsafe {
                dispatch_pre_mine_callbacks(
                    &callbacks,
                    Arc::as_ptr(&world).cast(),
                    ptr::from_ref(&player).cast(),
                    position,
                    state.id.as_u32(),
                );
            }
        })
    }
}

fn dispatch_pre_attack(player: &Player, target: &dyn EntityBase) {
    let Some(callbacks) = PRE_ATTACK_CALLBACKS.snapshot() else {
        return;
    };
    let world = player.world();
    let player: &dyn EntityBase = player;
    // SAFETY: world and both entities are borrowed until the synchronous dispatch returns.
    unsafe {
        dispatch_pre_attack_callbacks(
            &callbacks,
            Arc::as_ptr(&world).cast(),
            ptr::from_ref(&player).cast(),
            ptr::from_ref(&target).cast(),
        );
    }
}

unsafe fn dispatch_pre_mine_callbacks(
    callbacks: &[abi::PreMineFn],
    world: abi::WorldRef,
    player: abi::EntityRef,
    position: abi::Pos,
    state: u32,
) {
    for callback in callbacks {
        // SAFETY: the caller keeps the borrowed handles live for every callback.
        unsafe { callback(world, player, position, state) };
    }
}

unsafe fn dispatch_pre_attack_callbacks(
    callbacks: &[abi::PreAttackFn],
    world: abi::WorldRef,
    player: abi::EntityRef,
    target: abi::EntityRef,
) {
    for callback in callbacks {
        // SAFETY: the caller keeps the borrowed handles live for every callback.
        unsafe { callback(world, player, target) };
    }
}

static BREWED_POTION_CALLBACKS: crate::native::HookList<abi::BrewedPotionFn> =
    crate::native::HookList::new();

unsafe extern "C" fn on_brewed_potion(reg: abi::Reg, callback: abi::BrewedPotionFn) -> i32 {
    // SAFETY: reg is the active mod registration.
    let slot = &mut unsafe { crate::native::staging(reg) }.brewed_potion;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

pub fn register_brewed_potion(callback: Option<abi::BrewedPotionFn>) {
    let Some(callback) = callback else { return };
    if !BREWED_POTION_CALLBACKS.push_if_installed(callback, || {
        install_brewed_potion_hook(dispatch_brewed_potion)
    }) {
        tracing::error!("moddedmc: brewed potion hook is already installed");
    }
}

fn dispatch_brewed_potion(player: &Player, stack: &ItemStack) {
    let Some(callbacks) = BREWED_POTION_CALLBACKS.snapshot() else {
        return;
    };
    let Some(saved) = stack
        .to_nbt()
        .map(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical())
    else {
        return;
    };
    let item = stack.item.identifier();
    let world = player.world();
    let player: &dyn EntityBase = player;
    for &callback in callbacks.iter() {
        // SAFETY: the world, player and slices are borrowed for the synchronous callback.
        unsafe {
            callback(
                Arc::as_ptr(&world).cast(),
                (&raw const player).cast(),
                Str::new(item.as_bytes()),
                Str::new(&saved),
            );
        }
    }
}

pub static PLAYER_STACK_DATA: abi::PlayerStackDataV2 = abi::PlayerStackDataV2 {
    base: abi::PlayerStackDataV1 {
        size: size_of::<abi::PlayerStackDataV2>(),
        compare: compare_player_stack_data,
        compare_lodestone: compare_player_lodestone,
    },
    compare_lodestone_debit: compare_player_lodestone_debit,
};

mod potion_checkpoint;

pub static PLACED_CONSUMABLE: abi::PlacedConsumableV1 = abi::PlacedConsumableV1 {
    size: std::mem::size_of::<abi::PlacedConsumableV1>(),
    finish: potion_checkpoint::finish_placed,
};

pub static PLACED_CONSUMABLE_V2: abi::PlacedConsumableV2 = abi::PlacedConsumableV2 {
    base: abi::PlacedConsumableV1 {
        size: std::mem::size_of::<abi::PlacedConsumableV2>(),
        finish: potion_checkpoint::finish_placed,
    },
    finish_cells: potion_checkpoint::finish_placed_cells,
};

pub static PLACED_CONSUMABLE_V3: abi::PlacedConsumableV3 = abi::PlacedConsumableV3 {
    base: abi::PlacedConsumableV2 {
        base: abi::PlacedConsumableV1 {
            size: std::mem::size_of::<abi::PlacedConsumableV3>(),
            finish: potion_checkpoint::finish_placed,
        },
        finish_cells: potion_checkpoint::finish_placed_cells,
    },
    finish_archive_cells: potion_checkpoint::finish_placed_archive_cells,
};

pub static PLAYER_FOOD: abi::PlayerFoodV5 = abi::PlayerFoodV5 {
    base: abi::PlayerFoodV4 {
        base: abi::PlayerFoodV3 {
            base: abi::PlayerFoodV2 {
                base: abi::PlayerFoodV1 {
                    size: size_of::<abi::PlayerFoodV5>(),
                    eat: eat_food,
                },
                finish_consumable,
            },
            finish_archive: crate::player_transactions::finish_food_archive,
        },
        finish_potion_archive: potion_checkpoint::finish,
    },
    describe_consumable: potion_checkpoint::describe,
    finish_consumable_archive: potion_checkpoint::finish_consumable,
};

unsafe extern "C" fn finish_consumable(raw: abi::EntityRef, stack: Str, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed for this synchronous call.
    let (Some(base), Some(stack)) = (
        unsafe { crate::content::entity(raw) },
        crate::stacks::read_stack(stack),
    ) else {
        return false;
    };
    let Some(remainder) = base
        .get_living_entity()
        .and_then(|living| living.finish_detached_consumable(base, &stack))
    else {
        return false;
    };
    let bytes = remainder
        .to_nbt()
        .map_or_default(|saved| pumpkin_nbt::Nbt::from(saved).write_canonical());
    // SAFETY: the canonical remainder lives during the synchronous sink call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn eat_food(
    raw: abi::EntityRef,
    nutrition: u8,
    saturation_modifier: f32,
    always_edible: bool,
    stat: Str,
) -> bool {
    let saturation = f32::from(nutrition) * 2.0 * saturation_modifier;
    if nutrition == 0 || !saturation.is_finite() || saturation_modifier < 0.0 {
        return false;
    }
    // SAFETY: entity and stat are borrowed for the call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    // SAFETY: the stat identifier is borrowed for this call.
    let stat = unsafe { stat.str() };
    let stat_id = if stat.is_empty() {
        None
    } else {
        let Some(id) = crate::mobs::custom_stat_id(stat) else {
            return false;
        };
        Some(id)
    };
    if player.is_spectator() || !player.living_entity.is_alive() || !player.can_eat(always_edible) {
        return false;
    }
    player.hunger_manager.eat(player, nutrition, saturation);
    if let Some(id) = stat_id {
        player.increment_stat(pumpkin_data::statistic::StatisticCategory::Custom, id, 1);
    }
    true
}

pub static PLAYER_EXPERIENCE: abi::PlayerExperienceV4 = abi::PlayerExperienceV4 {
    base: abi::PlayerExperienceV3 {
        base: abi::PlayerExperienceV2 {
            base: abi::PlayerExperienceV1 {
                size: size_of::<abi::PlayerExperienceV4>(),
                balance: experience_balance,
                compare: compare_experience_balance,
            },
            compare_with: compare_experience_with,
        },
        compare_archive: compare_experience_archive,
    },
    award: award_experience_mending,
};

unsafe extern "C" fn award_experience_mending(raw: abi::PlayerRef, points: i32) -> bool {
    // SAFETY: the player is borrowed for this synchronous call.
    let Some(player) = (unsafe { crate::native::player(raw) }) else {
        return false;
    };
    if points <= 0 || !has_staged_hand_use(player) {
        return player
            .try_award_experience_mending(points, None, |_| {})
            .is_some();
    }
    // A block callback may have already edited its local copy. The award
    // must see that replacement, while validating the original live slot.
    let Ok(TransactionAccess::Block(hand)) = transaction_hand(player) else {
        return false;
    };
    let Some(original) = HAND_USE.get().and_then(|used| used.original) else {
        return false;
    };
    // SAFETY: both pointers belong to this active synchronous block callback.
    // Clone before publishing, since mirror writes to the staged copy.
    let (staged, original) = unsafe { ((&*hand.stack).clone(), (&*original).clone()) };
    let expected = if hand.committed() { &staged } else { &original };
    player
        .try_award_experience_mending(points, Some((hand.slot, expected, &staged)), |stack| {
            hand.mirror(hand.slot, stack);
        })
        .is_some()
}

unsafe extern "C" fn compare_experience_archive(
    raw: abi::PlayerRef,
    expected: i32,
    replacement: i32,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: both descriptors are borrowed for this call.
    let (Some(player), Some(archive)) = (unsafe { (crate::native::player(raw), archive.as_ref()) })
    else {
        return false;
    };
    let Some(archive) = crate::block_output::archive_edit(archive) else {
        return false;
    };
    commit_experience_archive(player, expected, replacement, archive).is_some()
}

fn commit_experience_archive(
    player: &Player,
    expected: i32,
    replacement: i32,
    archive: crate::menu_checkpoint::transfer::Edit,
) -> Option<()> {
    use crate::menu_checkpoint::transfer::{
        Edit, Target, Transfer,
        player::{PlayerStorage, experience_image, write_experience},
    };
    use crate::saved_data::{self, TransferOutcome};
    if expected < 0 || replacement < 0 || expected == replacement || has_staged_hand_use(player) {
        return None;
    }
    let world = player.world();
    let server = world.server.upgrade()?;
    let storage = &server.player_data_storage;
    if storage.save_root()? != world.level.level_folder.root_folder
        || player.get_entity().is_removed()
    {
        return None;
    }
    let id = player.gameprofile.id;
    storage.with_transfer_save(player, |save| {
        let before = experience_image(&save.nbt)?;
        if before.as_slice() != expected.to_le_bytes() {
            return None;
        }
        let mut after = save.nbt.clone();
        write_experience(&mut after, replacement)?;
        let transfer = Transfer {
            id: uuid::Uuid::new_v4(),
            edits: vec![
                archive,
                Edit {
                    target: Target::PlayerExperience(id),
                    before: Some(before.clone()),
                    after: Some(experience_image(&after)?),
                },
            ],
        };
        player
            .compare_experience_balance_with(expected, replacement - expected, || {
                let Ok(persisted) =
                    storage.save_menu_preimage(&id, save.before_order, save.nbt.clone())
                else {
                    return false;
                };
                if experience_image(&persisted).as_ref() != Some(&before) {
                    return false;
                }
                match saved_data::commit_transfer(
                    &saved_data::world_save_path(&world),
                    &transfer,
                    &mut PlayerStorage(storage),
                ) {
                    TransferOutcome::Applied => true,
                    TransferOutcome::Rejected(_) => false,
                    TransferOutcome::CommittedPending(_) => {
                        saved_data::fail_stop("experience archive transfer requires recovery")
                    }
                }
            })
            .then_some(())
    })
}

unsafe extern "C" fn compare_experience_with(
    player: abi::PlayerRef,
    expected: i32,
    delta: i32,
    ctx: *mut std::ffi::c_void,
    commit: unsafe extern "C" fn(*mut std::ffi::c_void) -> bool,
) -> bool {
    if ctx.is_null() {
        return false;
    }
    // SAFETY: the player handle is borrowed for this call.
    unsafe { crate::native::player(player) }.is_some_and(|player| {
        player.compare_experience_balance_with(expected, delta, || {
            // SAFETY: the callback and context remain valid until this call returns.
            unsafe { commit(ctx) }
        })
    })
}

unsafe extern "C" fn experience_balance(player: abi::PlayerRef) -> i32 {
    // SAFETY: the player reference is borrowed for this call.
    unsafe { crate::native::player(player) }
        .and_then(Player::experience_balance)
        .unwrap_or(-1)
}

unsafe extern "C" fn compare_experience_balance(
    player: abi::PlayerRef,
    expected: i32,
    delta: i32,
) -> bool {
    // SAFETY: the player reference is borrowed for this call.
    unsafe { crate::native::player(player) }
        .is_some_and(|player| player.compare_experience_balance(expected, delta))
}

unsafe extern "C" fn compare_player_stack_data(
    player: abi::PlayerRef,
    item: Str,
    expected: Str,
    replacement: Str,
    replace: bool,
) -> bool {
    // SAFETY: forwarding the borrowed ABI arguments.
    unsafe { compare_player_stack_inner(player, item, expected, replacement, replace, None, 0) }
}

unsafe extern "C" fn compare_player_lodestone(
    player: abi::PlayerRef,
    item: Str,
    expected: Str,
    replacement: Str,
    dimension: Str,
    pos: abi::Pos,
) -> bool {
    // SAFETY: forwarding the borrowed ABI arguments.
    unsafe {
        compare_player_lodestone_debit(player, item, expected, replacement, dimension, pos, 0)
    }
}

unsafe extern "C" fn compare_player_lodestone_debit(
    player: abi::PlayerRef,
    item: Str,
    expected: Str,
    replacement: Str,
    dimension: Str,
    pos: abi::Pos,
    levels: u8,
) -> bool {
    if dimension.len > 256 {
        return false;
    }
    // SAFETY: dimension is borrowed from the caller.
    let Some(tracker) = lodestone_tracker(unsafe { dimension.str() }, pos) else {
        return false;
    };
    // SAFETY: forwarding the borrowed ABI arguments.
    unsafe {
        compare_player_stack_inner(
            player,
            item,
            expected,
            replacement,
            true,
            Some(tracker),
            levels,
        )
    }
}

/// A poisoned lock still yields its guard; only contention fails.
fn try_guard<G>(result: Result<G, std::sync::TryLockError<G>>) -> Option<G> {
    match result {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(error)) => Some(error.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

fn lodestone_tracker(dimension: &str, pos: abi::Pos) -> Option<LodestoneTrackerImpl> {
    let target = if dimension.is_empty() {
        None
    } else {
        if !dimension.contains(':')
            || pos.x.unsigned_abs() > 30_000_000
            || pos.z.unsigned_abs() > 30_000_000
        {
            return None;
        }
        Some(LodestoneTarget {
            dimension: dimension.into(),
            x: pos.x,
            y: pos.y,
            z: pos.z,
        })
    };
    Some(LodestoneTrackerImpl {
        target,
        tracked: false,
    })
}

fn update_lodestone_tracker(stack: &mut ItemStack, tracker: LodestoneTrackerImpl) {
    if tracker.target.is_some() {
        stack.set_data_component(tracker);
    } else {
        stack.remove_data_component(DataComponent::LodestoneTracker);
    }
}

unsafe fn compare_player_stack_inner(
    player: abi::PlayerRef,
    item: Str,
    expected: Str,
    replacement: Str,
    replace: bool,
    tracker: Option<LodestoneTrackerImpl>,
    levels: u8,
) -> bool {
    if expected.len == 0
        || expected.len > abi::MAX_STACK_DATA
        || replacement.len > abi::MAX_STACK_DATA
    {
        return false;
    }
    // SAFETY: caller borrows the player and identifiers/data.
    let (Some(player), Some(item)) = (
        unsafe { crate::native::player(player) },
        Item::from_registry_key(unsafe { item.str() }),
    ) else {
        return false;
    };
    // SAFETY: the expected stack data is borrowed for this call.
    let expected = unsafe { expected.bytes() };
    let matches = |stack: &ItemStack| {
        stack.item_count == 1
            && stack.get_item().id == item.id
            && stack
                .get_data_component::<CustomDataImpl>()
                .and_then(|custom| custom.data.get_byte_array(DATA_KEY))
                .is_some_and(|bytes| {
                    bytes.len() == expected.len()
                        && bytes
                            .iter()
                            .zip(expected)
                            .all(|(a, b)| a.cast_unsigned() == *b)
                })
    };
    let cost = if replace && !player.is_creative() {
        i32::from(levels)
    } else {
        0
    };
    // Some(None): matched without replacing. Some(Some(..)): replaced this slot.
    let commit = |wait: bool| -> Option<Option<(usize, ItemStack)>> {
        let inventory = player.inventory();
        // Same lock order as PlayerInventory::swap_item. While paying, never wait: an
        // enchanting or anvil menu may hold these while it takes levels.
        let mut equipment = if wait {
            crate::lock(&inventory.entity_equipment)
        } else {
            try_guard(inventory.entity_equipment.try_lock())?
        };
        let mut main = if wait {
            crate::write(&inventory.main_inventory)
        } else {
            try_guard(inventory.main_inventory.try_write())?
        };
        let offslot = inventory.equipment_slots.get(&40);
        let mut offhand = offslot.map(|slot| equipment.get(slot));
        let mut indices = main
            .iter()
            .enumerate()
            .filter_map(|(i, s)| matches(s).then_some(i));
        let first = indices.next();
        if indices.next().is_some() {
            return None;
        }
        let off_matches = offhand.as_ref().is_some_and(matches);
        let slot = match (first, off_matches) {
            (Some(i), false) => i,
            (None, true) => 40,
            _ => return None,
        };
        if !replace {
            return Some(None);
        }
        let stack = if slot == 40 {
            offhand.as_mut()?
        } else {
            &mut main[slot]
        };
        // SAFETY: exclusive stack borrow and replacement data are live.
        if !unsafe {
            set_stack_data(
                ptr::from_mut(stack).cast(),
                replacement.ptr,
                replacement.len,
            )
        } {
            return None;
        }
        if let Some(tracker) = tracker {
            update_lodestone_tracker(stack, tracker);
        }
        let updated = stack.clone();
        if slot == 40 {
            equipment.put(offslot?, updated.clone());
        }
        Some(Some((slot, updated)))
    };
    let committed = if cost == 0 {
        commit(true)
    } else {
        player.try_with_experience_debit(cost, || commit(false))
    };
    match committed {
        None => false,
        Some(None) => true,
        Some(Some((slot, updated))) => {
            player.sync_hand_slot(slot, updated);
            true
        }
    }
}

unsafe extern "C" fn add_exhaustion(raw: abi::EntityRef, amount: f32) {
    if !amount.is_finite() || amount < 0.0 {
        return;
    }
    // SAFETY: the callback borrows the entity for this call.
    let entity = unsafe { raw.cast::<&dyn EntityBase>().as_ref() };
    if let Some(player) = entity.and_then(|entity| entity.get_player()) {
        player.add_exhaustion(amount);
    }
}

unsafe extern "C" fn player_sneaking(raw: abi::EntityRef) -> bool {
    // SAFETY: the entity is borrowed for the interaction callback.
    unsafe { raw.cast::<&dyn EntityBase>().as_ref() }
        .and_then(|entity| entity.get_player())
        .is_some_and(|player| player.get_entity().is_sneaking())
}

unsafe extern "C" fn action_bar(raw: abi::EntityRef, message: Str) {
    // SAFETY: the callback borrows the entity for this call.
    let Some(player) =
        (unsafe { raw.cast::<&dyn EntityBase>().as_ref() }).and_then(|entity| entity.get_player())
    else {
        return;
    };
    // SAFETY: the message is borrowed for this call.
    let message = unsafe { message.str() };
    player.send_system_message_raw(&pumpkin_util::text::TextComponent::text(message), true);
}

/// The `custom_data` key that holds a mod's bytes on its item stacks.
const DATA_KEY: &str = "moddedmc:data";

struct ItemUse;

impl ItemBehaviour for ItemUse {
    fn fixed_potion_at_hand_finish(&self, item: u16) -> bool {
        crate::content::fixed_potion_at_hand_finish(item)
    }

    fn reset_rest_at_hand_finish(&self, item: u16) -> bool {
        crate::content::reset_rest_at_hand_finish(item)
    }

    fn vaporize_bucket(&self, item: &Item, world: &World, position: BlockPos) -> bool {
        let Some(callback) = crate::content::fluid_bucket_vaporize(item.registry_key) else {
            return false;
        };
        // SAFETY: the engine lends the world only for this synchronous call.
        unsafe { callback(ptr::from_ref(world).cast(), crate::native::pos(position)) }
    }

    fn dispenser_target(
        &self,
        state: pumpkin_data::BlockStateId,
    ) -> Option<pumpkin_core::item::DispenserTransaction> {
        crate::content::dispenser_target_callback(state).map(|_| {
            crate::projectile_world::dispense_target as pumpkin_core::item::DispenserTransaction
        })
    }

    fn dispenser_transaction(&self, item: u16) -> Option<pumpkin_core::item::DispenserTransaction> {
        crate::native_minecarts::dispenser_transaction(item).or_else(|| {
            crate::content::dispenser_mob_callback(item).map(|_| {
                crate::projectile_world::dispense_mob as pumpkin_core::item::DispenserTransaction
            })
        })
    }

    fn dispenser_behaviour(&self, item: u16) -> Option<pumpkin_core::item::DispenserBehaviour> {
        crate::content::dispenser_callback(item)
            .map(|_| crate::projectile_world::dispense as pumpkin_core::item::DispenserBehaviour)
    }

    fn use_content_item(
        &self,
        item: &Item,
        player: &Player,
        yaw: f32,
        pitch: f32,
        hand: Hand,
    ) -> bool {
        let selected = usize::from(player.inventory().get_selected_slot());
        let current = player.inventory().get_stack_in_hand(hand);
        if current.item.id != item.id || current.is_empty() {
            return false;
        }
        if self.content_use(&current, player, hand, ContentItemUse::Start { yaw, pitch }) {
            return true;
        }
        let Some(callback) = crate::content::use_item_callback(item.id) else {
            return false;
        };
        let inventory = player.inventory();
        let mut stack = current;
        let world = player.world();
        let entity: &dyn EntityBase = player;
        let context = abi::UseItem {
            item: Str::from(item.registry_key),
            yaw,
            pitch,
        };
        let (result, committed) = with_item_hands(
            player,
            hand,
            selected,
            &mut stack,
            None,
            None,
            |stack, _| {
                // SAFETY: the local stack and borrowed world, player and context outlive this call.
                unsafe {
                    callback(
                        ptr::from_ref(world.as_ref()).cast(),
                        ptr::from_ref(&entity).cast(),
                        stack.cast(),
                        &raw const context,
                    )
                }
            },
        );
        if !committed && matches!(result, abi::USE_SUCCESS | abi::USE_CONSUME) {
            inventory.set_stack_in_hand(hand, stack);
        }
        committed || result != abi::USE_PASS
    }

    #[allow(clippy::too_many_lines)]
    fn content_use(
        &self,
        expected: &ItemStack,
        player: &Player,
        hand: Hand,
        event: ContentItemUse,
    ) -> bool {
        if let Some(target) = player.living_entity.content_block_use.load()
            && !matches!(event, ContentItemUse::Start { .. })
        {
            if matches!(event, ContentItemUse::Tick) {
                tick_held_block_use(player, hand, expected, target);
            }
            return true;
        }
        let Some(callback) = item_use_callback(expected.item.id) else {
            return false;
        };
        let inventory = player.inventory();
        let selected_slot = inventory.get_selected_slot();
        let selected = usize::from(selected_slot);
        let mut held = inventory.get_stack_in_hand(hand);
        let start = matches!(event, ContentItemUse::Start { .. });
        let tick = matches!(event, ContentItemUse::Tick);
        let living = &player.living_entity;
        let ordering = std::sync::atomic::Ordering::Relaxed;
        if !held.are_items_and_components_equal(expected)
            || (!start
                && !timed_use_matches(
                    expected,
                    &held,
                    living.content_use_slot.load(ordering),
                    selected_slot,
                ))
        {
            // A moved or replaced stack must never complete against its replacement.
            if tick {
                living.clear_active_hand();
            }
            return !start;
        }
        if tick && matches!(callback, ItemUseCallback::Legacy(_)) {
            return false;
        }
        if start
            && player
                .living_entity
                .item_use_time
                .load(std::sync::atomic::Ordering::Relaxed)
                > 0
        {
            let active = *player
                .living_entity
                .active_hand
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if active == Some(hand) {
                return true;
            }
        }

        let other_hand = match hand {
            Hand::Right => Hand::Left,
            Hand::Left => Hand::Right,
        };
        let held_before = held.clone();
        let mut other = inventory.get_stack_in_hand(other_hand);
        let other_before = other.clone();
        let world = player.world();
        let (phase, hit) = match event {
            ContentItemUse::Start { yaw, pitch } => {
                let eye = player.eye_position();
                let end = eye.add(
                    &(Vector3::rotation_vector(f64::from(pitch), f64::from(yaw))
                        * player.block_interaction_range()),
                );
                let hit = world
                    .clip(&ClipContext::new(
                        eye,
                        end,
                        ClipBlock::Outline,
                        ClipFluid::None,
                    ))
                    .location;
                (abi::ITEM_USE_START, [hit.x, hit.y, hit.z])
            }
            ContentItemUse::Finish => (abi::ITEM_USE_FINISH, [0.0; 3]),
            ContentItemUse::Release => (abi::ITEM_USE_RELEASE, [0.0; 3]),
            ContentItemUse::Tick => (abi::ITEM_USE_TICK, [0.0; 3]),
        };
        let elapsed = if start {
            0
        } else {
            elapsed_use_ticks(
                living.item_use_duration.load(ordering),
                living.item_use_time.load(ordering),
                tick,
            )
        };
        let context = abi::ItemUseContext {
            item: Str::new(held.item.registry_key.as_bytes()),
            hit,
            phase,
            main_hand: hand == Hand::Right,
            creative: player.is_creative(),
        };
        let entity: &dyn EntityBase = player;
        let (result, committed) = with_item_hands(
            player,
            hand,
            selected,
            &mut held,
            Some(&mut other),
            None,
            |held, other| {
                let _locale_request = if phase == abi::ITEM_USE_START {
                    crate::native::LocaleRequest::for_player(player)
                } else {
                    crate::native::LocaleRequest::inactive()
                };
                // SAFETY: both stacks are disjoint locals and the other values are borrowed for this call.
                unsafe {
                    match callback {
                        ItemUseCallback::Legacy(callback) => callback(
                            ptr::from_ref(world.as_ref()).cast(),
                            ptr::from_ref(&entity).cast(),
                            held.cast(),
                            other.cast(),
                            &raw const context,
                        ),
                        ItemUseCallback::Stages(callback) => callback(
                            ptr::from_ref(world.as_ref()).cast(),
                            ptr::from_ref(&entity).cast(),
                            held.cast(),
                            other.cast(),
                            &raw const context,
                            elapsed.min(u32::from(u16::MAX)) as u16,
                        ),
                        ItemUseCallback::Control(callback) => callback(
                            ptr::from_ref(world.as_ref()).cast(),
                            ptr::from_ref(&entity).cast(),
                            held.cast(),
                            other.cast(),
                            &raw const context,
                            elapsed,
                        ),
                    }
                }
            },
        );
        if result == 0 && !committed {
            return false;
        }
        if !committed
            && (!other.are_items_and_components_equal(&other_before)
                || other.item_count != other_before.item_count)
        {
            inventory.set_stack_in_hand(other_hand, other);
        }
        if !committed
            && (!held.are_items_and_components_equal(&held_before)
                || held.item_count != held_before.item_count)
        {
            inventory.set_stack_in_hand(hand, held.clone());
        }
        if start
            && let Some(ticks) = use_start_duration(callback, result)
            && !held.is_empty()
        {
            if matches!(callback, ItemUseCallback::Control(_))
                && (crate::lock(&living.active_hand).is_some()
                    || !timed_use_matches(
                        &held,
                        &inventory.get_stack_in_hand(hand),
                        if hand == Hand::Right {
                            selected_slot
                        } else {
                            u8::MAX
                        },
                        inventory.get_selected_slot(),
                    ))
            {
                return true;
            }
            player.living_entity.set_active_hand(hand, held, ticks);
            if hand == Hand::Right {
                living.content_use_slot.store(selected_slot, ordering);
            }
        } else if tick {
            let current = inventory.get_stack_in_hand(hand);
            if (matches!(callback, ItemUseCallback::Control(_)) && result == abi::ITEM_USE_STOP)
                || current.is_empty()
                || current.item.id != expected.item.id
            {
                living.clear_active_hand();
            } else {
                *living
                    .item_in_use
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(current);
            }
        }
        true
    }

    fn pre_use_on_block(
        &self,
        item: &mut ItemStack,
        player: &Player,
        location: BlockPos,
        face: BlockDirection,
        cursor_pos: Vector3<f32>,
    ) -> BlockActionResult {
        let callback = crate::content::pre_use_on_block_callback(item.item.id);
        dispatch_use_on_block(
            item,
            player,
            location,
            face,
            cursor_pos,
            callback.into_iter(),
            true,
            None,
        )
    }

    fn use_on_block(
        &self,
        item: &mut ItemStack,
        player: &Player,
        location: BlockPos,
        face: BlockDirection,
        cursor_pos: Vector3<f32>,
        _block: &Block,
        _server: &Server,
    ) -> BlockActionResult {
        let callbacks = use_on_block_callbacks(item.item.id);
        dispatch_use_on_block(
            item, player, location, face, cursor_pos, callbacks, false, None,
        )
    }

    fn use_on_block_in_hand(
        &self,
        item: &mut ItemStack,
        player: &Player,
        location: BlockPos,
        face: BlockDirection,
        cursor_pos: Vector3<f32>,
        _block: &Block,
        _server: &Server,
        hand_slot: (Hand, usize),
    ) -> BlockActionResult {
        let callbacks = use_on_block_callbacks(item.item.id);
        dispatch_use_on_block(
            item,
            player,
            location,
            face,
            cursor_pos,
            callbacks,
            false,
            Some(hand_slot),
        )
    }

    fn modify_melee_damage(
        &self,
        item: &Item,
        attacker: &Player,
        target: &dyn EntityBase,
        damage: f32,
    ) -> f32 {
        content_melee_damage(item, attacker, target, damage)
    }

    fn on_successful_melee_hit(
        &self,
        item: &Item,
        attacker: &Player,
        target: &dyn EntityBase,
        damage: f32,
    ) {
        crate::equipment::successful_weapon_hit(item.registry_key, attacker, target, damage);
    }

    fn observes_successful_melee_wear(&self, item: &Item) -> bool {
        crate::equipment::observes_successful_weapon_wear(item.registry_key)
    }

    fn on_successful_melee_wear(
        &self,
        item: &Item,
        attacker: &Player,
        target: &dyn EntityBase,
        damage: f32,
        outcome: &pumpkin_core::item::MeleeWearOutcome,
        accepted_world: &Arc<pumpkin_core::world::World>,
    ) {
        crate::equipment::successful_weapon_wear(
            item.registry_key,
            attacker,
            target,
            damage,
            outcome,
            accepted_world,
        );
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_use_on_block(
    item: &mut ItemStack,
    player: &Player,
    location: BlockPos,
    face: BlockDirection,
    cursor_pos: Vector3<f32>,
    callbacks: impl Iterator<Item = abi::UseOnBlockFn>,
    pre_use: bool,
    hand_slot: Option<(Hand, usize)>,
) -> BlockActionResult {
    let mut callbacks = callbacks.peekable();
    if callbacks.peek().is_none() {
        return BlockActionResult::Pass;
    }
    let world = player.world();
    let id = item.item.registry_key;
    let context = abi::UseOnBlock {
        item: Str::new(id.as_bytes()),
        position: abi::Pos {
            x: location.0.x,
            y: location.0.y,
            z: location.0.z,
        },
        face: face.to_index(),
        hit: [cursor_pos.x, cursor_pos.y, cursor_pos.z],
        sneaking: player
            .get_entity()
            .sneaking
            .load(std::sync::atomic::Ordering::Relaxed),
        creative: player.is_creative(),
    };
    let entity: &dyn EntityBase = player;
    for callback in callbacks {
        let invoke = |stack: *mut ItemStack| {
            // SAFETY: the world, player, stack and context outlive this synchronous callback.
            unsafe {
                callback(
                    ptr::from_ref(world.as_ref()).cast(),
                    ptr::from_ref(&entity).cast(),
                    stack.cast(),
                    &raw const context,
                )
            }
        };
        let result = if let Some((hand, selected)) = hand_slot {
            let (result, committed) = with_item_hands(
                player,
                hand,
                selected,
                item,
                None,
                Some(ItemPlacementClick {
                    world: Arc::as_ptr(&world),
                    position: location,
                    face,
                    cursor_pos,
                }),
                |stack, _| invoke(stack),
            );
            if committed {
                return BlockActionResult::ConsumeWithHandCommit;
            }
            result
        } else {
            let _guard = BorrowedHandGuard::item_on_block(player);
            invoke(ptr::from_mut(item))
        };
        match result {
            abi::USE_SUCCESS => return BlockActionResult::Success,
            abi::USE_CONSUME => return BlockActionResult::Consume,
            abi::USE_FAIL => return BlockActionResult::Fail,
            abi::USE_SKIP_BLOCK_USE if pre_use => return BlockActionResult::SkipBlockUse,
            _ => {}
        }
    }
    BlockActionResult::Pass
}

fn compose_primary_damage(
    original: f32,
    item_phase: impl FnOnce(f32) -> f32,
    equipment_phase: impl FnOnce(f32) -> f32,
    target_phase: impl FnOnce(f32) -> f32,
) -> f32 {
    fn checked(value: f32, fallback: f32) -> f32 {
        if value.is_finite() && value >= 0.0 {
            value
        } else {
            fallback
        }
    }
    let owned = checked(item_phase(original), original);
    let equipped = checked(equipment_phase(owned), owned);
    checked(target_phase(equipped), equipped)
}

fn content_melee_damage(
    item: &Item,
    attacker: &Player,
    target: &dyn EntityBase,
    damage: f32,
) -> f32 {
    let owner = crate::content::melee_damage_owner(item.id);
    let callback = owner.and_then(|(_, callback)| callback);
    compose_primary_damage(
        damage,
        |original| {
            let Some(callback) = callback else {
                return original;
            };
            let kind = crate::mobs::registered_kind(target).unwrap_or("");
            // SAFETY: both IDs are borrowed for this synchronous call.
            unsafe {
                callback(
                    Str::new(item.registry_key.as_bytes()),
                    Str::new(kind.as_bytes()),
                    original,
                )
            }
        },
        |owned| crate::equipment::weapon_hit(item.registry_key, attacker, target, owned),
        |equipped| {
            owner.map_or(equipped, |(owner, callback)| {
                crate::mobs::apply_foreign_target_melee(
                    item,
                    attacker,
                    target,
                    owner,
                    callback.is_some(),
                    equipped,
                )
            })
        },
    )
}

pub fn install() -> bool {
    install_content_behaviour(Arc::new(ItemUse))
}

/// # Safety
/// `raw` is the stack a use callback passed, still live and not otherwise borrowed.
pub const unsafe fn stack<'a>(raw: abi::StackRef) -> Option<&'a mut ItemStack> {
    // SAFETY: the caller's contract.
    unsafe { raw.cast::<ItemStack>().as_mut() }
}

unsafe extern "C" fn stack_count(raw: abi::StackRef) -> u32 {
    // SAFETY: the stack is live for the callback.
    // A command can leave an AIR stack with a positive raw count; it is
    // nevertheless an empty hand under vanilla ItemStack semantics.
    unsafe { stack(raw) }
        .filter(|stack| !stack.is_empty())
        .map_or(0, |stack| u32::from(stack.item_count))
}

unsafe extern "C" fn stack_shrink(raw: abi::StackRef, count: u32) {
    if committed_stack(raw) {
        return;
    }
    // SAFETY: the stack is live for the callback.
    if let Some(stack) = unsafe { stack(raw) } {
        let count = u8::try_from(count).unwrap_or(u8::MAX);
        stack.item_count = stack.item_count.saturating_sub(count);
    }
}

unsafe extern "C" fn stack_data(raw: abi::StackRef, out: *mut u8, capacity: usize) -> usize {
    // SAFETY: the stack is live for the callback.
    let Some(bytes) = unsafe { stack(raw) }
        .and_then(|stack| stack.get_data_component::<CustomDataImpl>())
        .and_then(|custom| custom.data.get_byte_array(DATA_KEY))
    else {
        return usize::MAX;
    };
    if !out.is_null() {
        for (i, byte) in bytes.iter().take(capacity).enumerate() {
            // SAFETY: `out` has room for `capacity` bytes and `i` is below it.
            unsafe { out.add(i).write(byte.cast_unsigned()) };
        }
    }
    bytes.len()
}

unsafe extern "C" fn set_stack_data(raw: abi::StackRef, data: *const u8, len: usize) -> bool {
    if committed_stack(raw) {
        return false;
    }
    // SAFETY: the stack is live for the callback.
    let Some(stack) = (unsafe { stack(raw) }) else {
        return false;
    };
    if len > abi::MAX_STACK_DATA || (len > 0 && data.is_null()) {
        return false;
    }
    let mut compound = stack
        .get_data_component::<CustomDataImpl>()
        .map_or_else(NbtCompound::new, |custom| custom.data.clone());
    if len == 0 {
        compound.child_tags.remove(DATA_KEY);
    } else {
        // SAFETY: the caller passes `len` readable bytes.
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        let bytes: Box<[i8]> = bytes.iter().map(|b| b.cast_signed()).collect();
        compound.put(DATA_KEY, NbtTag::ByteArray(bytes));
    }
    if compound.is_empty() {
        stack.remove_data_component(DataComponent::CustomData);
    } else {
        stack.set_data_component(CustomDataImpl::new(compound));
    }
    true
}

unsafe extern "C" fn stack_set_lodestone(
    raw: abi::StackRef,
    data: Str,
    dimension: Str,
    pos: abi::Pos,
) -> bool {
    if dimension.len > 256 {
        return false;
    }
    // SAFETY: the dimension string is borrowed for this call.
    let Some(tracker) = lodestone_tracker(unsafe { dimension.str() }, pos) else {
        return false;
    };
    // SAFETY: the callback exclusively borrows the stack and the data is live.
    if !unsafe { set_stack_data(raw, data.ptr, data.len) } {
        return false;
    }
    // SAFETY: the previous call's stack borrow ended.
    let Some(stack) = (unsafe { stack(raw) }) else {
        return false;
    };
    update_lodestone_tracker(stack, tracker);
    true
}

unsafe extern "C" fn cooldown(player: abi::EntityRef, item: Str, ticks: u32) {
    // SAFETY: the player is live for the callback and the id is borrowed for the call.
    let (Some(entity), item) = (
        unsafe { player.cast::<&dyn EntityBase>().as_ref() },
        unsafe { item.str() },
    ) else {
        return;
    };
    if let Some(player) = entity.get_player() {
        player.start_cooldown(item.to_owned(), i32::try_from(ticks).unwrap_or(i32::MAX));
    }
}

unsafe extern "C" fn stack_read(raw: abi::StackRef, out: abi::Sink) -> bool {
    // SAFETY: the stack is live for the callback.
    let Some(saved) = unsafe { stack(raw) }.and_then(|stack| stack.to_nbt()) else {
        return false;
    };
    let bytes = pumpkin_nbt::Nbt::from(saved).write_canonical();
    // SAFETY: the bytes are live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn stack_write(raw: abi::StackRef, nbt: Str) -> bool {
    if committed_stack(raw) {
        return false;
    }
    // SAFETY: the stack is live for the callback.
    let Some(stack) = (unsafe { stack(raw) }) else {
        return false;
    };
    if nbt.len == 0 {
        *stack = ItemStack::EMPTY.clone();
        return true;
    }
    let Some(replacement) = crate::stacks::read_stack(nbt) else {
        return false;
    };
    *stack = replacement;
    true
}

/// The held stack a content block's use callback is changing. Pumpkin hands the callback a copy
/// and writes it back to `hand` afterwards, where vanilla passes the live slot.
#[derive(Clone, Copy)]
struct HandUse {
    player: *const Player,
    hand: Hand,
    stack: *mut ItemStack,
    original: Option<*const ItemStack>,
    face: Option<u8>,
    transaction: Option<TransactionHand>,
    held_block_ticks: u32,
}

unsafe extern "C" fn held_block_use_ticks(stack: abi::StackRef) -> u32 {
    HAND_USE
        .get()
        .filter(|used| ptr::eq(used.stack.cast(), stack))
        .map_or(0, |used| used.held_block_ticks)
}

unsafe extern "C" fn block_use_hand_side(stack: abi::StackRef) -> i32 {
    let Some(used) = HAND_USE.get().filter(|used| {
        ptr::eq(used.stack.cast(), stack)
            && used
                .transaction
                .is_some_and(|tx| matches!(tx.target, HandTarget::Block(..)))
    }) else {
        return -1;
    };
    // SAFETY: the thread-local guard is installed only during a live player hand callback.
    let player = unsafe { &*used.player };
    let main_is_right = player.config.load().main_hand == Hand::Right;
    i32::from(main_is_right == (used.hand == Hand::Right))
}

unsafe extern "C" fn entity_use_hit(
    target: abi::EntityRef,
    stack: abi::StackRef,
    out: *mut abi::EntityUseHit,
) -> bool {
    if out.is_null() {
        return false;
    }
    let Some(hand) = HAND_USE
        .get()
        .filter(|hand| ptr::eq(hand.stack.cast(), stack))
    else {
        return false;
    };
    let Some(HandTarget::Entity(expected)) = hand.transaction.map(|edit| edit.target) else {
        return false;
    };
    // SAFETY: the target handle is borrowed for the same native callback.
    let Some(target) = (unsafe { crate::content::entity(target) })
        .filter(|target| ptr::eq(target.get_entity(), expected))
    else {
        return false;
    };
    let entity = target.get_entity();
    let Some(relative) = crate::native_entity::clicked_hit_for(entity.entity_id) else {
        return false;
    };
    // A standing or walking Java player's torso is sampled from accepted native motion and look.
    // Preserve the existing look sample for mounts and non-Java player controls.
    let target_yaw = if target.get_player().is_some_and(|player| {
        entity.has_vehicle()
            || !matches!(
                player.client.as_ref(),
                pumpkin_core::net::ClientPlatform::Java(_)
            )
    }) {
        entity.yaw.load()
    } else {
        entity.body_yaw.load()
    };
    let target_pitch = entity.pitch.load();
    if !target_yaw.is_finite() || !target_pitch.is_finite() {
        return false;
    }
    let hit = abi::EntityUseHit {
        relative: abi::Vec3(relative),
        target_yaw,
        target_pitch,
    };
    // SAFETY: the SDK supplied a non-null output for this call.
    unsafe { out.write(hit) };
    true
}

unsafe extern "C" fn block_use_allowed(
    raw: abi::WorldRef,
    actor: abi::EntityRef,
    pos: abi::Pos,
    bypass_spawn_protection: bool,
) -> bool {
    // SAFETY: the world and player are borrowed for the call.
    let (Some(world), Some(player)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(actor).and_then(EntityBase::get_player),
        )
    }) else {
        return false;
    };
    ptr::eq(world, player.world().as_ref())
        && crate::lock(&world.worldborder).contains_block(pos.x, pos.z)
        && (bypass_spawn_protection
            || !world.is_in_spawn_protection(player, &crate::content::block_pos(pos)))
}

unsafe extern "C" fn start_held_block_use(raw: abi::EntityRef, stack: abi::StackRef) -> bool {
    let Some(used) = HAND_USE.get() else {
        return false;
    };
    let Some(tx) = used.transaction else {
        return false;
    };
    let HandTarget::Block(pos, state) = tx.target else {
        return false;
    };
    if !ptr::eq(used.stack.cast(), stack) {
        return false;
    }
    // SAFETY: the raw player is the callback-scoped entity reference.
    let Some(actor) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    if !ptr::eq(actor, used.player) {
        return false;
    }
    // SAFETY: HAND_USE exists only during the synchronous callback and owns these references.
    let (player, held) = unsafe { (&*used.player, &*used.stack) };
    if held.is_empty() {
        return false;
    }
    let living = &player.living_entity;
    if living.content_block_use.load() == Some((pos, state))
        && *crate::lock(&living.active_hand) == Some(used.hand)
    {
        return true;
    }
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let Some(duration) = server.item_registry.get_use_duration(held.item.id) else {
        return false;
    };
    if duration <= 0 {
        return false;
    }
    living.set_active_hand(used.hand, held.clone(), duration);
    if used.hand == Hand::Right {
        living.content_use_slot.store(
            player.inventory().get_selected_slot(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
    living.content_block_use.store(Some((pos, state)));
    true
}

fn tick_held_block_use(player: &Player, hand: Hand, expected: &ItemStack, target: (BlockPos, u32)) {
    let living = &player.living_entity;
    let inventory = player.inventory();
    let mut held = inventory.get_stack_in_hand(hand);
    if !timed_use_matches(
        expected,
        &held,
        living
            .content_use_slot
            .load(std::sync::atomic::Ordering::Relaxed),
        inventory.get_selected_slot(),
    ) {
        living.clear_active_hand();
        return;
    }
    let (pos, state) = target;
    let world = player.world();
    let eye = player.eye_position();
    let (yaw, pitch) = player.rotation();
    let end = eye.add(
        &(Vector3::rotation_vector(f64::from(pitch), f64::from(yaw))
            * player.block_interaction_range()),
    );
    let hit = world.clip(&ClipContext::new(
        eye,
        end,
        ClipBlock::Outline,
        ClipFluid::None,
    ));
    if hit.is_miss
        || hit.block_pos != pos
        || world
            .get_block_state_id_if_loaded(&pos)
            .map(pumpkin_data::BlockStateId::as_u32)
            != Some(state)
    {
        living.clear_active_hand();
        return;
    }
    let Some(callback) = crate::content::use_block_callback(world.get_block(&pos)) else {
        living.clear_active_hand();
        return;
    };
    let context = abi::UseBlock {
        position: abi::Pos {
            x: pos.0.x,
            y: pos.0.y,
            z: pos.0.z,
        },
        state,
        face: hit.direction.to_index(),
        hit: [
            (hit.location.x - f64::from(pos.0.x)) as f32,
            (hit.location.y - f64::from(pos.0.y)) as f32,
            (hit.location.z - f64::from(pos.0.z)) as f32,
        ],
        sneaking: player.get_entity().is_sneaking(),
        creative: player.is_creative(),
        main_hand: hand == Hand::Right,
        with_item: true,
    };
    let ordering = std::sync::atomic::Ordering::Relaxed;
    let elapsed = elapsed_use_ticks(
        living.item_use_duration.load(ordering),
        living.item_use_time.load(ordering),
        true,
    );
    let (result, committed) = use_block(
        callback,
        &world,
        player,
        (&mut held, Some(hand)),
        &context,
        elapsed,
    );
    if !matches!(result, abi::USE_SUCCESS | abi::USE_CONSUME) {
        living.clear_active_hand();
        return;
    }
    if !committed && !timed_use_matches(expected, &held, u8::MAX, u8::MAX) {
        inventory.set_stack_in_hand(hand, held);
    }
    let current = inventory.get_stack_in_hand(hand);
    if current.is_empty() || current.item.id != expected.item.id {
        living.clear_active_hand();
    } else {
        *crate::lock(&living.item_in_use) = Some(current);
    }
}

/// A single block-use hand copy, valid only inside its synchronous callback.
/// The live inventory is authoritative once a transaction changes this slot.
#[derive(Clone, Copy)]
pub struct TransactionHand {
    pub(crate) slot: usize,
    hand: Hand,
    stack: *mut ItemStack,
    committed: *const Cell<bool>,
    world: *const World,
    target: HandTarget,
}

#[derive(Clone, Copy)]
enum HandTarget {
    Block(BlockPos, u32),
    Entity(*const pumpkin_core::entity::Entity),
}

impl TransactionHand {
    pub fn matches(self, player: &Player, slot: usize, expected: &ItemStack) -> bool {
        if self.hand == Hand::Right
            && usize::from(player.inventory().get_selected_slot()) != self.slot
        {
            return false;
        }
        if slot != self.slot {
            return true;
        }
        // SAFETY: the active block callback exclusively lends this stack for
        // synchronous ABI operations, and no borrowed reference escapes.
        let staged = unsafe { &*self.stack };
        crate::player_transactions::same(staged, expected)
    }

    pub fn mirror(self, slot: usize, replacement: &ItemStack) {
        if slot == self.slot {
            // SAFETY: both pointers belong to the still-active block callback.
            unsafe {
                *self.stack = replacement.clone();
                (*self.committed).set(true);
            }
        }
    }

    const fn committed(self) -> bool {
        // SAFETY: the flag belongs to the active block callback.
        unsafe { (*self.committed).get() }
    }
}

thread_local! {
    static HAND_USE: Cell<Option<HandUse>> = const { Cell::new(None) };
    static ITEM_HANDS: Cell<Option<ItemHands>> = const { Cell::new(None) };
    // Only the actual registration owner of an active pre-living callback can
    // request the narrow physical ArmorStand chest exchange.
    static PRE_LIVING_OWNER: Cell<Option<usize>> = const { Cell::new(None) };
    // Track every pending hand writeback, including callbacks that do not
    // use the offer-or-drop hand-copy bridge and nested callbacks.
    static BORROWED_HANDS: RefCell<Vec<BorrowedHand>> = const { RefCell::new(Vec::new()) };
}

struct BorrowedHand {
    player: *const Player,
    disjoint_selected: Option<usize>,
}

pub struct BorrowedHandGuard;

impl BorrowedHandGuard {
    fn new(player: &Player) -> Self {
        BORROWED_HANDS.with_borrow_mut(|hands| {
            hands.push(BorrowedHand {
                player: ptr::from_ref(player),
                disjoint_selected: None,
            });
        });
        Self
    }

    pub(crate) fn item_on_block(player: &Player) -> Self {
        BORROWED_HANDS.with_borrow_mut(|hands| {
            hands.push(BorrowedHand {
                player: ptr::from_ref(player),
                disjoint_selected: Some(usize::from(player.inventory().get_selected_slot())),
            });
        });
        Self
    }
}

impl Drop for BorrowedHandGuard {
    fn drop(&mut self) {
        BORROWED_HANDS.with_borrow_mut(|hands| {
            let _ = hands.pop();
        });
    }
}

#[derive(Clone, Copy)]
pub struct ItemHands {
    player: *const Player,
    held: TransactionHand,
    other: Option<TransactionHand>,
    placement_click: Option<ItemPlacementClick>,
}

#[derive(Clone, Copy)]
struct ItemPlacementClick {
    world: *const World,
    position: BlockPos,
    face: BlockDirection,
    cursor_pos: Vector3<f32>,
}

impl ItemPlacementClick {
    fn hit(self, hand: Hand, position: BlockPos) -> SUseItemOn {
        SUseItemOn {
            hand: VarInt(i32::from(hand == Hand::Left)),
            position,
            face: VarInt(i32::from(self.face.to_index())),
            cursor_pos: self.cursor_pos,
            inside_block: false,
            is_against_world_border: false,
            sequence: VarInt(0),
        }
    }
}

impl ItemHands {
    pub(crate) fn clicked_rail(self, world: &World) -> Option<BlockPos> {
        self.placement_click
            .filter(|click| ptr::eq(click.world, world))
            .map(|click| click.position)
    }
    pub const fn held_slot(self) -> usize {
        self.held.slot
    }

    pub fn active_slot(self, stack: abi::StackRef) -> Option<usize> {
        ptr::eq(self.held.stack, stack.cast::<ItemStack>()).then_some(self.held.slot)
    }

    pub fn contains(self, slot: usize) -> bool {
        self.held.slot == slot || self.other.is_some_and(|hand| hand.slot == slot)
    }

    pub fn matches(self, player: &Player, slot: usize, expected: &ItemStack) -> bool {
        self.held.matches(player, slot, expected)
            && self
                .other
                .is_none_or(|hand| hand.matches(player, slot, expected))
    }

    pub fn mirror(self, slot: usize, replacement: &ItemStack) {
        self.held.mirror(slot, replacement);
        if let Some(other) = self.other {
            other.mirror(slot, replacement);
        }
    }

    fn matches_live(self, player: &Player) -> bool {
        [Some(self.held), self.other]
            .into_iter()
            .flatten()
            .all(|hand| {
                hand.matches(
                    player,
                    hand.slot,
                    &player.inventory().get_stack_in_hand(hand.hand),
                )
            })
    }
}

fn with_item_hands<R>(
    player: &Player,
    hand: Hand,
    selected: usize,
    held: &mut ItemStack,
    other: Option<&mut ItemStack>,
    placement_click: Option<ItemPlacementClick>,
    callback: impl FnOnce(*mut ItemStack, *mut ItemStack) -> R,
) -> (R, bool) {
    let _guard = if placement_click.is_some() {
        BorrowedHandGuard::item_on_block(player)
    } else {
        BorrowedHandGuard::new(player)
    };
    let committed = Cell::new(false);
    let transaction = |hand, stack| TransactionHand {
        slot: match hand {
            Hand::Right => selected,
            Hand::Left => {
                pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT
            }
        },
        hand,
        stack,
        committed: &raw const committed,
        // Item use has no clicked cell; block commits require a non-null world.
        world: ptr::null(),
        target: HandTarget::Block(BlockPos::ZERO, 0),
    };
    let held = ptr::from_mut(held);
    let other = other.map(ptr::from_mut);
    let previous = ITEM_HANDS.replace(Some(ItemHands {
        player: ptr::from_ref(player),
        held: transaction(hand, held),
        placement_click,
        other: other.map(|stack| {
            transaction(
                match hand {
                    Hand::Right => Hand::Left,
                    Hand::Left => Hand::Right,
                },
                stack,
            )
        }),
    }));
    let result = callback(held, other.unwrap_or(ptr::null_mut()));
    ITEM_HANDS.set(previous);
    (result, committed.get())
}

/// Only the new journal opt-in may consume the staged item-use hands.
pub fn transaction_item_hands(player: &Player) -> Option<ItemHands> {
    let hands = ITEM_HANDS
        .get()
        .filter(|hands| ptr::eq(hands.player, player))?;
    if hands.held.committed()
        || !BORROWED_HANDS.with_borrow(|borrowed| {
            borrowed
                .iter()
                .filter(|entry| ptr::eq(entry.player, player))
                .count()
                == 1
        })
        || !hands.matches_live(player)
    {
        return None;
    }
    Some(hands)
}

/// Ordinary item use has no clicked-block placement context. Its active hand
/// must be included in the exact cell transaction, even in creative mode.
pub fn transaction_ordinary_item_hands(player: &Player) -> Option<ItemHands> {
    transaction_item_hands(player).filter(|hands| hands.placement_click.is_none())
}

/// Resolve the exact borrowed stack to a physical slot, never a caller-selected
/// slot. Only callbacks with a journal-aware writeback may participate.
pub fn borrowed_stack_slot(player: &Player, stack: abi::StackRef) -> Option<(usize, bool)> {
    if stack.is_null() {
        return None;
    }
    if let Some(hands) = transaction_item_hands(player) {
        return [Some(hands.held), hands.other]
            .into_iter()
            .flatten()
            .find(|hand| ptr::eq(hand.stack, stack.cast::<ItemStack>()))
            .map(|hand| (hand.slot, true));
    }
    let Ok(TransactionAccess::Block(hand)) = transaction_hand(player) else {
        return None;
    };
    (!hand.committed()
        && ptr::eq(hand.stack, stack.cast::<ItemStack>())
        && ptr::eq(hand.world, player.world().as_ref()))
    .then_some((hand.slot, false))
}

pub fn has_staged_hand_use(player: &Player) -> bool {
    BORROWED_HANDS.with_borrow(|hands| hands.iter().any(|hand| ptr::eq(hand.player, player)))
}

pub enum TransactionAccess {
    Live,
    PinnedRay(usize),
    Block(TransactionHand),
    Item(ItemHands),
    Disjoint(usize),
}

impl TransactionAccess {
    pub fn matches(&self, player: &Player, slot: usize, expected: &ItemStack) -> bool {
        match self {
            Self::Live => true,
            // with_transfer_save already holds the selection gate while
            // this check executes; never try to lock it twice.
            Self::PinnedRay(active) => slot == *active
                && (slot
                    == pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT
                    || slot == usize::from(player.inventory().get_selected_slot())),
            Self::Block(hand) => hand.matches(player, slot, expected),
            Self::Item(hands) => hands.matches(player, slot, expected),
            Self::Disjoint(selected) => usize::from(player.inventory().get_selected_slot())
                == *selected
                && slot != *selected
                && slot
                    != pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT,
        }
    }

    pub fn mirror(&self, slot: usize, replacement: &ItemStack) {
        match self {
            Self::Block(hand) => hand.mirror(slot, replacement),
            Self::Item(hands) => hands.mirror(slot, replacement),
            _ => {}
        }
    }
}

/// A single block-use callback can edit its staged hand. Item-on-block
/// and entity callbacks can edit slots disjoint from both hands.
pub fn transaction_hand(player: &Player) -> Result<TransactionAccess, ()> {
    BORROWED_HANDS.with_borrow(|hands| {
        let mut matching = hands.iter().filter(|hand| ptr::eq(hand.player, player));
        let Some(hand) = matching.next() else {
            return Ok(TransactionAccess::Live);
        };
        if matching.next().is_some() {
            return Err(());
        }
        if let Some(selected) = hand.disjoint_selected {
            return Ok(TransactionAccess::Disjoint(selected));
        }
        HAND_USE
            .get()
            .filter(|used| ptr::eq(used.player, player))
            .and_then(|used| used.transaction)
            .map(|hand| match hand.target {
                HandTarget::Block(..) => TransactionAccess::Block(hand),
                HandTarget::Entity(_) => {
                    let selected = match hand.hand {
                        Hand::Right => hand.slot,
                        Hand::Left => usize::from(player.inventory().get_selected_slot()),
                    };
                    TransactionAccess::Disjoint(selected)
                }
            })
            .ok_or(())
    })
}

unsafe extern "C" fn compare_hand_block(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
    cell: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: the caller owns the borrowed handles and descriptor for this call.
    unsafe { compare_hand_block_impl(raw, stack, expected, replacement, cell, None) }
}

unsafe extern "C" fn compare_hand_block_state(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
    cell: *const abi::ContentEntityEdit,
    destination: u32,
) -> bool {
    let Some(destination) = BlockStateId::from_runtime_id(destination) else {
        return false;
    };
    // SAFETY: the caller owns the borrowed handles and descriptor for this call.
    unsafe { compare_hand_block_impl(raw, stack, expected, replacement, cell, Some(destination)) }
}

unsafe fn compare_hand_block_impl(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
    cell: *const abi::ContentEntityEdit,
    destination: Option<BlockStateId>,
) -> bool {
    // SAFETY: the player and cell descriptor are borrowed for this ABI call.
    let (Some(player), Some(cell)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            cell.as_ref(),
        )
    }) else {
        return false;
    };
    if destination.is_some_and(|state| {
        state.as_u32() == cell.state || pumpkin_data::content::state(state.as_u32()).is_none()
    }) {
        return false;
    }
    let Ok(TransactionAccess::Block(hand)) = transaction_hand(player) else {
        return false;
    };
    let world = player.world();
    if hand.committed()
        || !ptr::eq(hand.stack, stack.cast::<ItemStack>())
        || !ptr::eq(hand.world, world.as_ref())
        || !matches!(hand.target, HandTarget::Block(position, state)
            if position == crate::content::block_pos(cell.position) && state == cell.state)
    {
        return false;
    }
    crate::player_transactions::compare_callback_hand(
        &world,
        player,
        hand.slot,
        expected,
        replacement,
        cell,
        destination,
        &TransactionAccess::Block(hand),
    )
}

pub static MOB_HAND_TRANSACTION: abi::MobHandTransactionV1 = abi::MobHandTransactionV1 {
    size: size_of::<abi::MobHandTransactionV1>(),
    compare: compare_mob_hand,
    compare_entity: compare_entity_hand,
};

unsafe extern "C" fn compare_mob_hand(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    expected: Str,
    replacement: Str,
    credit: Str,
    payload: *const abi::ActorPayloadEdit,
    additional_debit: u32,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: all handles and descriptors are borrowed for this call.
    let (Some(player), Some(target), Some(payload)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            crate::content::entity(target),
            payload.as_ref(),
        )
    }) else {
        return false;
    };
    let world = player.world();
    let Some(hand) = matching_entity_hand(player, &world, stack, target) else {
        return false;
    };
    // SAFETY: a non-null archive descriptor is borrowed for this call.
    let archive = match unsafe { archive.as_ref() } {
        Some(edit) => match crate::block_output::archive_edit(edit) {
            Some(edit) => Some(edit),
            None => return false,
        },
        None => None,
    };
    crate::player_transactions::compare_mob_hand(
        &world,
        player,
        target,
        expected,
        replacement,
        credit,
        payload,
        additional_debit,
        archive,
        hand,
        None,
    )
}

unsafe extern "C" fn compare_entity_hand(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    expected: Str,
    replacement: Str,
    payload: *const abi::ActorPayloadEdit,
    credit: Str,
    equipment: *const abi::MobHandEquipmentEdit,
) -> bool {
    // SAFETY: the handles and descriptors are borrowed for this call.
    let (Some(player), Some(target), Some(payload)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            crate::content::entity(target),
            payload.as_ref(),
        )
    }) else {
        return false;
    };
    let world = player.world();
    let Some(hand) = matching_entity_hand(player, &world, stack, target) else {
        return false;
    };
    if crate::mobs::registered_kind(target).is_some() {
        // SAFETY: a non-null equipment descriptor is borrowed for this call.
        crate::player_transactions::compare_mob_hand(
            &world,
            player,
            target,
            expected,
            replacement,
            credit,
            payload,
            0,
            None,
            hand,
            unsafe { equipment.as_ref() },
        )
    } else {
        equipment.is_null()
            && credit.len == 0
            && crate::player_transactions::compare_callback_entity(
                &world,
                player,
                target,
                hand.slot,
                expected,
                replacement,
                payload,
                hand,
            )
    }
}

pub fn replacement_hand(
    player: &Player,
    world: &World,
    stack: abi::StackRef,
) -> Option<TransactionHand> {
    let TransactionAccess::Block(hand) = transaction_hand(player).ok()? else {
        return None;
    };
    (ptr::eq(hand.stack, stack.cast::<ItemStack>())
        && ptr::eq(hand.world, world)
        && !hand.committed())
    .then_some(hand)
}

pub fn matching_entity_hand(
    player: &Player,
    world: &World,
    stack: abi::StackRef,
    target: &dyn EntityBase,
) -> Option<TransactionHand> {
    let single = BORROWED_HANDS.with_borrow(|hands| {
        hands
            .iter()
            .filter(|hand| ptr::eq(hand.player, player))
            .count()
            == 1
    });
    let hand = HAND_USE
        .get()
        .filter(|used| ptr::eq(used.player, player))?
        .transaction?;
    (single
        && !hand.committed()
        && ptr::eq(hand.stack, stack.cast::<ItemStack>())
        && ptr::eq(hand.world, world)
        && matches!(hand.target, HandTarget::Entity(entity) if ptr::eq(entity, target.get_entity())))
    .then_some(hand)
}

unsafe extern "C" fn compare_hand_entity(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    expected: Str,
    replacement: Str,
    payload: *const abi::ActorPayloadEdit,
) -> bool {
    // SAFETY: the handles and descriptor are borrowed for this ABI call.
    let (Some(player), Some(target), Some(payload)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            crate::content::entity(target),
            payload.as_ref(),
        )
    }) else {
        return false;
    };
    let world = player.world();
    let Some(hand) = matching_entity_hand(player, &world, stack, target) else {
        return false;
    };
    crate::player_transactions::compare_callback_entity(
        &world,
        player,
        target,
        hand.slot,
        expected,
        replacement,
        payload,
        hand,
    )
}

pub static MOB_CONTAINERS: abi::MobContainersV1SingleUse = abi::MobContainersV1SingleUse {
    base: abi::MobContainersV1 {
        size: size_of::<abi::MobContainersV1SingleUse>(),
        capture: fill_mob_container,
        release: empty_mob_container::<false>,
    },
    release_single_use: empty_mob_container::<true>,
};

unsafe extern "C" fn fill_mob_container(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    ctx: *mut std::ffi::c_void,
    encode: abi::CaptureMobFn,
) -> bool {
    // SAFETY: the player, mob and encoder are borrowed for this callback.
    unsafe { capture_in_hand(raw, stack, target, ctx, encode, true) }
}

unsafe extern "C" fn capture_mob(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    ctx: *mut std::ffi::c_void,
    encode: abi::CaptureMobFn,
) -> bool {
    // SAFETY: the player, mob and encoder are borrowed for this callback.
    unsafe { capture_in_hand(raw, stack, target, ctx, encode, false) }
}

unsafe fn capture_in_hand(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    ctx: *mut std::ffi::c_void,
    encode: abi::CaptureMobFn,
    consume: bool,
) -> bool {
    use crate::player_transactions::CaptureDestination;
    // SAFETY: the handles and encoder context are borrowed for this call.
    let (Some(player), Some(target)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            crate::content::entity(target),
        )
    }) else {
        return false;
    };
    let world = player.world();
    let Some(hand) = matching_entity_hand(player, &world, stack, target)
        .filter(|hand| (consume || hand.hand == Hand::Right) && target.get_mob().is_some())
    else {
        return false;
    };
    let destination = if consume {
        CaptureDestination::Container(hand)
    } else {
        CaptureDestination::Inventory(Some(hand))
    };
    crate::player_transactions::capture_callback_mob(
        &world,
        player,
        target,
        destination,
        |record| encoded_capture(ctx, encode, record),
    )
}

unsafe extern "C" fn capture_target_mob(
    raw: abi::EntityRef,
    target: abi::EntityRef,
    ctx: *mut std::ffi::c_void,
    encode: abi::CaptureMobFn,
) -> bool {
    // SAFETY: the handles and encoder context are borrowed for this call.
    let (Some(player), Some(target)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            crate::content::entity(target),
        )
    }) else {
        return false;
    };
    if player.is_spectator()
        || !player.living_entity.is_alive()
        || has_staged_hand_use(player)
        || target.get_mob().is_none()
        || !crate::player_actions::valid_target(player, target)
    {
        return false;
    }
    crate::player_transactions::capture_callback_mob(
        &player.world(),
        player,
        target,
        crate::player_transactions::CaptureDestination::Inventory(None),
        |record| encoded_capture(ctx, encode, record),
    )
}

fn encoded_capture(
    ctx: *mut std::ffi::c_void,
    encode: abi::CaptureMobFn,
    record: &[u8],
) -> Option<ItemStack> {
    let mut item: Result<Option<ItemStack>, ()> = Ok(None);
    let sink = abi::Sink {
        ctx: ptr::from_mut(&mut item).cast(),
        put: crate::content::collect_native_stack,
    };
    // SAFETY: record, sink and caller context are live until the encoder returns.
    if unsafe { encode(ctx, Str::new(record), sink) } {
        item.ok().flatten()
    } else {
        None
    }
}

unsafe extern "C" fn empty_mob_container<const SINGLE_USE: bool>(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    kind: Str,
    saved: Str,
    at: abi::Vec3,
    empty: Str,
) -> i32 {
    if kind.len == 0
        || kind.len > 256
        || kind.ptr.is_null()
        || (SINGLE_USE && saved.len == 0)
        || saved.len > abi::MAX_STACK_BYTES
        || (saved.len != 0 && saved.ptr.is_null())
        || !at.0.into_iter().all(f64::is_finite)
    {
        return -1;
    }
    // SAFETY: the player is borrowed until the block use returns.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return -1;
    };
    let Some(hands) = transaction_item_hands(player) else {
        return -1;
    };
    let Some(slot) = hands.active_slot(stack) else {
        return -1;
    };
    let Some(empty) = crate::stacks::read_stack(empty).filter(|item| item.item_count == 1) else {
        return -1;
    };
    // SAFETY: the stack matches the active block use. The descriptors are bounded above.
    let (expected, kind, saved) = unsafe {
        (
            (&*stack.cast::<ItemStack>()).clone(),
            kind.str(),
            saved.bytes(),
        )
    };
    if expected.item_count != 1 || player.is_spectator() {
        return -1;
    }
    let Some((replacement, copy_in_creative)) =
        container_release_policy::<SINGLE_USE>(&expected, empty, player.is_creative())
    else {
        return -1;
    };
    if crate::mobs::restore_from_container(
        player,
        hands,
        crate::player_transactions::Edit::new(slot, expected, replacement),
        kind,
        saved,
        at.0,
        copy_in_creative,
    ) {
        i32::from(hands.held.hand == Hand::Right)
    } else {
        -1
    }
}

fn container_release_policy<const SINGLE_USE: bool>(
    expected: &ItemStack,
    empty: ItemStack,
    creative: bool,
) -> Option<(ItemStack, bool)> {
    if SINGLE_USE && expected.are_items_and_components_equal(&empty) {
        return None;
    }
    let copy = !SINGLE_USE && creative;
    Some((if copy { expected.clone() } else { empty }, copy))
}

#[test]
fn unique_container_requires_a_changed_physical_stack_without_changing_legacy_creative() {
    let empty = ItemStack::new(1, &Item::PAPER);
    let mut filled = empty.clone();
    filled.set_custom_data("qa", "filled", NbtTag::Int(1));
    for creative in [false, true] {
        assert!(container_release_policy::<true>(&filled, filled.clone(), creative).is_none());
        assert!(
            container_release_policy::<true>(&filled, empty.clone(), creative)
                .is_some_and(|(replacement, copy)| !copy
                    && replacement.are_items_and_components_equal(&empty))
        );
    }
    assert!(
        container_release_policy::<false>(&filled, empty.clone(), true).is_some_and(
            |(renewable, copy)| copy && renewable.are_items_and_components_equal(&filled)
        )
    );
    assert!(
        container_release_policy::<false>(&filled, empty.clone(), false).is_some_and(
            |(replacement, copy)| !copy && replacement.are_items_and_components_equal(&empty)
        )
    );
}

unsafe extern "C" fn restore_held_mob(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    kind: Str,
    saved: Str,
    at: abi::Vec3,
) -> bool {
    // SAFETY: all borrowed handles and bytes live for the synchronous call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    let Some(hands) = transaction_item_hands(player) else {
        return false;
    };
    let Some(slot) = hands.active_slot(stack) else {
        return false;
    };
    // SAFETY: the stack was matched to the live callback and is borrowed here.
    let before = unsafe { (&*stack.cast::<ItemStack>()).clone() };
    // SAFETY: both descriptors are borrowed for the synchronous call.
    let (kind, saved) = unsafe { (kind.str(), saved.bytes()) };
    crate::mobs::restore_from_hand(player, hands, slot, before, kind, saved, at.0)
}

fn committed_stack(raw: abi::StackRef) -> bool {
    ITEM_HANDS.get().is_some_and(|hands| {
        hands.held.committed()
            && (ptr::eq(hands.held.stack, raw.cast::<ItemStack>())
                || hands
                    .other
                    .is_some_and(|hand| ptr::eq(hand.stack, raw.cast::<ItemStack>())))
    }) || HAND_USE.get().is_some_and(|used| {
        ptr::eq(used.stack, raw.cast::<ItemStack>())
            && used.transaction.is_some_and(TransactionHand::committed)
    })
}

unsafe extern "C" fn is_block_item(raw: Str) -> bool {
    // SAFETY: the ABI borrows the item ID for this call.
    let id = unsafe { raw.str() };
    Item::from_registry_key(id)
        .and_then(|item| Block::from_item_id(item.id))
        .is_some()
}

/// Select without normal placement callbacks or an inventory write.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn select_block_replacement(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    selector: abi::Pos,
    face: u8,
    hit: abi::Vec3,
    out_state: *mut u32,
    entity_sink: abi::Sink,
    sound_sink: abi::Sink,
) -> bool {
    // SAFETY: the callback lends the player and writable output for the call.
    let (Some(player), Some(out_state), Some(&face)) = (
        unsafe { crate::content::entity(raw) }.and_then(EntityBase::get_player),
        unsafe { out_state.as_mut() },
        BlockDirection::all().get(usize::from(face)),
    ) else {
        return false;
    };
    let Ok(TransactionAccess::Block(hand)) = transaction_hand(player) else {
        return false;
    };
    let HandTarget::Block(clicked, clicked_state) = hand.target else {
        return false;
    };
    let world = player.world();
    if hand.committed()
        || !ptr::eq(hand.stack, stack.cast::<ItemStack>())
        || !ptr::eq(hand.world, world.as_ref())
        || world
            .get_block_state_id_if_loaded(&clicked)
            .map(BlockStateId::as_u32)
            != Some(clicked_state)
    {
        return false;
    }
    let held = player.inventory().get_stack_in_hand(hand.hand);
    if held.is_empty() || !hand.matches(player, hand.slot, &held) {
        return false;
    }
    let selector = crate::content::block_pos(selector);
    if selector != clicked && selector != clicked.offset(face.to_offset()) {
        return false;
    }
    let Some((state, entity)) = choose_replacement(
        player,
        &world,
        &held,
        ReplacementClick {
            hand: hand.hand,
            clicked,
            selector,
            face,
            hit,
            plain_expected: None,
        },
    ) else {
        return false;
    };
    *out_state = state.as_u32();
    let sound = state
        .to_state()
        .get_sound_type()
        .place_sound
        .map_or("", |sound| sound.to_name());
    // SAFETY: the entity bytes are borrowed through the synchronous write.
    unsafe { (entity_sink.put)(entity_sink.ctx, 0, Str::new(&entity)) };
    // SAFETY: the sound name is borrowed through the synchronous write.
    unsafe { (sound_sink.put)(sound_sink.ctx, 0, Str::from(sound)) };
    true
}

unsafe extern "C" fn select_plain_replacement_at(
    raw_world: abi::WorldRef,
    raw: abi::EntityRef,
    plan: *const abi::PlainBlockReplacement,
    out_state: *mut u32,
    sound_sink: abi::Sink,
) -> bool {
    let Some(UseRayHit {
        actor: id,
        hand,
        block: clicked,
        face,
        ..
    }) = ACTIVE_USE_RAY.get()
    else {
        return false;
    };
    // SAFETY: the current admitted ray lends these handles, plan and writable output.
    let (Some(world), Some(player), Some(plan), Some(out_state)) = (unsafe {
        (
            crate::content::world(raw_world),
            crate::content::entity(raw).and_then(EntityBase::get_player),
            plan.as_ref(),
            out_state.as_mut(),
        )
    }) else {
        return false;
    };
    let (Some(existing), Some(expected)) = (
        world.get_block_state_id_if_loaded(&clicked),
        BlockStateId::from_runtime_id(plan.expected),
    ) else {
        return false;
    };
    if id != player.entity_id()
        || !ptr::eq(world, player.world().as_ref())
        || existing.as_u32() != plan.clicked_state
        || !may_replace_at(world, player, clicked, existing)
    {
        return false;
    }
    let held = player.inventory().get_stack_in_hand(hand);
    if held.is_empty() {
        return false;
    }
    let Some(saved) = held.to_nbt() else {
        return false;
    };
    // SAFETY: SDK lends the saved stack at the start of the same active ray.
    let expected_held = unsafe { plan.held_stack.bytes() };
    if pumpkin_nbt::Nbt::from(saved).write_canonical().as_ref() != expected_held {
        return false;
    }
    let Some((state, _)) = choose_replacement(
        player,
        world,
        &held,
        ReplacementClick {
            hand,
            clicked,
            selector: crate::content::block_pos(plan.position),
            face,
            hit: plan.absolute_hit,
            plain_expected: Some(expected),
        },
    ) else {
        return false;
    };
    *out_state = state.as_u32();
    let sound = state
        .to_state()
        .get_sound_type()
        .place_sound
        .map_or("", |sound| sound.to_name());
    // SAFETY: the sound name is live through the synchronous callback.
    unsafe { (sound_sink.put)(sound_sink.ctx, 0, Str::from(sound)) };
    true
}

fn may_replace_at(
    world: &World,
    player: &Player,
    position: BlockPos,
    before: BlockStateId,
) -> bool {
    !pumpkin_core::world::is_protected_cell(before)
        && !world.is_in_spawn_protection(player, &position)
        && crate::lock(&world.worldborder).contains_block(position.0.x, position.0.z)
        && pumpkin_core::block::registry::player_block_allowed(
            world, player, position, before, false,
        )
}

#[derive(Clone, Copy)]
struct ReplacementClick {
    hand: Hand,
    clicked: BlockPos,
    selector: BlockPos,
    face: BlockDirection,
    hit: abi::Vec3,
    plain_expected: Option<BlockStateId>,
}

#[allow(clippy::too_many_lines)]
fn choose_replacement(
    player: &Player,
    world: &World,
    held: &ItemStack,
    click: ReplacementClick,
) -> Option<(BlockStateId, Vec<u8>)> {
    use pumpkin_core::block::{
        BlockIsReplacing,
        entities::{create_block_entity_for_state, valid_journaled_vanilla_entity},
        registry::player_block_allowed,
    };
    use pumpkin_data::block_properties::WaterLikeProperties;
    let ReplacementClick {
        hand,
        clicked,
        selector,
        face,
        hit,
        plain_expected,
    } = click;
    if !player.may_build()
        || !player.living_entity.is_alive()
        || hit.0.iter().any(|v| !v.is_finite())
        || !world.is_in_build_limit(clicked)
        || !world.is_in_build_limit(selector)
    {
        return None;
    }
    let block = Block::from_item_id(held.item.id)?;
    let existing = world.get_block_state_id_if_loaded(&selector)?;
    let server = world.server.upgrade()?;
    if plain_expected.is_some_and(|expected| {
        existing != expected
            || existing.to_state().has_block_entity()
            || !may_replace_at(world, player, selector, existing)
    }) {
        return None;
    }
    let survival = if plain_expected.is_some() {
        selector
    } else {
        clicked
    };
    let replacing = if existing.to_block() == block {
        BlockIsReplacing::Itself(existing)
    } else if existing.to_block() == &Block::WATER {
        BlockIsReplacing::Water(WaterLikeProperties::from_state_id(existing).level)
    } else if plain_expected.is_some() || selector == clicked {
        BlockIsReplacing::Other
    } else {
        BlockIsReplacing::None
    };
    // Native selectors consume a normalized cursor, also for synthetic release hits.
    let relative = [
        hit.0[0] - f64::from(selector.0.x),
        hit.0[1] - f64::from(selector.0.y),
        hit.0[2] - f64::from(selector.0.z),
    ]
    .map(|v| v.clamp(0.0, 1.0) as f32);
    let packet = SUseItemOn {
        hand: VarInt(i32::from(hand != Hand::Right)),
        position: survival,
        face: VarInt(i32::from(face.to_index())),
        cursor_pos: Vector3::new(relative[0], relative[1], relative[2]),
        inside_block: false,
        is_against_world_border: false,
        sequence: VarInt(0),
    };
    let state = world.block_registry.on_place(
        &server,
        world,
        player,
        block,
        &selector,
        face.opposite(),
        replacing,
        &packet,
    );
    if state.to_state().is_air()
        || (plain_expected.is_some()
            && (state.to_state().has_block_entity()
                || pumpkin_core::world::is_protected_cell(state)
                || !player_block_allowed(world, player, selector, state, true)))
        || !world.block_registry.can_place_at(
            None,
            Some(world),
            world,
            None,
            state.to_block(),
            state.to_state(),
            &survival,
            None,
            None,
        )
    {
        return None;
    }
    let nbt =
        if state.to_state().has_block_entity() && !pumpkin_data::content::is_lazy_entity(state) {
            let entity = create_block_entity_for_state(state, clicked)?;
            let mut nbt = NbtCompound::new();
            entity.write_internal(&mut nbt);
            if state.is_vanilla() && !valid_journaled_vanilla_entity(state, clicked, &nbt) {
                return None;
            }
            pumpkin_nbt::Nbt::from(nbt).write_canonical().to_vec()
        } else {
            Vec::new()
        };
    Some((state, nbt))
}

unsafe extern "C" fn place_hotbar_item(
    raw: abi::EntityRef,
    stack: abi::StackRef,
    placement: *const abi::HotbarPlacementEdit,
) -> bool {
    // SAFETY: the ABI borrows the player and placement descriptor for the call.
    let (Some(player), Some(placement)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            placement.as_ref(),
        )
    }) else {
        return false;
    };
    let Some(hands) = transaction_item_hands(player) else {
        return false;
    };
    let (Some(click), Some(hand_slot)) = (hands.placement_click, hands.active_slot(stack)) else {
        return false;
    };
    let world = player.world();
    if !ptr::eq(click.world, world.as_ref()) {
        return false;
    }
    let Some(player) = world.get_player_by_id(player.entity_id()) else {
        return false;
    };
    let hit = click.hit(hands.held.hand, click.position);
    let placed = crate::player_transactions::place_hotbar_from_click(
        &player, hands, hand_slot, &hit, click.face, placement,
    );
    if placed {
        // SAFETY: the scoped item hand owns this flag for the active callback.
        unsafe { (*hands.held.committed).set(true) };
    }
    placed
}

unsafe extern "C" fn place_held_block(raw: abi::EntityRef, clicked: abi::Pos, face: u8) -> bool {
    // SAFETY: the player is live for this callback.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    let Some(used) = HAND_USE.get().filter(|used| ptr::eq(used.player, player)) else {
        return false;
    };
    if used.transaction.is_some_and(TransactionHand::committed) {
        return false;
    }
    let Some(face) = BlockDirection::all().get(usize::from(face)).copied() else {
        return false;
    };
    // SAFETY: HAND_USE keeps the stack borrowed for the outer callback.
    let Some(block) = unsafe { used.stack.as_ref() }
        .filter(|stack| !stack.is_empty())
        .and_then(|stack| Block::from_item_id(stack.item.id))
    else {
        return false;
    };
    let world = player.world();
    let (Some(player), Some(server)) = (
        world.get_player_by_id(player.entity_id()),
        world.server.upgrade(),
    ) else {
        return false;
    };
    let position = crate::content::block_pos(clicked);
    let normal = face.to_offset();
    let center = |delta| match delta {
        -1 => 0.0,
        1 => 1.0,
        _ => 0.5,
    };
    let hit = SUseItemOn {
        hand: VarInt(i32::from(used.hand == Hand::Left)),
        position,
        face: VarInt(i32::from(face.to_index())),
        cursor_pos: Vector3::new(center(normal.x), center(normal.y), center(normal.z)),
        inside_block: false,
        is_against_world_border: false,
        sequence: VarInt(0),
    };
    server
        .block_registry
        .place_block(&player, block, &server, &hit, position, face)
        .is_ok_and(|placed| placed.is_some())
}

unsafe extern "C" fn give(player: abi::EntityRef, nbt: Str) -> bool {
    // SAFETY: the player is live for the callback.
    let (Some(entity), Some(stack)) = (
        unsafe { player.cast::<&dyn EntityBase>().as_ref() },
        crate::stacks::read_stack(nbt),
    ) else {
        return false;
    };
    let Some(player) = entity.get_player() else {
        return false;
    };
    let inventory = player.inventory();
    // Item.use and phased item callbacks borrow one or both hands as copies.
    // Publish their staged contents before vanilla insertion (the used slot may
    // just have been emptied), then refresh every copy to prevent stale writeback.
    if let Some(hands) = ITEM_HANDS
        .get()
        .filter(|hands| ptr::eq(hands.player, player))
    {
        let borrowed = [Some(hands.held), hands.other];
        if hands.held.committed()
            || borrowed.into_iter().flatten().any(|hand| {
                hand.hand == Hand::Right && usize::from(inventory.get_selected_slot()) != hand.slot
            })
        {
            return false;
        }
        for hand in borrowed.into_iter().flatten() {
            // SAFETY: these are disjoint live stack copies lent by with_item_hands
            // for this synchronous callback; no reference escapes the iteration.
            inventory.set_stack_in_hand(hand.hand, unsafe { (&*hand.stack).clone() });
        }
        pumpkin_inventory::screen_handler::offer_or_drop_stack(player, stack);
        for hand in borrowed.into_iter().flatten() {
            // SAFETY: the callback still owns the same live stack copies.
            unsafe { *hand.stack = inventory.get_stack_in_hand(hand.hand) };
        }
        return true;
    }
    match HAND_USE.get().filter(|used| ptr::eq(used.player, player)) {
        // Vanilla `Inventory.add` merges into the live held slot, so the copy has to be in the
        // slot while it runs and come back out with the result.
        Some(used) => {
            if used.transaction.is_some_and(TransactionHand::committed) {
                return false;
            }
            // SAFETY: the use callback that set HAND_USE is still running and only reaches its
            // stack through the pointer it was given.
            let held = unsafe { &mut *used.stack };
            inventory.set_stack_in_hand(used.hand, held.clone());
            pumpkin_inventory::screen_handler::offer_or_drop_stack(player, stack);
            *held = inventory.get_stack_in_hand(used.hand);
        }
        None => pumpkin_inventory::screen_handler::offer_or_drop_stack(player, stack),
    }
    true
}

/// Vanilla `BlockBehaviour.useItemOn` and `useWithoutItem` for content blocks. `hand` is the
/// hand `stack` is a copy of, if the caller writes it back there.
pub fn use_block(
    callback: abi::UseBlockFn,
    world: &World,
    player: &Player,
    (stack, hand): (&mut ItemStack, Option<Hand>),
    context: &abi::UseBlock,
    held_block_ticks: u32,
) -> (i32, bool) {
    let entity: &dyn EntityBase = player;
    let committed = Cell::new(false);
    let original = hand.map(|_| stack.clone());
    let stack = ptr::from_mut(stack);
    let _guard = hand.map(|_| BorrowedHandGuard::new(player));
    let previous = HAND_USE.replace(hand.map(|hand| HandUse {
        player: ptr::from_ref(player),
        hand,
        stack,
        original: original.as_ref().map(ptr::from_ref),
        face: context.with_item.then_some(context.face),
        held_block_ticks,
        transaction: Some(TransactionHand {
            slot: match hand {
                Hand::Right => usize::from(player.inventory().get_selected_slot()),
                Hand::Left => {
                    pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT
                }
            },
            hand,
            stack,
            committed: ptr::from_ref(&committed),
            world: ptr::from_ref(world),
            target: HandTarget::Block(crate::content::block_pos(context.position), context.state),
        }),
    }));
    // SAFETY: the world, player, stack and context outlive this synchronous callback.
    let result = unsafe {
        callback(
            ptr::from_ref(world).cast(),
            ptr::from_ref(&entity).cast(),
            stack.cast(),
            context,
        )
    };
    HAND_USE.set(previous);
    // Report an explicit live hand commit to the native caller. It must not
    // overwrite that slot from its local copy or fall through to item use.
    (result, committed.get())
}

fn mob_hand_context(
    world: &World,
    player: &Player,
    mob: &dyn EntityBase,
    stack: abi::StackRef,
) -> Option<(TransactionHand, Hand, usize)> {
    let hand = HAND_USE
        .get()
        .filter(|active| ptr::eq(active.player, player))?
        .transaction?;
    let HandTarget::Entity(target) = hand.target else {
        return None;
    };
    let inventory = player.inventory();
    if !ptr::eq(hand.world, world)
        || !ptr::eq(world, player.world().as_ref())
        || !ptr::eq(target, mob.get_entity())
        || !ptr::eq(hand.stack, stack.cast::<ItemStack>())
        || hand.committed()
        || mob.get_entity().is_removed()
        || mob.get_living_entity().is_none()
        || !BORROWED_HANDS.with_borrow(|hands| {
            hands
                .iter()
                .filter(|entry| ptr::eq(entry.player, player))
                .count()
                == 1
        })
    {
        return None;
    }
    let (opposite, slot) = match hand.hand {
        Hand::Right => (
            Hand::Left,
            pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT,
        ),
        Hand::Left => (Hand::Right, usize::from(inventory.get_selected_slot())),
    };
    Some((hand, opposite, slot))
}

pub fn with_pre_living_owner<T>(owner: Option<usize>, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PRE_LIVING_OWNER.set(self.0);
        }
    }
    let _restore = Restore(PRE_LIVING_OWNER.replace(owner));
    run()
}

pub static ARMOR_STAND_CHEST_SWAP: abi::ArmorStandChestSwapV1 = abi::ArmorStandChestSwapV1 {
    size: size_of::<abi::ArmorStandChestSwapV1>(),
    swap: armor_stand_chest_swap,
};

unsafe extern "C" fn armor_stand_chest_swap(
    player: abi::EntityRef,
    stack: abi::StackRef,
    target: abi::EntityRef,
    expected_player: Str,
    expected_stand: Str,
) -> bool {
    use pumpkin_core::entity::decoration::armor_stand::ArmorStandEntity;
    // SAFETY: only the actual synchronous dispatch borrows these three handles.
    let (Some(owner), Some(player), Some(target)) = (
        PRE_LIVING_OWNER.get(),
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        unsafe { crate::content::entity(target) },
    ) else {
        return false;
    };
    let Some(stand) = target.cast_any().downcast_ref::<ArmorStandEntity>() else {
        return false;
    };
    let world = player.world();
    let Some((hand, _, opposite)) = mob_hand_context(&world, player, target, stack) else {
        return false;
    };
    if hand.hand != Hand::Right
        || opposite != pumpkin_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT
        || !hand.matches(player, hand.slot, ItemStack::EMPTY)
    {
        return false;
    }
    crate::player_transactions::armor_stand_chest_swap(
        &world,
        player,
        stand,
        owner,
        hand,
        expected_player,
        expected_stand,
    )
}

pub unsafe extern "C" fn opposite_mob_hand(
    world: abi::WorldRef,
    player: abi::EntityRef,
    mob: abi::EntityRef,
    stack: abi::StackRef,
    out: abi::Sink,
) -> bool {
    // SAFETY: the handles are borrowed by the active synchronous living-use callback.
    let (Some(world), Some(player), Some(mob)) = (
        unsafe { crate::content::world(world) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        unsafe { crate::content::entity(mob) },
    ) else {
        return false;
    };
    let inventory = player.inventory();
    let Some(selection) = inventory.try_selection_gate() else {
        return false;
    };
    let Some((hand, opposite, _)) = mob_hand_context(world, player, mob, stack) else {
        return false;
    };
    if !hand.matches(player, hand.slot, &inventory.get_stack_in_hand(hand.hand)) {
        return false;
    }
    let saved = inventory.get_stack_in_hand(opposite).to_nbt();
    drop(selection);
    let bytes = saved.map_or_else(Vec::new, |tag| {
        pumpkin_nbt::Nbt::from(tag).write_canonical().to_vec()
    });
    // SAFETY: the output bytes and the caller's sink are borrowed for this call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

pub unsafe extern "C" fn consume_opposite_mob_hand(
    world: abi::WorldRef,
    player: abi::EntityRef,
    mob: abi::EntityRef,
    stack: abi::StackRef,
    expected: Str,
) -> bool {
    // SAFETY: the handles and NBT are borrowed by the synchronous living-use callback.
    let (Some(world), Some(player), Some(mob)) = (
        unsafe { crate::content::world(world) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        unsafe { crate::content::entity(mob) },
    ) else {
        return false;
    };
    let inventory = player.inventory();
    let Some(selection) = inventory.try_selection_gate() else {
        return false;
    };
    let Some((hand, _, opposite)) = mob_hand_context(world, player, mob, stack) else {
        return false;
    };
    // SAFETY: the authenticated hand frame owns this borrowed stack for the callback.
    let clicked = unsafe { &*hand.stack };
    if !hand.matches(player, hand.slot, clicked) {
        return false;
    }
    let creative = player.is_creative();
    let Some(replacement) = crate::player_transactions::consume_other_mob_hand(
        player, hand.slot, clicked, opposite, expected, creative,
    ) else {
        return false;
    };
    if !creative {
        // SAFETY: the commit flag belongs to this authenticated hand frame.
        unsafe { (*hand.committed).set(true) };
        drop(selection);
        player.sync_hand_slot(opposite, replacement);
    }
    true
}

/// Vanilla `Mob.mobInteract` for a mod mob. `stack` is a copy of the stack in `hand`, which the
/// caller writes back.
pub fn use_mob(
    callback: abi::UseMobFn,
    world: &World,
    player: &Player,
    (stack, hand, slot): (&mut ItemStack, Hand, Option<usize>),
    mob: &dyn EntityBase,
    context: &abi::UseMob,
) -> (i32, bool) {
    let entity: &dyn EntityBase = player;
    let committed = Cell::new(false);
    let stack = ptr::from_mut(stack);
    let _guard = BorrowedHandGuard::new(player);
    let previous = HAND_USE.replace(Some(HandUse {
        player: ptr::from_ref(player),
        hand,
        stack,
        original: None,
        face: None,
        held_block_ticks: 0,
        transaction: slot.map(|slot| TransactionHand {
            slot,
            hand,
            stack,
            committed: ptr::from_ref(&committed),
            world: ptr::from_ref(world),
            target: HandTarget::Entity(ptr::from_ref(mob.get_entity())),
        }),
    }));
    let _locale_request = crate::native::LocaleRequest::for_player(player);
    // SAFETY: the world, player, stack, mob and context outlive this synchronous callback.
    let result = unsafe {
        callback(
            ptr::from_ref(world).cast(),
            ptr::from_ref(&entity).cast(),
            stack.cast(),
            ptr::from_ref(&mob).cast(),
            context,
        )
    };
    HAND_USE.set(previous);
    (result, committed.get())
}

#[cfg(test)]
mod primary_melee_order_tests {
    use super::compose_primary_damage;

    #[test]
    fn item_then_target_is_ordered_and_each_invalid_value_is_local() {
        // Neither item-owner stage may move after the target modifier.
        // (6 + 1 + 3) * 2 is 20, not (6 + 1) * 2 + 3 = 17.
        assert_eq!(
            compose_primary_damage(6.0, |x| x + 1.0, |x| x + 3.0, |x| x * 2.0),
            20.0
        );
        assert_eq!(
            compose_primary_damage(6.0, |x| x + 1.0, |x| x, |x| x * 2.0),
            14.0
        );
        assert_eq!(
            compose_primary_damage(6.0, |_| f32::NAN, |x| x, |x| x * 2.0),
            12.0
        );
        assert_eq!(
            compose_primary_damage(6.0, |x| x + 1.0, |_| f32::INFINITY, |x| x * 2.0),
            14.0
        );
        assert_eq!(
            compose_primary_damage(6.0, |x| x + 1.0, |x| x, |_| -1.0),
            7.0
        );
        assert_eq!(
            compose_primary_damage(6.0, |x| x + 1.0, |x| x, |_| 0.0),
            0.0
        );
    }
}

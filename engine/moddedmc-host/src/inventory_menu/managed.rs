//! Managed menus add shared access and external transactions to the legacy menu API.
use std::{ffi::c_void, sync::Arc};

use super::{
    HashMap, IN_CALLBACK, InventoryId, InventoryPlayer, ItemStack, KINDS, Kind, LazyLock, Mutex,
    Nbt, Ordering, Player, Str, Transaction, ValidateMenu, Weak, abi, decode_access, encode,
    initialize_descriptors, initialize_stacks, invoke_callback, lock, menu_actions, ptr, stacks,
};

pub mod replacement;
pub(super) mod screen;
#[cfg(test)]
mod screen_marker_tests;
use pumpkin_inventory::wide_stack::WideStack;
use screen::{CapacityRule, ConversionRule, ManagedScreen, Route, Rule, State, View, WideState};

fn decode_managed_access(value: u8) -> Option<(super::SlotAccess, u8)> {
    let policy = value & (abi::MENU_INFINITE | abi::MENU_INFINITE_ADMIN);
    if policy == (abi::MENU_INFINITE | abi::MENU_INFINITE_ADMIN) {
        return None;
    }
    let access = decode_access(value & !policy)?;
    if policy != 0 && !access.take {
        return None;
    }
    Some((access, policy))
}

type WeakView = Weak<Mutex<Option<State>>>;
static VIEWS: LazyLock<Mutex<HashMap<InventoryId, WeakView>>> = LazyLock::new(Mutex::default);

pub(super) unsafe extern "C" fn view_open(world: abi::WorldRef, kind: u64, inventory: u64) -> bool {
    // SAFETY: the mod borrows its current world for this call.
    let Some(world) = (unsafe { crate::content::world(world) }) else {
        return false;
    };
    lock(&VIEWS)
        .get(&(world.uuid, kind, inventory))
        .is_some_and(|view| view.strong_count() != 0)
}

pub(super) fn is_open_view(
    handler: &dyn pumpkin_inventory::screen_handler::ScreenHandler,
    id: InventoryId,
) -> bool {
    let Some(screen) = handler.as_any().downcast_ref::<ManagedScreen>() else {
        return false;
    };
    lock(&VIEWS)
        .get(&id)
        .and_then(Weak::upgrade)
        .is_some_and(|view| screen.is_view_of(&view))
}

pub(super) fn allows_withdrawal(
    handler: &dyn pumpkin_inventory::screen_handler::ScreenHandler,
    id: InventoryId,
    result: bool,
) -> bool {
    handler
        .as_any()
        .downcast_ref::<ManagedScreen>()
        .is_some_and(|screen| {
            if result {
                screen.has_result_actions()
            } else {
                screen.has_catalogue()
            }
        })
        && is_open_view(handler, id)
}

pub(super) fn hover_slot(
    handler: &dyn pumpkin_inventory::screen_handler::ScreenHandler,
    player: &Player,
    slot: u16,
) -> Option<(u64, u64, u32, Vec<u8>)> {
    let screen = handler.as_any().downcast_ref::<ManagedScreen>()?;
    let world = player.world().uuid;
    let (_, kind, inventory) = lock(&VIEWS).iter().find_map(|(id, weak)| {
        (id.0 == world && weak.upgrade().is_some_and(|view| screen.is_view_of(&view)))
            .then_some(*id)
    })?;
    if slot == u16::MAX {
        return Some((kind, inventory, u32::MAX, Vec::new()));
    }
    let index = usize::from(slot);
    let target = handler.get_behaviour().slots.get(index)?;
    let (kind, inventory, index, stack) = if index < handler.get_behaviour().container_slots {
        (kind, inventory, index, target.get_stack())
    } else {
        let index = target.get_index();
        if index > 35 {
            return None;
        }
        (0, 0, index, player.inventory().get_slot(index))
    };
    let bytes = if stack.is_empty() {
        Vec::new()
    } else {
        Nbt::from(stack.to_nbt()?).write_canonical().to_vec()
    };
    (bytes.len() <= abi::MAX_STACK_BYTES).then_some((kind, inventory, index as u32, bytes))
}

pub(super) fn accept_cursor_clicks(
    handler: &mut dyn pumpkin_inventory::screen_handler::ScreenHandler,
    id: InventoryId,
    slots: u64,
) -> Option<bool> {
    let screen = handler.as_any_mut().downcast_mut::<ManagedScreen>()?;
    let matches = lock(&VIEWS)
        .get(&id)
        .and_then(Weak::upgrade)
        .is_some_and(|view| screen.is_view_of(&view));
    Some(matches && screen.accept_cursor_clicks(slots))
}

pub(super) fn allow_result_actions(
    handler: &mut dyn pumpkin_inventory::screen_handler::ScreenHandler,
    id: InventoryId,
    slots: u64,
) -> bool {
    if !is_open_view(handler, id) {
        return false;
    }
    handler
        .as_any_mut()
        .downcast_mut::<ManagedScreen>()
        .is_some_and(|screen| screen.allow_result_actions(slots))
}

pub(super) fn allow_hotbar_actions(
    handler: &mut dyn pumpkin_inventory::screen_handler::ScreenHandler,
    id: InventoryId,
    slots: u64,
) -> bool {
    if !is_open_view(handler, id) {
        return false;
    }
    handler
        .as_any_mut()
        .downcast_mut::<ManagedScreen>()
        .is_some_and(|screen| screen.allow_hotbar_actions(slots))
}

pub(super) unsafe extern "C" fn restrict_routes(
    raw: abi::PlayerRef,
    kind: u64,
    inventory: u64,
    filter: abi::InventoryMenuRouteFilter,
) -> bool {
    let Some(player) = super::open_player(raw) else {
        return false;
    };
    let id = (player.world().uuid, kind, inventory);
    let handler = lock(&player.current_screen_handler).clone();
    let mut handler = lock(&handler);
    if !is_open_view(&*handler, id) {
        return false;
    }
    let Some(screen) = handler.as_any_mut().downcast_mut::<ManagedScreen>() else {
        return false;
    };
    screen.route_filter = Some(filter);
    true
}

fn filtered_routes(
    filter: abi::InventoryMenuRouteFilter,
    context: &[u8],
    source: &ItemStack,
    state: &State,
) -> u64 {
    let Some(source) = stack_bytes(source) else {
        return 0;
    };
    let Some(bytes) = state
        .wide
        .as_ref()
        .map_or_else(|| encode(&state.stacks), |wide| encode_wide(&wide.slots))
    else {
        return 0;
    };
    let slots: Vec<_> = bytes
        .iter()
        .map(|bytes| bytes.as_deref().map_or(Str::EMPTY, Str::new))
        .collect();
    // SAFETY: the serialized slots, context and source live through the pure callback.
    invoke_callback(|| unsafe {
        filter(
            Str::new(context),
            Str::new(&source),
            slots.as_ptr(),
            slots.len(),
        )
    })
}

fn view(id: InventoryId) -> View {
    let mut views = lock(&VIEWS);
    views.retain(|_, view| view.strong_count() != 0);
    views.get(&id).and_then(Weak::upgrade).unwrap_or_else(|| {
        let view = Arc::new(Mutex::new(None));
        views.insert(id, Arc::downgrade(&view));
        view
    })
}

fn validity_check(
    id: InventoryId,
    context: Arc<[u8]>,
    callback: abi::InventoryMenuValidityCallback,
) -> Arc<ValidateMenu> {
    Arc::new(move |player| {
        if IN_CALLBACK.get() {
            return false;
        }
        let Some(player) = player.as_any().downcast_ref::<Player>() else {
            return false;
        };
        let world = player.world();
        if world.uuid != id.0 {
            return false;
        }
        let validity = abi::InventoryMenuValidity {
            player: abi::PlayerRef(ptr::from_ref(player).cast()),
            world: ptr::from_ref(world.as_ref()).cast(),
            inventory: id.2,
            context: Str::new(&context),
        };
        // SAFETY: context and player live until the callback returns.
        invoke_callback(|| unsafe { callback(&raw const validity) })
    })
}

fn item_rule(context: Arc<[u8]>, accepts: abi::InventoryMenuAccept) -> Arc<Rule> {
    Arc::new(move |slot, stack| {
        stack_bytes(stack).is_some_and(|bytes| {
            // SAFETY: both arguments are borrowed during this synchronous predicate.
            invoke_callback(|| unsafe { accepts(Str::new(&context), slot, Str::new(&bytes)) })
        })
    })
}

fn move_route(context: Arc<[u8]>, route: abi::InventoryMenuRoute) -> Arc<Route> {
    Arc::new(move |stack| {
        stack_bytes(stack).map_or(0, |bytes| {
            // SAFETY: both arguments are borrowed during this synchronous routing callback.
            invoke_callback(|| unsafe { route(Str::new(&context), Str::new(&bytes)) })
        })
    })
}

#[derive(Clone, Copy)]
enum Close {
    Keep,
    Inventory(u64),
    Ground(u64),
}

pub(super) unsafe extern "C" fn open(raw: *const abi::InventoryMenuManagedOpen) -> bool {
    open_impl(
        (raw, None),
        ptr::null(),
        ptr::null(),
        None,
        None,
        false,
        Close::Keep,
    )
}

pub(super) unsafe extern "C" fn open_named(
    raw: *const abi::InventoryMenuManagedOpen,
    title: Str,
) -> bool {
    open_impl(
        (raw, super::display_name(title)),
        ptr::null(),
        ptr::null(),
        None,
        None,
        false,
        Close::Keep,
    )
}

pub(super) unsafe extern "C" fn open_limited(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u8,
) -> bool {
    if limits.is_null() {
        return false;
    }
    open_impl(
        (raw, None),
        limits,
        ptr::null(),
        None,
        None,
        false,
        Close::Keep,
    )
}

pub(super) unsafe extern "C" fn open_returning(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u8,
    return_slots: u64,
) -> bool {
    if limits.is_null() || return_slots == 0 {
        return false;
    }
    open_impl(
        (raw, None),
        limits,
        ptr::null(),
        None,
        None,
        false,
        Close::Inventory(return_slots),
    )
}

pub(super) unsafe extern "C" fn open_dropping(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u8,
    drop_slots: u64,
) -> bool {
    if limits.is_null() || drop_slots == 0 {
        return false;
    }
    open_impl(
        (raw, None),
        limits,
        ptr::null(),
        None,
        None,
        false,
        Close::Ground(drop_slots),
    )
}

pub(super) unsafe extern "C" fn open_wide(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u32,
) -> bool {
    if limits.is_null() {
        return false;
    }
    open_impl(
        (raw, None),
        ptr::null(),
        limits,
        None,
        None,
        false,
        Close::Keep,
    )
}

pub(super) unsafe extern "C" fn open_capacity(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u32,
    capacity: abi::InventoryMenuCapacity,
) -> bool {
    if limits.is_null() {
        return false;
    }
    open_impl(
        (raw, None),
        ptr::null(),
        limits,
        Some(capacity),
        None,
        false,
        Close::Keep,
    )
}

pub(super) unsafe extern "C" fn open_conversion(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u32,
    capacity: abi::InventoryMenuCapacity,
    conversion: abi::InventoryMenuConversion,
) -> bool {
    if limits.is_null() {
        return false;
    }
    open_impl(
        (raw, None),
        ptr::null(),
        limits,
        Some(capacity),
        Some(conversion),
        false,
        Close::Keep,
    )
}

pub(super) unsafe extern "C" fn open_recovery(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u32,
    capacity: Option<abi::InventoryMenuCapacity>,
    conversion: Option<abi::InventoryMenuConversion>,
) -> bool {
    if limits.is_null() {
        return false;
    }
    open_impl(
        (raw, None),
        ptr::null(),
        limits,
        capacity,
        conversion,
        true,
        Close::Keep,
    )
}

#[expect(clippy::too_many_lines, reason = "one checked open transaction")]
fn open_impl(
    (raw, title): (
        *const abi::InventoryMenuManagedOpen,
        Option<pumpkin_util::text::TextComponent>,
    ),
    limits: *const u8,
    wide_limits: *const u32,
    capacity: Option<abi::InventoryMenuCapacity>,
    conversion: Option<abi::InventoryMenuConversion>,
    recover_saved: bool,
    close: Close,
) -> bool {
    let return_slots = match close {
        Close::Keep => 0,
        Close::Inventory(mask) | Close::Ground(mask) => mask,
    };
    if IN_CALLBACK.get() {
        return false;
    }
    // SAFETY: the caller borrows the request and its nested arrays for this call.
    let Some(raw) = (unsafe { raw.as_ref() }) else {
        return false;
    };
    let request = &raw.base;
    if raw.world.is_null()
        || raw.context.len > abi::MAX_MENU_VALIDITY_CONTEXT
        || !(9..=54).contains(&request.count)
        || !request.count.is_multiple_of(9)
        || request.access.is_null()
        || request.title.len > 256
        || raw.control_count > 54
        || (raw.control_count != 0 && raw.controls.is_null())
    {
        return false;
    }
    // SAFETY: the player handle is borrowed from a live hook.
    let Some(player) = (unsafe { request.player.0.cast::<Player>().as_ref() }) else {
        return false;
    };
    let Some(kind) = KINDS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&request.kind)
        .copied()
    else {
        return false;
    };
    let Some(callback) = kind.managed else {
        return false;
    };
    let world = player.world();
    if !ptr::eq(raw.world, ptr::from_ref(world.as_ref()).cast()) {
        return false;
    }
    let id = (world.uuid, request.kind, request.inventory);
    // SAFETY: the validated count covers the borrowed access array.
    let Some((access, policies)): Option<(Vec<_>, Vec<_>)> =
        (unsafe { std::slice::from_raw_parts(request.access, request.count) })
            .iter()
            .copied()
            .map(decode_managed_access)
            .collect()
    else {
        return false;
    };
    let controls = if raw.control_count == 0 {
        &[]
    } else {
        // SAFETY: non-null control array has the declared length.
        unsafe { std::slice::from_raw_parts(raw.controls, raw.control_count) }
    };
    let Some(actions) = menu_actions(kind, id, &access, controls) else {
        return false;
    };
    let control_mask = actions.iter().fold(0, |mask, (slot, _)| mask | (1 << slot));
    if return_slots >> request.count != 0
        || return_slots & control_mask != 0
        || !valid_returns(return_slots, &access, &policies)
    {
        return false;
    }
    let wide_limits = if wide_limits.is_null() {
        None
    } else {
        // SAFETY: one limit for each validated container slot, borrowed for this call.
        let limits = unsafe { std::slice::from_raw_parts(wide_limits, request.count) };
        if policies.iter().any(|&policy| policy != 0)
            || limits
                .iter()
                .enumerate()
                .any(|(i, &limit)| control_mask & (1 << i) != 0 && limit != 0)
        {
            return false;
        }
        Some(limits)
    };
    // SAFETY: the caller borrows the immutable context for this call.
    let context: Arc<[u8]> = unsafe { raw.context.bytes() }.into();
    let dynamic_capacity: Option<Arc<CapacityRule>> = capacity.map(|callback| {
        let context = Arc::clone(&context);
        Arc::new(move |slot: usize, stack: &ItemStack| {
            if control_mask & (1 << slot) != 0 || stack.is_empty() {
                return 0;
            }
            stack_bytes(&stack.copy_with_count(1)).map_or(0, |bytes| {
                // SAFETY: callback receives borrowed, native-safe item bytes and copied context.
                invoke_callback(|| unsafe {
                    callback(
                        Str::new(&context),
                        slot as u8,
                        Str::new(&bytes),
                        u32::from(stack.get_max_stack_size()),
                    )
                })
            })
        }) as Arc<CapacityRule>
    });
    let validity = validity_check(id, Arc::clone(&context), raw.validity);
    if !validity(player) {
        return false;
    }
    let view = view(id);
    {
        let mut current = lock(&view);
        // A shared alias would let one viewer collect another viewer's inputs.
        if let Some(state) = current.as_ref()
            && (return_slots != 0 || state.return_slots != 0)
        {
            return false;
        }
        if current.is_none() {
            let (stacks, wide) = if let Some(limits) = wide_limits {
                let Some(descriptors) = initialize_descriptors(request) else {
                    return false;
                };
                let Some(wide) = (if recover_saved {
                    decode_wide_recovery(&descriptors, limits, dynamic_capacity.clone(), &access)
                } else {
                    decode_wide_with(&descriptors, limits, dynamic_capacity.clone())
                }) else {
                    return false;
                };
                (wide.project(), Some(wide))
            } else {
                let Some(stacks) = initialize_stacks(request) else {
                    return false;
                };
                (stacks, None)
            };
            *current = Some(State {
                stacks,
                access: access.clone(),
                policies,
                controls: control_mask,
                return_slots,
                drop_inputs: matches!(close, Close::Ground(_)),
                wide,
            });
        }
        if current.as_ref().is_none_or(|state| {
            state.stacks.len() != request.count
                || state.controls != control_mask
                || (wide_limits.is_some() && state.access != access)
                || state.wide.as_ref().map(|state| state.limits.as_slice()) != wide_limits
                || state.wide.as_ref().is_some_and(|wide| {
                    match (&wide.capacity, &dynamic_capacity) {
                        (None, None) => false,
                        (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                        _ => true,
                    }
                })
        }) {
            return false;
        }
    }
    let rule = item_rule(Arc::clone(&context), raw.accepts);
    let conversion: Option<Arc<ConversionRule>> = conversion.map(|callback| {
        let context = Arc::clone(&context);
        Arc::new(move |slot: usize, old: &ItemStack, token: &ItemStack| {
            let old = stack_bytes(old)?;
            let token = stack_bytes(&token.copy_with_count(1))?;
            let mut returned = crate::native::Returned::default();
            let sink = crate::native::sink(&mut returned);
            // SAFETY: all arguments are borrowed for the synchronous pure callback.
            if !invoke_callback(|| unsafe {
                callback(
                    Str::new(&context),
                    slot as u8,
                    Str::new(&old),
                    Str::new(&token),
                    sink,
                )
            }) {
                return None;
            }
            let [(0, bytes)] = returned.as_slice() else {
                return None;
            };
            let result = stacks::read_stack(Str::new(bytes))?;
            (result.item_count == 1 && !result.is_empty()).then_some(result)
        }) as Arc<ConversionRule>
    });
    let route = move_route(Arc::clone(&context), raw.quick_move);
    let limits = slot_limits(limits, request.count);
    if !Arc::ptr_eq(&world, &player.world()) {
        return false;
    }
    player.increment_screen_handler_sync_id();
    let owner = world
        .get_player_by_id(player.entity_id())
        .map(|p| Arc::downgrade(&p));
    let persisted_context = Arc::clone(&context);
    let Some(mut menu) = ManagedScreen::new(
        player.screen_handler_sync_id.load(Ordering::Relaxed),
        player,
        view,
        validity,
        actions,
        &rule,
        route,
        &limits,
        Arc::new(move |player, transfer, wide, operation, earned| {
            persist_managed(
                kind,
                callback,
                id,
                &persisted_context,
                player,
                transfer,
                wide,
                operation,
                earned,
            )
        }),
        Arc::new(move |sync_id, counts| {
            owner
                .as_ref()
                .and_then(Weak::upgrade)
                .is_some_and(|p| crate::player_actions::wide_menu_counts(&p, sync_id, counts))
        }),
        conversion,
    ) else {
        return false;
    };
    menu.context = context;
    // SAFETY: title is borrowed through the open request.
    let title = title.unwrap_or_else(|| super::menu_title(unsafe { request.title.str() }));
    player.open_handled_screen_direct(Arc::new(Mutex::new(menu)), &title);
    true
}

fn valid_returns(mask: u64, access: &[super::SlotAccess], policies: &[u8]) -> bool {
    mask == 0
        || access
            .iter()
            .zip(policies)
            .enumerate()
            .all(|(i, (slot, policy))| mask & (1 << i) == 0 || (slot.take && *policy == 0))
}

fn slot_limits(limits: *const u8, count: usize) -> Vec<u8> {
    if limits.is_null() {
        vec![0; count]
    } else {
        // SAFETY: open_limited supplies one entry per validated slot for this call.
        unsafe { std::slice::from_raw_parts(limits, count) }.to_vec()
    }
}

fn stack_bytes(stack: &ItemStack) -> Option<bytes::Bytes> {
    let bytes = Nbt::from(stack.to_nbt()?).write();
    (bytes.len() <= abi::MAX_STACK_BYTES).then_some(bytes)
}

fn decode_wide_slots(stacks: &[Str], limits: &[u32]) -> Option<WideState> {
    if stacks.len() != limits.len() {
        return None;
    }
    let slots = stacks
        .iter()
        .map(|stack| {
            if stack.len > abi::MAX_STACK_BYTES {
                return None;
            }
            if stack.len == 0 {
                Some(WideStack::empty())
            } else {
                // SAFETY: descriptors are borrowed for the validated initializer/mutation call.
                crate::menu_checkpoint::read_wide(unsafe { stack.bytes() })
            }
        })
        .collect::<Option<Vec<_>>>()?;
    Some(WideState {
        slots,
        limits: limits.to_vec(),
        capacity: None,
    })
}

fn decode_wide_with(
    stacks: &[Str],
    limits: &[u32],
    capacity: Option<Arc<CapacityRule>>,
) -> Option<WideState> {
    let mut wide = decode_wide_slots(stacks, limits)?;
    wide.capacity = capacity;
    fits_capacity(&wide).then_some(wide)
}

fn fits_capacity(wide: &WideState) -> bool {
    wide.slots
        .iter()
        .zip(&wide.limits)
        .enumerate()
        .all(|(index, (stack, &limit))| {
            let limit = wide
                .capacity
                .as_ref()
                .map_or(limit, |rule| rule(index, stack.template()));
            stack.fits(limit)
        })
}

fn decode_wide_recovery(
    stacks: &[Str],
    limits: &[u32],
    capacity: Option<Arc<CapacityRule>>,
    access: &[super::SlotAccess],
) -> Option<WideState> {
    let mut wide = decode_wide_slots(stacks, limits)?;
    wide.capacity = capacity;
    (access.len() == wide.slots.len()
        && wide
            .slots
            .iter()
            .zip(access)
            .enumerate()
            .all(|(index, (stack, access))| {
                access.take || stack.fits(wide.limit(index, stack.template()))
            }))
    .then_some(wide)
}

fn fits_recovery(next: &WideState, before: &[WideStack], access: &[super::SlotAccess]) -> bool {
    before.len() == next.slots.len()
        && access.len() == next.slots.len()
        && next.slots.iter().zip(before).zip(access).enumerate().all(
            |(index, ((new, old), access))| {
                new.fits(next.limit(index, new.template()))
                    || (access.take && old.matches(new.template()) && new.count() <= old.count())
            },
        )
}

#[derive(Clone, Copy)]
enum Recovery<'a> {
    Strict,
    Before(&'a [WideStack]),
    Refresh,
}

fn encode_wide(stacks: &[WideStack]) -> Option<Vec<Option<bytes::Bytes>>> {
    stacks
        .iter()
        .map(|stack| {
            if stack.is_empty() {
                Some(None)
            } else {
                let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
                (bytes.len() <= abi::MAX_STACK_BYTES).then_some(Some(bytes))
            }
        })
        .collect()
}

pub(super) unsafe extern "C" fn mutate(raw: *const abi::InventoryMenuMutation) -> bool {
    mutate_impl(raw, ptr::null(), ptr::null(), false)
}

pub(super) unsafe extern "C" fn mutate_wide(
    raw: *const abi::InventoryMenuMutation,
    limits: *const u32,
) -> bool {
    if limits.is_null() {
        return false;
    }
    mutate_impl(raw, limits, ptr::null(), false)
}

pub(super) unsafe extern "C" fn mutate_recovery(
    raw: *const abi::InventoryMenuMutation,
    limits: *const u32,
    before: *const Str,
) -> bool {
    if limits.is_null() {
        return false;
    }
    mutate_impl(raw, limits, before, true)
}

fn mutate_impl(
    raw: *const abi::InventoryMenuMutation,
    limits: *const u32,
    before: *const Str,
    recover: bool,
) -> bool {
    if IN_CALLBACK.get() {
        return false;
    }
    // SAFETY: caller borrows the mutation request.
    let Some(raw) = (unsafe { raw.as_ref() }) else {
        return false;
    };
    apply_replacement(
        &abi::InventoryMenuReplacement {
            world: raw.world,
            kind: raw.kind,
            inventory: raw.inventory,
            stacks: raw.stacks,
            access: raw.access,
            count: raw.count,
            limits,
            archive: ptr::null(),
            cell: ptr::null(),
        },
        before,
        recover,
        |_, _| {
            // SAFETY: the mod supplies a synchronous guarded write with a live callback context.
            invoke_callback(|| unsafe { (raw.persist)(raw.persist_context) })
        },
    )
}

pub(super) unsafe extern "C" fn replace_journaled(
    raw: *const abi::InventoryMenuReplacement,
) -> bool {
    if IN_CALLBACK.get() {
        return false;
    }
    // SAFETY: the request and its participants are borrowed for this call.
    let Some(raw) = (unsafe { raw.as_ref() }) else {
        return false;
    };
    // SAFETY: the request borrows the optional participant descriptors.
    let (archive, cell) = unsafe { (raw.archive.as_ref(), raw.cell.as_ref()) };
    let mut publication = None;
    let applied = apply_replacement(raw, ptr::null(), false, |world, kind| {
        let Some(change) = replacement::commit(world, kind.owner, archive, cell) else {
            return false;
        };
        publication = change;
        true
    });
    if let Some(change) = publication {
        // SAFETY: the same world handle remains live for the synchronous call.
        if let Some(world) = unsafe { crate::content::world(raw.world) } {
            change.publish(world);
        }
    }
    applied
}

fn apply_replacement(
    raw: &abi::InventoryMenuReplacement,
    before: *const Str,
    recover: bool,
    persist: impl FnOnce(&pumpkin_core::world::World, Kind) -> bool,
) -> bool {
    let kind = KINDS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&raw.kind)
        .copied();
    if !(9..=54).contains(&raw.count)
        || !raw.count.is_multiple_of(9)
        || raw.stacks.is_null()
        || raw.access.is_null()
    {
        return false;
    }
    let Some(kind) = kind.filter(|kind| kind.managed.is_some()) else {
        return false;
    };
    // SAFETY: world is a borrowed handle from the mod's current callback.
    let Some(world) = (unsafe { crate::content::world(raw.world) }) else {
        return false;
    };
    // SAFETY: validated arrays are borrowed for this call.
    let Some((access, policies)): Option<(Vec<_>, Vec<_>)> =
        (unsafe { std::slice::from_raw_parts(raw.access, raw.count) })
            .iter()
            .copied()
            .map(decode_managed_access)
            .collect()
    else {
        return false;
    };
    // SAFETY: the request borrows the complete stack array.
    let descriptors = unsafe { std::slice::from_raw_parts(raw.stacks, raw.count) };
    let (stacks, wide) = if raw.limits.is_null() {
        let Some(stacks): Option<Vec<_>> = descriptors
            .iter()
            .copied()
            .map(|stack| {
                if stack.len == 0 {
                    Some(ItemStack::EMPTY.clone())
                } else {
                    stacks::read_stack(stack)
                }
            })
            .collect()
        else {
            return false;
        };
        (stacks, None)
    } else {
        if policies.iter().any(|&policy| policy != 0) {
            return false;
        }
        // SAFETY: one logical limit per validated slot.
        let limits = unsafe { std::slice::from_raw_parts(raw.limits, raw.count) };
        let Some(wide) = decode_wide_slots(descriptors, limits) else {
            return false;
        };
        (wide.project(), Some(wide))
    };
    let expected = if before.is_null() {
        None
    } else {
        let Some(wide) = wide.as_ref() else {
            return false;
        };
        // SAFETY: recovery's exact preimage has the same validated count as the replacement.
        let descriptors = unsafe { std::slice::from_raw_parts(before, raw.count) };
        let Some(expected) = decode_wide_slots(descriptors, &wide.limits) else {
            return false;
        };
        Some(expected.slots)
    };
    let view = view((world.uuid, raw.kind, raw.inventory));
    let policy = if recover {
        expected
            .as_deref()
            .map_or(Recovery::Refresh, Recovery::Before)
    } else {
        Recovery::Strict
    };
    apply_mutation_with_before(&view, stacks, access, policies, wide, policy, || {
        persist(world, kind)
    })
}

fn apply_mutation_with_before(
    view: &View,
    stacks: Vec<ItemStack>,
    access: Vec<super::SlotAccess>,
    policies: Vec<u8>,
    mut wide: Option<WideState>,
    recovery: Recovery<'_>,
    persist: impl FnOnce() -> bool,
) -> bool {
    let mut current = lock(view);
    if current.as_ref().is_some_and(|state| {
        state.stacks.len() != stacks.len()
            || !valid_returns(state.return_slots, &access, &policies)
            || state.wide.is_some() != wide.is_some()
            || wide.as_ref().is_some_and(|wide| {
                wide.limits
                    .iter()
                    .enumerate()
                    .any(|(i, &limit)| state.controls & (1 << i) != 0 && limit != 0)
            })
            || access.iter().enumerate().any(|(slot, access)| {
                state.controls & (1 << slot) != 0 && (access.take || access.insert)
            })
    }) {
        return false;
    }
    if let Some(next) = wide.as_mut() {
        next.capacity = current
            .as_ref()
            .and_then(|state| state.wide.as_ref())
            .and_then(|old| old.capacity.clone());
        let old = current.as_ref().and_then(|state| state.wide.as_ref());
        let valid = match recovery {
            Recovery::Before(expected) => {
                !old.is_some_and(|old| {
                    old.slots.len() != expected.len()
                        || !old.slots.iter().zip(expected).all(|(a, b)| a.same(b))
                }) && fits_recovery(next, expected, &access)
            }
            Recovery::Refresh => old.map_or_else(
                || fits_recovery(next, &next.slots, &access),
                |old| fits_recovery(next, &old.slots, &access),
            ),
            Recovery::Strict => fits_capacity(next),
        };
        if !valid {
            return false;
        }
    }
    if !persist() {
        return false;
    }
    if let Some(state) = current.as_mut() {
        state.stacks = stacks;
        state.access = access;
        state.wide = wide;
        state.policies = policies;
    }
    true
}

// Narrow read-only diagnostic of an ordinary cursor-to-player return.
// No container, overflow, drop, conversion or return-slot operation is observed.
fn observes_player_return(
    transfer: &super::MenuTransfer<'_>,
    wide: Option<(&[WideStack], &[WideStack])>,
    converted: Option<usize>,
    return_slot: Option<usize>,
    ground: bool,
) -> bool {
    tracing::enabled!(
        target: "moddedmc::managed_menu_outcome",
        tracing::Level::DEBUG
    ) && wide.is_none()
        && converted.is_none()
        && return_slot.is_none()
        && !ground
        && !transfer.before_cursor.is_empty()
        && transfer.after_cursor.is_empty()
        && transfer.drops.is_empty()
        && transfer.overflow.is_empty()
        && !transfer.container_changed()
}

fn log_player_return_outcome(outcome: &'static str) {
    tracing::debug!(
        target: "moddedmc::managed_menu_outcome",
        outcome = outcome,
        "managed player-only persistence"
    );
}

#[allow(clippy::too_many_arguments)] // Mirrors the managed-inventory callback ABI one-to-one.
fn persist_managed(
    kind: Kind,
    callback: abi::InventoryMenuManagedCallback,
    id: InventoryId,
    context: &[u8],
    player: &dyn InventoryPlayer,
    transfer: &super::MenuTransfer<'_>,
    wide: Option<(&[WideStack], &[WideStack])>,
    operation: screen::Operation,
    earned: &mut Option<super::cooking_awards::Award>,
) -> bool {
    let (converted, return_slot, ground) = match operation {
        screen::Operation::Edit { converted } => (converted, None, false),
        screen::Operation::Return { slot, ground } => (None, Some(slot), ground),
    };
    let Some(player) = player.as_any().downcast_ref::<Player>() else {
        return false;
    };
    let world = player.world();
    if world.uuid != id.0 {
        return false;
    }
    let raw_world = ptr::from_ref(world.as_ref()).cast();
    if !transfer.drops.is_empty() && transfer.player_save.is_none() {
        return false;
    }
    let observe_player_return =
        observes_player_return(transfer, wide, converted, return_slot, ground);
    let checkpoint = match transfer.player_save {
        Some(_) => {
            let Some(checkpoint) = crate::menu_checkpoint::Pending::prepare_with_conversion(
                player, transfer, wide, converted, ground,
            ) else {
                if observe_player_return {
                    log_player_return_outcome("player_checkpoint_prepare_refused");
                }
                return false;
            };
            Some(checkpoint)
        }
        None if converted.is_some() => return false,
        None => None,
    };
    let changed = wide.map_or_else(
        || transfer.container_changed(),
        |(before, after)| !before.iter().zip(after).all(|(a, b)| a.same(b)),
    );
    if !changed {
        let committed = super::persist_player_only(player, raw_world, checkpoint.as_ref());
        if observe_player_return {
            let outcome = match (checkpoint.is_some(), committed) {
                (true, true) => "player_checkpoint_committed",
                (true, false) => "player_checkpoint_commit_refused",
                (false, true) => "player_no_checkpoint_accepted",
                (false, false) => "player_required_checkpoint_missing",
            };
            log_player_return_outcome(outcome);
        }
        return committed;
    }
    let encoded = wide.map_or_else(
        || {
            (
                encode(transfer.before_container),
                encode(transfer.after_container),
            )
        },
        |(before, after)| (encode_wide(before), encode_wide(after)),
    );
    let (Some(before), Some(bytes)) = encoded else {
        return false;
    };
    let slots: Vec<_> = bytes
        .iter()
        .map(|bytes| bytes.as_deref().map_or(Str::EMPTY, Str::new))
        .collect();
    let viewer = checkpoint.as_ref().map(|pending| {
        crate::player_transactions::ManagedCustody::from_pending(raw_world, pending)
    });
    let mut transaction = Transaction::new(raw_world, kind.owner)
        .with_return_slot(return_slot)
        .with_before_slots(before)
        .with_checkpoint(checkpoint, player.requires_durable_menu_checkpoint());
    let change = abi::InventoryMenuManagedChange {
        base: abi::InventoryMenuChange {
            world: raw_world,
            player_uuid: *player.gameprofile.id.as_bytes(),
            inventory: id.2,
            stacks: slots.as_ptr(),
            count: slots.len(),
            overflow: ptr::NonNull::<Str>::dangling().as_ptr(),
            overflow_count: 0,
            transaction: (&raw mut transaction).cast(),
            commit: Transaction::commit,
        },
        context: Str::new(context),
        commit_external,
    };
    crate::player_transactions::with_managed_custody(viewer, || {
        // SAFETY: the change and all its borrowed fields are live for the callback.
        invoke_callback(|| unsafe { callback(&raw const change) });
    });
    transaction.publish_checkpoint(player);
    *earned = transaction.take_cooking();
    transaction.committed
}

unsafe extern "C" fn commit_external(
    transaction: *mut c_void,
    context: *mut c_void,
    persist: abi::InventoryMenuPersist,
) -> bool {
    // SAFETY: this callback borrows the current transaction from persist_managed.
    let Some(transaction) = (unsafe { transaction.cast::<Transaction>().as_mut() }) else {
        return false;
    };
    if transaction.committed || transaction.has_world_drops() {
        return false;
    }
    // SAFETY: the mod borrows its persistence context for this synchronous call.
    transaction.persist_external(|| unsafe { persist(context) })
}

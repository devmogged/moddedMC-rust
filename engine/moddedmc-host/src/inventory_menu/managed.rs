//! Managed menus add shared access and external transactions to the legacy menu API.
use std::{ffi::c_void, sync::Arc};

use super::{
    HashMap, IN_CALLBACK, InventoryId, InventoryPlayer, ItemStack, KINDS, Kind, LazyLock, Mutex,
    Nbt, Ordering, Player, Str, Transaction, ValidateMenu, Weak, abi, decode_access, encode,
    initialize_descriptors, initialize_stacks, invoke_callback, lock, menu_actions, ptr, stacks,
};

pub mod replacement;
pub(super) mod screen;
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

pub(super) unsafe extern "C" fn open(raw: *const abi::InventoryMenuManagedOpen) -> bool {
    open_impl(raw, ptr::null(), ptr::null(), None, None, false)
}

pub(super) unsafe extern "C" fn open_limited(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u8,
) -> bool {
    if limits.is_null() {
        return false;
    }
    open_impl(raw, limits, ptr::null(), None, None, false)
}

pub(super) unsafe extern "C" fn open_wide(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u32,
) -> bool {
    if limits.is_null() {
        return false;
    }
    open_impl(raw, ptr::null(), limits, None, None, false)
}

pub(super) unsafe extern "C" fn open_capacity(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u32,
    capacity: abi::InventoryMenuCapacity,
) -> bool {
    if limits.is_null() {
        return false;
    }
    open_impl(raw, ptr::null(), limits, Some(capacity), None, false)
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
        raw,
        ptr::null(),
        limits,
        Some(capacity),
        Some(conversion),
        false,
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
    open_impl(raw, ptr::null(), limits, capacity, conversion, true)
}

#[expect(clippy::too_many_lines, reason = "one checked open transaction")]
fn open_impl(
    raw: *const abi::InventoryMenuManagedOpen,
    limits: *const u8,
    wide_limits: *const u32,
    capacity: Option<abi::InventoryMenuCapacity>,
    conversion: Option<abi::InventoryMenuConversion>,
    recover_saved: bool,
) -> bool {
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
    let Some(kind) = lock(&KINDS).get(&request.kind).copied() else {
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
        Arc::new(move |player, transfer, wide, converted| {
            persist_managed(
                kind,
                callback,
                id,
                &persisted_context,
                player,
                transfer,
                wide,
                converted,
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
    let title = super::menu_title(unsafe { request.title.str() });
    player.open_handled_screen_direct(Arc::new(Mutex::new(menu)), &title);
    true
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
    let kind = lock(&KINDS).get(&raw.kind).copied();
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

#[cfg(test)]
fn apply_mutation(
    view: &View,
    stacks: Vec<ItemStack>,
    access: Vec<super::SlotAccess>,
    policies: Vec<u8>,
    wide: Option<WideState>,
    persist: impl FnOnce() -> bool,
) -> bool {
    apply_mutation_with_before(
        view,
        stacks,
        access,
        policies,
        wide,
        Recovery::Strict,
        persist,
    )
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

#[allow(clippy::too_many_arguments)] // Mirrors the managed-inventory callback ABI one-to-one.
fn persist_managed(
    kind: Kind,
    callback: abi::InventoryMenuManagedCallback,
    id: InventoryId,
    context: &[u8],
    player: &dyn InventoryPlayer,
    transfer: &super::MenuTransfer<'_>,
    wide: Option<(&[WideStack], &[WideStack])>,
    converted: Option<usize>,
) -> bool {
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
    let checkpoint = match transfer.player_save {
        Some(_) => match crate::menu_checkpoint::Pending::prepare_with_conversion(
            player, transfer, wide, converted,
        ) {
            Some(checkpoint) => Some(checkpoint),
            None => return false,
        },
        None if converted.is_some() => return false,
        None => None,
    };
    let changed = wide.map_or_else(
        || transfer.container_changed(),
        |(before, after)| !before.iter().zip(after).all(|(a, b)| a.same(b)),
    );
    if !changed {
        return super::persist_player_only(player, raw_world, checkpoint.as_ref());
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
    let mut transaction = Transaction::new(raw_world, kind.owner)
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
    // SAFETY: the change and all its borrowed fields are live for the callback.
    invoke_callback(|| unsafe { callback(&raw const change) });
    transaction.publish_checkpoint(player);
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

#[cfg(test)]
mod tests {
    use super::{
        Arc, ItemStack, Mutex, Recovery, State, Str, View, WideStack, WideState, apply_mutation,
        apply_mutation_with_before, decode_wide_recovery, decode_wide_with, encode_wide, lock,
    };
    use pumpkin_core::{
        plugin::{
            BoxFuture, EventRwHandler,
            api::events::inventory::inventory_interact::InventoryInteractEvent,
            player::inventory_interact::InventoryClickEvent,
        },
        server::Server,
    };
    use pumpkin_data::{
        data_component_impl::EquipmentSlot, item::Item, screen::WindowType, sound::Sound,
        statistic::StatisticCategory,
    };
    use pumpkin_inventory::{
        entity_equipment::EntityEquipment,
        native_menu::{MenuInventory, NativeMenu, SlotAccess},
        player::player_inventory::PlayerInventory,
        screen_handler::{ClickType, InventoryPlayer, ScreenHandler},
    };
    use pumpkin_protocol::java::client::play::{
        CSetContainerContent, CSetContainerProperty, CSetContainerSlot, CSetCursorItem,
        CSetPlayerInventory, CSetSelectedSlot,
    };
    use std::sync::atomic::{AtomicU8, Ordering};

    use pumpkin_protocol::java::server::play::SlotActionType;

    struct CursorPlayer(Arc<PlayerInventory>);

    impl InventoryPlayer for CursorPlayer {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn get_inventory(&self) -> Arc<PlayerInventory> {
            Arc::clone(&self.0)
        }

        fn drop_item(&self, _: ItemStack, _: bool) {}
        fn has_infinite_materials(&self) -> bool {
            false
        }
        fn is_creative(&self) -> bool {
            false
        }
        fn experience_level(&self) -> i32 {
            0
        }
        fn add_experience_levels(&self, _: i32) {}
        fn enchantment_seed(&self) -> i32 {
            0
        }
        fn set_enchantment_seed(&self, _: i32) {}
        fn enqueue_inventory_packet(&self, _: &CSetContainerContent, _: Option<WindowType>) {}
        fn enqueue_slot_packet(&self, _: &CSetContainerSlot, _: Option<WindowType>, _: usize) {}
        fn enqueue_cursor_packet(&self, _: &CSetCursorItem) {}
        fn enqueue_property_packet(&self, _: &CSetContainerProperty, _: Option<WindowType>) {}
        fn enqueue_slot_set_packet(&self, _: &CSetPlayerInventory) {}
        fn enqueue_set_held_item_packet(&self, _: &CSetSelectedSlot) {}
        fn enqueue_equipment_change(&self, _: &EquipmentSlot, _: &ItemStack) {}
        fn award_experience(&self, _: i32) {}
        fn increment_stat(&self, _: StatisticCategory, _: i32, _: i32) {}
        fn play_block_sound(&self, _: Sound, _: f32) {}
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[expect(
        clippy::too_many_lines,
        reason = "compare legacy and managed view lookup in one fixture"
    )]
    fn cursor_lookup_requires_the_exact_legacy_or_managed_view() {
        use super::super::{INVENTORIES, LiveInventory, cursor_for_view, legacy_inventory};
        use super::{ManagedScreen, Rule, VIEWS, accept_cursor_clicks, view};

        let player = CursorPlayer(Arc::new(PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::default(),
        )));
        let world = uuid::Uuid::new_v4();
        let legacy_id = (world, 1, 1);
        let managed_id = (world, 2, 1);
        let wrong_id = (world, 2, 2);
        let access = SlotAccess {
            take: true,
            insert: true,
        };
        let slots = Arc::new(MenuInventory::new(vec![ItemStack::EMPTY.clone(); 9]).unwrap());
        let legacy_view = Arc::new(Mutex::new(Some(LiveInventory {
            slots: Arc::clone(&slots),
            controls: 0,
        })));
        lock(&INVENTORIES).insert(legacy_id, Arc::downgrade(&legacy_view));
        let legacy =
            NativeMenu::new(1, &player, slots, vec![access; 9], Arc::new(|_, _| true)).unwrap();

        let managed_view = view(managed_id);
        let wrong_view = view(wrong_id);
        let mut managed_access = vec![access; 9];
        managed_access[..2].fill(SlotAccess {
            take: false,
            insert: false,
        });
        for view in [&managed_view, &wrong_view] {
            *lock(view) = Some(State {
                stacks: vec![ItemStack::EMPTY.clone(); 9],
                access: managed_access.clone(),
                policies: vec![0; 9],
                controls: 0b11,
                wide: None,
            });
        }
        let accepts: Arc<Rule> = Arc::new(|_, _| true);
        let mut managed = ManagedScreen::new(
            2,
            &player,
            managed_view.clone(),
            Arc::new(|_| true),
            vec![(0, Arc::new(|_, _| {})), (1, Arc::new(|_, _| {}))],
            &accepts,
            Arc::new(|_| 0),
            &[0; 9],
            Arc::new(|_, _, _, _| true),
            Arc::new(|_, _| true),
            None,
        )
        .unwrap();
        let lookup = |screen: &dyn ScreenHandler, id| {
            cursor_for_view(screen, id, legacy_inventory(id).as_ref(), None)
        };
        for (screen, id) in [
            (&legacy as &dyn ScreenHandler, legacy_id),
            (&managed as &dyn ScreenHandler, managed_id),
        ] {
            assert!(lookup(screen, id).unwrap().is_empty());
            let held = ItemStack::new(3, &Item::DIAMOND);
            *lock(&screen.get_behaviour().cursor_stack) = held.clone();
            assert!(lookup(screen, id).unwrap().are_equal(&held));
            assert!(lookup(screen, wrong_id).is_none());
            assert!(lookup(screen, (uuid::Uuid::nil(), id.1, id.2)).is_none());
        }
        assert!(lookup(&legacy, managed_id).is_none());
        assert!(lookup(&managed, legacy_id).is_none());
        assert_eq!(accept_cursor_clicks(&mut managed, wrong_id, 1), Some(false));
        managed.on_slot_click(0, 0, SlotActionType::Pickup, &player);
        assert!(managed.take_slot_action().is_none());
        assert_eq!(
            accept_cursor_clicks(&mut managed, managed_id, 1),
            Some(true)
        );
        assert_eq!(
            accept_cursor_clicks(&mut managed, managed_id, 1 << 8),
            Some(false)
        );
        managed.on_slot_click(1, 0, SlotActionType::Pickup, &player);
        assert!(managed.take_slot_action().is_none());
        managed.on_slot_click(0, 0, SlotActionType::Pickup, &player);
        assert!(managed.take_slot_action().is_some());
        assert!(!super::allow_result_actions(&mut managed, wrong_id, 2));
        assert!(super::allow_result_actions(&mut managed, managed_id, 2));
        managed.on_slot_click(0, 0, SlotActionType::QuickMove, &player);
        assert!(managed.take_slot_action().is_none());
        managed.on_slot_click(1, 0, SlotActionType::QuickMove, &player);
        assert!(managed.take_slot_action().is_some());
        assert!(
            lookup(&managed, managed_id)
                .unwrap()
                .are_equal(&ItemStack::new(3, &Item::DIAMOND))
        );
        assert!(
            lock(&managed_view)
                .as_ref()
                .unwrap()
                .stacks
                .iter()
                .all(ItemStack::is_empty)
        );
        lock(&INVENTORIES).remove(&legacy_id);
        lock(&VIEWS).remove(&managed_id);
        lock(&VIEWS).remove(&wrong_id);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn same_view_player_sync_defers_until_guarded_mutation_commits() {
        use super::{ManagedScreen, Rule};
        use crate::player_transactions::fixture_compare_slot;
        use pumpkin_inventory::inventory::Inventory;

        let player = CursorPlayer(Arc::new(PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::default(),
        )));
        let access = SlotAccess {
            take: true,
            insert: true,
        };
        let before = ItemStack::new(20, &Item::IRON_INGOT);
        let after = ItemStack::new(28, &Item::IRON_INGOT);
        let container_before = ItemStack::new(8, &Item::IRON_INGOT);
        player.0.set_stack(0, before.clone());
        let mut stacks = vec![ItemStack::EMPTY.clone(); 9];
        stacks[0] = container_before.clone();
        let view: View = Arc::new(Mutex::new(Some(State {
            stacks,
            access: vec![access; 9],
            policies: vec![0; 9],
            controls: 0,
            wide: None,
        })));
        let accepts: Arc<Rule> = Arc::new(|_, _| true);
        let mut screen = ManagedScreen::new(
            1,
            &player,
            Arc::clone(&view),
            Arc::new(|_| true),
            Vec::new(),
            &accepts,
            Arc::new(|_| 0),
            &[0; 9],
            Arc::new(|_, _, _, _| true),
            Arc::new(|_, _| true),
            None,
        )
        .unwrap();
        let player_slot = screen.get_behaviour().slots[9..]
            .iter()
            .position(|slot| slot.get_index() == 0)
            .unwrap()
            + 9;
        let empty = vec![ItemStack::EMPTY.clone(); 9];
        assert!(!apply_mutation(
            &view,
            empty.clone(),
            vec![access; 9],
            vec![0; 9],
            None,
            || fixture_compare_slot(&player.0, 0, after.clone(), after.clone())
        ));
        assert!(player.0.get_stack(0).are_equal(&before));
        assert!(lock(&view).as_ref().unwrap().stacks[0].are_equal(&container_before));

        assert!(apply_mutation(
            &view,
            empty,
            vec![access; 9],
            vec![0; 9],
            None,
            || {
                if !fixture_compare_slot(&player.0, 0, before, after.clone()) {
                    return false;
                }
                screen.send_content_updates();
                assert!(
                    screen.get_behaviour().slots[0]
                        .get_stack()
                        .are_equal(&container_before)
                );
                true
            }
        ));
        screen.send_content_updates();
        assert!(screen.get_behaviour().slots[0].get_stack().is_empty());
        assert!(
            screen.get_behaviour().slots[player_slot]
                .get_stack()
                .are_equal(&after)
        );
    }

    fn screen_state_marker(progress: i32, other: i32, count: u8) -> ItemStack {
        use pumpkin_data::data_component_impl::CustomDataImpl;
        use pumpkin_nbt::compound::NbtCompound;

        let mut state = NbtCompound::new();
        state.put_int("progress", progress);
        let mut data = NbtCompound::new();
        data.put_compound("moddedmc:screen_state", state);
        data.put_int("other", other);
        let mut stack = ItemStack::new(count, &Item::PAPER);
        stack.set_data_component(CustomDataImpl::new(data));
        stack
    }

    #[test]
    fn screen_state_refresh_preserves_quick_move_and_exact_item_preimages() {
        let marker = screen_state_marker;
        let open = SlotAccess {
            take: true,
            insert: true,
        };
        let closed = SlotAccess {
            take: false,
            insert: false,
        };
        // Only a presentation-compound change in an inaccessible slot may be
        // refreshed without rejecting the click. Real item mutations must fail.
        for (next_marker, next_item, marker_access, accepted) in [
            (marker(2, 7, 1), ItemStack::EMPTY.clone(), closed, true),
            (marker(2, 8, 1), ItemStack::EMPTY.clone(), closed, false),
            (marker(2, 7, 2), ItemStack::EMPTY.clone(), closed, false),
            (
                ItemStack::new(1, &Item::PAPER),
                ItemStack::EMPTY.clone(),
                closed,
                false,
            ),
            (
                marker(2, 7, 1),
                ItemStack::new(1, &Item::DIAMOND),
                closed,
                false,
            ),
            (marker(2, 7, 1), ItemStack::EMPTY.clone(), open, false),
        ] {
            assert_screen_state_click(&next_marker, &next_item, marker_access, accepted);
        }
    }

    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn assert_screen_state_click(
        next_marker: &ItemStack,
        next_item: &ItemStack,
        marker_access: SlotAccess,
        accepted: bool,
    ) {
        use super::{ManagedScreen, Rule};
        use pumpkin_inventory::inventory::Inventory;
        use std::sync::atomic::AtomicUsize;

        let open = SlotAccess {
            take: true,
            insert: true,
        };
        let player = CursorPlayer(Arc::new(PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::default(),
        )));
        let bowl = ItemStack::new(1, &Item::BOWL);
        player.0.set_stack(0, bowl.clone());
        let mut stacks = vec![ItemStack::EMPTY.clone(); 9];
        stacks[8] = screen_state_marker(1, 7, 1);
        let mut access = vec![open; 9];
        access[8] = marker_access;
        let view: View = Arc::new(Mutex::new(Some(State {
            stacks: stacks.clone(),
            access: access.clone(),
            policies: vec![0; 9],
            controls: 0,
            wide: None,
        })));
        let accepts: Arc<Rule> = Arc::new(|_, _| true);
        let calls = Arc::new(AtomicUsize::new(0));
        let persist_calls = Arc::clone(&calls);
        let expected_marker = next_marker.clone();
        let expected_bowl = bowl.clone();
        let mut screen = ManagedScreen::new(
            1,
            &player,
            Arc::clone(&view),
            Arc::new(|_| true),
            Vec::new(),
            &accepts,
            Arc::new(|_| 1),
            &[0; 9],
            Arc::new(move |_, transfer, _, _| {
                persist_calls.fetch_add(1, Ordering::Relaxed);
                assert!(transfer.before_container[0].is_empty());
                assert!(transfer.after_container[0].are_equal(&expected_bowl));
                assert!(transfer.before_container[8].are_equal(&expected_marker));
                assert!(transfer.after_container[8].are_equal(&expected_marker));
                true
            }),
            Arc::new(|_, _| true),
            None,
        )
        .unwrap();
        let player_slot = screen.get_behaviour().slots[9..]
            .iter()
            .position(|slot| slot.get_index() == 0)
            .unwrap()
            + 9;
        stacks[0] = next_item.clone();
        stacks[8] = next_marker.clone();
        assert!(apply_mutation(
            &view,
            stacks,
            access,
            vec![0; 9],
            None,
            || true
        ));
        // No screen sync between the guarded mutation and the packet.
        screen.on_slot_click(player_slot as i32, 0, SlotActionType::QuickMove, &player);
        assert_eq!(calls.load(Ordering::Relaxed), usize::from(accepted));
        let state = lock(&view);
        let state = state.as_ref().unwrap();
        assert!(state.stacks[8].are_equal(next_marker));
        if accepted {
            assert!(player.0.get_stack(0).is_empty());
            assert!(state.stacks[0].are_equal(&bowl));
        } else {
            assert!(player.0.get_stack(0).are_equal(&bowl));
            assert!(state.stacks[0].are_equal(next_item));
        }
    }

    #[derive(Default)]
    struct ControlEvents {
        cancel_at: AtomicU8,
        calls: Mutex<Vec<&'static str>>,
    }

    impl EventRwHandler<InventoryClickEvent> for ControlEvents {
        #[expect(
            clippy::unwrap_used,
            reason = "the event runs without the screen locks"
        )]
        fn handle<'a>(
            &'a self,
            _: &'a Arc<Server>,
            event: &'a mut InventoryClickEvent,
        ) -> BoxFuture<'a, ()> {
            Box::pin(async move {
                assert_eq!(event.window_type, Some(WindowType::Generic9x1));
                assert_eq!(event.click_type, ClickType::Left);
                assert_eq!(
                    (event.slot, event.raw_slot, event.hotbar_button),
                    (1, 1, -1)
                );
                assert!(
                    event
                        .clicked_item
                        .as_ref()
                        .is_some_and(|stack| { stack.are_equal(&ItemStack::new(1, &Item::STONE)) })
                );
                assert!(
                    event.cursor.as_ref().is_some_and(|stack| {
                        stack.are_equal(&ItemStack::new(3, &Item::DIAMOND))
                    })
                );
                let handler = event
                    .player
                    .current_screen_handler
                    .try_lock()
                    .unwrap()
                    .clone();
                assert!(handler.try_lock().is_ok());
                lock(&self.calls).push("click");
                event.cancelled = self.cancel_at.load(Ordering::Relaxed) == 1;
            })
        }
    }

    impl EventRwHandler<InventoryInteractEvent> for ControlEvents {
        fn handle<'a>(
            &'a self,
            _: &'a Arc<Server>,
            event: &'a mut InventoryInteractEvent,
        ) -> BoxFuture<'a, ()> {
            Box::pin(async move {
                lock(&self.calls).push("interact");
                event.cancelled = self.cancel_at.load(Ordering::Relaxed) == 2;
            })
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    async fn companion_controls_honor_inventory_events_once()
    -> Result<(), Box<dyn std::error::Error>> {
        use super::super::{Player, presentation};
        use super::{ManagedScreen, Rule, VIEWS, view};
        use moddedmc_api::{abi, native_screen::Role};
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{
            data::VanillaData,
            plugin::{EventPriority, player::player_custom_payload::PlayerCustomPayloadEvent},
        };
        use pumpkin_protocol::{
            VarInt,
            codec::item_stack_seralizer::OptionalItemStackHash,
            java::server::play::{SClickSlot, SlotActionType},
        };
        use pumpkin_util::{GameMode, math::vector3::Vector3};

        let root = std::env::temp_dir().join(format!("mmc-screen-{}", uuid::Uuid::new_v4()));
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        let simulated = server
            .spawn_simulated_player_with_persistence(
                &world,
                "ScreenTest",
                Vector3::new(0.0, 64.0, 0.0),
                GameMode::Survival,
                true,
            )
            .await?;
        let player = simulated.player();
        let events = Arc::new(ControlEvents::default());
        let pm = &server.plugin_manager;
        presentation::attach(&server);
        pm.register_blocking::<InventoryClickEvent, _>(events.clone(), EventPriority::Normal, None);
        pm.register_blocking::<InventoryInteractEvent, _>(
            events.clone(),
            EventPriority::Normal,
            None,
        );

        let id = (world.uuid, 1, 1);
        let view = view(id);
        let mut stacks = vec![ItemStack::EMPTY.clone(); 9];
        stacks[1] = ItemStack::new(1, &Item::STONE);
        *lock(&view) = Some(State {
            stacks,
            access: vec![
                SlotAccess {
                    take: false,
                    insert: false
                };
                9
            ],
            policies: vec![0; 9],
            controls: 1 << 1,
            wide: None,
        });
        let actions = events.clone();
        let accepts: Arc<Rule> = Arc::new(|_, _| true);
        let screen = ManagedScreen::new(
            1,
            player.as_ref(),
            view,
            Arc::new(|_| true),
            vec![(
                1,
                Arc::new(move |player, _| {
                    let player = player.as_any().downcast_ref::<Player>().unwrap();
                    let handler = player.current_screen_handler.try_lock().unwrap().clone();
                    assert!(handler.try_lock().is_ok());
                    lock(&actions.calls).push("action");
                }),
            )],
            &accepts,
            Arc::new(|_| 0),
            &[0; 9],
            Arc::new(|_, _, _, _| true),
            Arc::new(|_, _| true),
            None,
        )
        .unwrap();
        let held = ItemStack::new(3, &Item::DIAMOND);
        let cursor = screen.get_behaviour().cursor_stack.clone();
        *lock(&cursor) = held.clone();
        let handler = Arc::new(Mutex::new(screen));
        *lock(&player.current_screen_handler) = handler.clone();

        let send = |data: Vec<u8>| {
            pm.fire_blocking(
                &server,
                PlayerCustomPayloadEvent::new(
                    player.clone(),
                    abi::NATIVE_SCREEN.to_owned(),
                    data.into(),
                ),
            );
        };
        send(vec![1, 0]);
        let slot = abi::NativeScreenSlot {
            index: 1,
            role: Role::CursorControl as u8,
            x: 8,
            y: 20,
        };
        let layout = abi::NativeScreenLayout {
            width: 176,
            height: 182,
            inventory: [8, 100, 160],
            slots: &raw const slot,
            count: 1,
        };
        let status = abi::NativeScreenState {
            text: abi::Str::EMPTY,
            progress: -1,
            disabled_controls: 0,
        };
        let raw_player = abi::PlayerRef(std::ptr::from_ref(player.as_ref()).cast());
        // SAFETY: the live player, layout, slot and status are borrowed for this call.
        let token = unsafe {
            (presentation::TABLE.show)(raw_player, id.1, id.2, &raw const layout, &raw const status)
        };
        assert_ne!(token, 0);
        assert_eq!(token, lock(&handler).presentation.as_ref().unwrap().token);
        let click = |token: u64, sequence: u32| {
            let mut data = vec![1, 2];
            data.extend_from_slice(&token.to_be_bytes());
            data.extend_from_slice(&sequence.to_be_bytes());
            data.push(1);
            send(data);
        };
        click(token ^ 1, 1);
        assert!(lock(&events.calls).is_empty());
        for (sequence, cancel_at, expected) in [
            (1, 1, &["click"][..]),
            (2, 2, &["click", "interact"][..]),
            (3, 0, &["click", "interact", "action"][..]),
        ] {
            events.cancel_at.store(cancel_at, Ordering::Relaxed);
            player.on_slot_click(
                SClickSlot {
                    sync_id: VarInt(1),
                    revision: VarInt(0),
                    slot: 1,
                    button: SClickSlot::BUTTON_LEFT,
                    mode: SlotActionType::Pickup,
                    length_of_array: VarInt(0),
                    array_of_changed_slots: Vec::new(),
                    carried_item: OptionalItemStackHash(None),
                },
                &server,
            );
            assert_eq!(lock(&events.calls).as_slice(), expected);
            lock(&events.calls).clear();
            click(token, sequence);
            assert_eq!(lock(&events.calls).as_slice(), expected);
            lock(&events.calls).clear();
            events.cancel_at.store(0, Ordering::Relaxed);
            click(token, sequence);
            assert!(lock(&events.calls).is_empty());
            assert!(lock(&cursor).are_equal(&held));
        }

        simulated.disconnect().await?;
        lock(&VIEWS).remove(&id);
        drop(simulated);
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    async fn companion_status_requires_the_open_presentation()
    -> Result<(), Box<dyn std::error::Error>> {
        use super::super::{Player, presentation};
        use super::{ManagedScreen, Rule, VIEWS, view};
        use moddedmc_api::{abi, native_screen::Role};
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::data::VanillaData;
        use pumpkin_util::{GameMode, math::vector3::Vector3};

        let root = std::env::temp_dir().join(format!("mmc-screen-{}", uuid::Uuid::new_v4()));
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        let spawn = |name: &'static str| {
            server.spawn_simulated_player_with_persistence(
                &world,
                name,
                Vector3::new(0.0, 64.0, 0.0),
                GameMode::Survival,
                true,
            )
        };
        let first = spawn("StatusFirst").await?;
        let second = spawn("StatusSecond").await?;
        let id = (world.uuid, 1, 1);
        let shared = view(id);
        *lock(&shared) = Some(State {
            stacks: vec![ItemStack::EMPTY.clone(); 9],
            access: vec![
                SlotAccess {
                    take: false,
                    insert: false
                };
                9
            ],
            policies: vec![0; 9],
            controls: 1 << 1,
            wide: None,
        });
        let raw = |player: &Player| abi::PlayerRef(std::ptr::from_ref(player).cast());
        let slot = abi::NativeScreenSlot {
            index: 1,
            role: Role::Control as u8,
            x: 8,
            y: 20,
        };
        let layout = abi::NativeScreenLayout {
            width: 176,
            height: 182,
            inventory: [8, 100, 160],
            slots: &raw const slot,
            count: 1,
        };
        let ready = abi::NativeScreenState {
            text: abi::Str::new(b"Ready"),
            progress: -1,
            disabled_controls: 0,
        };
        let open = |player: &Player| {
            let accepts: Arc<Rule> = Arc::new(|_, _| true);
            let screen = ManagedScreen::new(
                1,
                player,
                shared.clone(),
                Arc::new(|_| true),
                vec![(1, Arc::new(|_, _| {}))],
                &accepts,
                Arc::new(|_| 0),
                &[0; 9],
                Arc::new(|_, _, _, _| true),
                Arc::new(|_, _| true),
                None,
            )
            .unwrap();
            let handler = Arc::new(Mutex::new(screen));
            *lock(&player.current_screen_handler) = handler.clone();
            // SAFETY: the live player, layout, slot and status are borrowed for this call.
            let token = unsafe {
                (presentation::TABLE.show)(
                    raw(player),
                    id.1,
                    id.2,
                    &raw const layout,
                    &raw const ready,
                )
            };
            assert_ne!(token, 0);
            (handler, token)
        };
        let update = |player: &Player, token, status: &abi::NativeScreenState| {
            // SAFETY: the live player and status are borrowed for this call.
            unsafe { (presentation::TABLE.update)(raw(player), id.1, id.2, token, status) }
        };
        let busy = abi::NativeScreenState {
            text: abi::Str::new(b"Busy"),
            progress: 40,
            disabled_controls: 1 << 1,
        };
        let (_, old) = open(first.player());
        let (other_view, other) = open(second.player());
        first.player().close_handled_screen();
        assert!(!update(first.player(), old, &busy));
        let (current_view, current) = open(first.player());
        assert_ne!(old, current);
        assert_ne!(other, current);

        assert!(!update(first.player(), old, &busy));
        assert!(!update(first.player(), other, &busy));
        assert!(!update(second.player(), current, &busy));
        let assert_status = |view: &Mutex<ManagedScreen>, text, progress, disabled| {
            let view = lock(view);
            let presentation = view.presentation.as_ref().unwrap();
            assert_eq!(presentation.status(), (text, progress, disabled));
            assert_eq!(presentation.permits_control(1, true), disabled == 0);
        };
        assert_status(&current_view, "Ready", -1, 0);
        assert!(update(first.player(), current, &busy));
        assert!(!update(first.player(), old, &ready));
        assert_status(&current_view, "Busy", 40, 1 << 1);
        assert_status(&other_view, "Ready", -1, 0);

        first.disconnect().await?;
        second.disconnect().await?;
        lock(&VIEWS).remove(&id);
        drop(first);
        drop(second);
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn logical_slot_downgrade_is_rejected_before_persistence() {
        use pumpkin_data::item::Item;
        let stack = WideStack::new(&ItemStack::new(1, &Item::DIAMOND), 1024);
        assert!(stack.is_some());
        let Some(stack) = stack else { return };
        let encoded = encode_wide(&[stack]);
        assert!(encoded.is_some());
        let Some(encoded) = encoded else { return };
        let descriptors = encoded
            .iter()
            .map(|bytes| bytes.as_deref().map_or(Str::EMPTY, Str::new))
            .collect::<Vec<_>>();
        assert!(decode_wide_with(&descriptors, &[1024], None).is_some());
        assert!(decode_wide_with(&descriptors, &[1023], None).is_none());
        assert!(decode_wide_with(&descriptors, &[0], None).is_none());
    }

    #[test]
    fn recover_saved_stack_without_raising_capacity() -> Result<(), &'static str> {
        use pumpkin_data::item::Item;

        let access = SlotAccess {
            take: true,
            insert: true,
        };
        let closed = SlotAccess {
            take: false,
            insert: false,
        };
        let saved = WideStack::new(&ItemStack::new(1, &Item::DIAMOND), 96).ok_or("saved stack")?;
        let encoded = encode_wide(&[saved]).ok_or("encode saved stack")?;
        let descriptors = encoded
            .iter()
            .map(|bytes| bytes.as_deref().map_or(Str::EMPTY, Str::new))
            .collect::<Vec<_>>();
        assert!(decode_wide_with(&descriptors, &[64], None).is_none());
        assert!(decode_wide_recovery(&descriptors, &[64], None, &[closed]).is_none());
        let mut wide = decode_wide_recovery(&descriptors, &[64], None, &[access])
            .ok_or("recovery admits saved excess")?;
        assert_eq!(wide.slots[0].count(), 96);
        let mut extra = ItemStack::new(1, &Item::DIAMOND);
        assert_eq!(wide.slots[0].insert(&mut extra, 1, 64), 0);
        assert_eq!(extra.item_count, 1);
        assert_eq!(wide.slots[0].take(32).item_count, 32);
        assert_eq!(wide.slots[0].count(), 64);
        assert_eq!(wide.slots[0].take(1).item_count, 1);
        assert_eq!(wide.slots[0].insert(&mut extra, 1, 64), 1);
        assert_eq!(wide.slots[0].count(), 64);
        Ok(())
    }

    fn recovery_state(
        item: &'static pumpkin_data::item::Item,
        count: u32,
    ) -> Result<WideState, &'static str> {
        let mut slots = vec![WideStack::empty(); 9];
        slots[0] = WideStack::new(&ItemStack::new(1, item), count).ok_or("fixture stack")?;
        Ok(WideState {
            slots,
            limits: vec![64; 9],
            capacity: None,
        })
    }

    fn recovery_view(before: &WideState, access: SlotAccess) -> View {
        Arc::new(Mutex::new(Some(State {
            stacks: before.project(),
            access: vec![access; 9],
            policies: vec![0; 9],
            controls: 0,
            wide: Some(before.clone()),
        })))
    }

    fn recovery_count(view: &View, slot: usize) -> Option<u32> {
        Some(lock(view).as_ref()?.wide.as_ref()?.slots.get(slot)?.count())
    }

    #[test]
    fn recovery_mutation_requires_exact_preimage_and_conservative_over_limit_replacement()
    -> Result<(), &'static str> {
        use pumpkin_data::item::Item;

        let access = SlotAccess {
            take: true,
            insert: true,
        };
        let before = recovery_state(&Item::DIAMOND, 96)?;
        let view = recovery_view(&before, access);
        let mutate = |view: &View, next: WideState, before: &WideState, persist| {
            let mut called = false;
            let accepted = apply_mutation_with_before(
                view,
                next.project(),
                vec![access; 9],
                vec![0; 9],
                Some(next),
                Recovery::Before(&before.slots),
                || {
                    called = true;
                    persist
                },
            );
            (accepted, called)
        };
        assert_eq!(
            mutate(&view, recovery_state(&Item::DIAMOND, 97)?, &before, true),
            (false, false)
        );
        assert_eq!(
            mutate(&view, recovery_state(&Item::GOLD_INGOT, 95)?, &before, true),
            (false, false)
        );
        assert_eq!(
            mutate(
                &view,
                recovery_state(&Item::DIAMOND, 95)?,
                &recovery_state(&Item::DIAMOND, 100)?,
                true
            ),
            (false, false)
        );
        assert_eq!(
            mutate(&view, recovery_state(&Item::DIAMOND, 95)?, &before, false),
            (false, true)
        );
        assert_eq!(recovery_count(&view, 0), Some(96));
        assert_eq!(
            mutate(&view, recovery_state(&Item::DIAMOND, 95)?, &before, true),
            (true, true)
        );
        assert_eq!(recovery_count(&view, 0), Some(95));
        let closed: View = Arc::new(Mutex::new(None));
        assert_eq!(
            mutate(&closed, recovery_state(&Item::DIAMOND, 95)?, &before, true),
            (true, true)
        );
        assert_eq!(
            mutate(&closed, recovery_state(&Item::DIAMOND, 97)?, &before, true),
            (false, false)
        );
        assert_eq!(
            mutate(
                &closed,
                recovery_state(&Item::GOLD_INGOT, 95)?,
                &before,
                true
            ),
            (false, false)
        );
        assert!(lock(&closed).is_none());
        Ok(())
    }

    #[test]
    fn recovery_refresh_preserves_saved_excess_and_updates_other_slots() -> Result<(), &'static str>
    {
        use pumpkin_data::item::Item;

        let access = SlotAccess {
            take: true,
            insert: true,
        };
        let before = recovery_state(&Item::DIAMOND, 95)?;
        let view = recovery_view(&before, access);
        let closed: View = Arc::new(Mutex::new(None));
        let refresh = |view: &View, next: WideState, unchanged| {
            apply_mutation_with_before(
                view,
                next.project(),
                vec![access; 9],
                vec![0; 9],
                Some(next),
                Recovery::Refresh,
                || unchanged,
            )
        };
        assert!(!refresh(&view, recovery_state(&Item::DIAMOND, 96)?, true));
        assert!(!refresh(
            &view,
            recovery_state(&Item::GOLD_INGOT, 94)?,
            true
        ));
        assert!(!refresh(&view, recovery_state(&Item::DIAMOND, 94)?, false));
        let mut updated = recovery_state(&Item::DIAMOND, 95)?;
        updated.slots[1] =
            WideStack::new(&ItemStack::new(1, &Item::GOLD_INGOT), 2).ok_or("second slot")?;
        assert!(refresh(&view, updated, true));
        assert_eq!(recovery_count(&view, 0), Some(95));
        assert_eq!(recovery_count(&view, 1), Some(2));
        assert!(refresh(&closed, recovery_state(&Item::DIAMOND, 95)?, true));
        Ok(())
    }

    #[test]
    fn external_wide_write_preserves_candidate_capacity() -> Result<(), &'static str> {
        use super::CapacityRule;
        use pumpkin_data::item::Item;

        let access = SlotAccess {
            take: true,
            insert: true,
        };
        let policy: Arc<CapacityRule> = Arc::new(|_, stack| {
            if stack.item.id == Item::DIAMOND.id {
                128
            } else {
                0
            }
        });
        let empty = vec![ItemStack::EMPTY.clone(); 9];
        let limits = vec![64; 9];
        let view: View = Arc::new(Mutex::new(Some(State {
            stacks: empty.clone(),
            access: vec![access; 9],
            policies: vec![0; 9],
            controls: 0,
            wide: Some(WideState {
                slots: vec![WideStack::empty(); 9],
                limits: limits.clone(),
                capacity: Some(Arc::clone(&policy)),
            }),
        })));
        let mutation = |item: &'static Item| {
            let mut slots = vec![WideStack::empty(); 9];
            slots[0] = WideStack::new(&ItemStack::new(1, item), 128)?;
            Some(WideState {
                slots,
                limits: limits.clone(),
                capacity: None,
            })
        };
        let invalid = mutation(&Item::GOLD_INGOT).ok_or("build gold test stack")?;
        let mut persisted_invalid = false;
        assert!(!apply_mutation(
            &view,
            empty,
            vec![access; 9],
            vec![0; 9],
            Some(invalid),
            || {
                persisted_invalid = true;
                false
            }
        ));
        assert!(!persisted_invalid);
        let diamonds = mutation(&Item::DIAMOND).ok_or("build diamond test stack")?;
        assert!(apply_mutation(
            &view,
            diamonds.project(),
            vec![access; 9],
            vec![0; 9],
            Some(diamonds),
            || true
        ));
        assert!(
            lock(&view)
                .as_ref()
                .and_then(|state| state.wide.as_ref())
                .and_then(|wide| wide.capacity.as_ref())
                .is_some_and(|retained| Arc::ptr_eq(retained, &policy))
        );
        Ok(())
    }

    #[test]
    fn external_write_updates_both_slots_and_permissions_only_on_success() {
        let closed = SlotAccess {
            take: false,
            insert: false,
        };
        let open = SlotAccess {
            take: true,
            insert: true,
        };
        let view: View = Arc::new(Mutex::new(Some(State {
            stacks: vec![ItemStack::EMPTY.clone(); 9],
            access: vec![closed; 9],
            policies: vec![0; 9],
            controls: 1 << 8,
            wide: None,
        })));
        let witness = Arc::clone(&view);
        let mut permissions = vec![open; 9];
        permissions[8] = closed;
        let slots = vec![ItemStack::EMPTY.clone(); 9];
        assert!(!apply_mutation(
            &view,
            slots.clone(),
            permissions.clone(),
            vec![0; 9],
            None,
            || false
        ));
        assert!(
            lock(&witness)
                .as_ref()
                .is_some_and(|state| state.access[0] == closed)
        );
        assert!(!apply_mutation(
            &view,
            slots.clone(),
            vec![open; 9],
            vec![0; 9],
            None,
            || { false }
        ));
        assert!(apply_mutation(
            &view,
            slots,
            permissions,
            vec![0; 9],
            None,
            || true
        ));
        assert!(
            lock(&witness)
                .as_ref()
                .is_some_and(|state| state.access[0] == open && state.access[8] == closed)
        );
        let empty: View = Arc::new(Mutex::new(None));
        assert!(apply_mutation(
            &empty,
            vec![ItemStack::EMPTY.clone(); 9],
            vec![closed; 9],
            vec![0; 9],
            None,
            || true
        ));
        assert!(lock(&empty).is_none());
    }
}

//! A transactional chest handler for externally mutable inventories. The trial player
//! and cursor commit follow Pumpkin's `native_menu` implementation; the vanilla click
//! machinery itself is shared via `ScreenHandler`.
use std::{
    any::Any,
    sync::{
        Arc, Mutex, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use moddedmc_api::abi::{self, MENU_INFINITE_ADMIN, MENU_ROUTE_PLAYER_FALLBACK};
use pumpkin_data::{
    data_component::DataComponent,
    data_component_impl::{BundleContentsImpl, CustomDataImpl},
    item_stack::ItemStack,
    screen::WindowType,
};
use pumpkin_inventory::{
    SimpleInventory,
    entity_equipment::EntityEquipment,
    inventory::Inventory,
    native_menu::{
        GhostAction, GhostClick, GhostClickKind, MenuTransfer, PlayerSnapshot, SlotAccess,
        ValidateMenu,
    },
    player::player_inventory::PlayerInventory,
    screen_handler::{
        InventoryPlayer, MenuAction, PlayerReturnBefore, PlayerReturnClick,
        PlayerReturnCommitFence, ScreenHandler, ScreenHandlerBehaviour, SlotClickEffect,
        SlotClickEffects,
    },
    slot::{NormalSlot, Slot},
    wide_stack::WideStack,
};
use pumpkin_protocol::java::server::play::SlotActionType;

use crate::inventory_menu::{
    cooking_awards::{self, Award},
    presentation::{Layout, Presentation, Search, Status},
};
use crate::lock;

mod recipe_book;
mod wide;

#[derive(Clone)]
pub(super) struct WideState {
    pub slots: Vec<WideStack>,
    pub limits: Vec<u32>,
    pub capacity: Option<Arc<CapacityRule>>,
}

pub(super) type CapacityRule = dyn Fn(usize, &ItemStack) -> u32 + Send + Sync;

impl WideState {
    pub fn limit(&self, slot: usize, item: &ItemStack) -> u32 {
        self.capacity
            .as_ref()
            .map_or(self.limits[slot], |f| f(slot, item))
    }
    pub fn project(&self) -> Vec<ItemStack> {
        self.slots.iter().map(WideStack::project).collect()
    }

    fn same(&self, other: &Self) -> bool {
        self.limits == other.limits
            && match (&self.capacity, &other.capacity) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
            && self.slots.len() == other.slots.len()
            && self.slots.iter().zip(&other.slots).all(|(a, b)| a.same(b))
    }
}

pub(super) struct State {
    pub stacks: Vec<ItemStack>,
    pub access: Vec<SlotAccess>,
    pub policies: Vec<u8>,
    pub controls: u64,
    pub return_slots: u64,
    pub drop_inputs: bool,
    pub wide: Option<WideState>,
}
fn read_only_slots(state: &State, slots: u64) -> bool {
    let mask = state
        .access
        .iter()
        .enumerate()
        .filter(|(_, access)| !access.take && !access.insert)
        .fold(0u64, |mask, (index, _)| mask | (1u64 << index));
    slots & !mask == 0
}

pub(super) type View = Arc<Mutex<Option<State>>>;
pub(super) type Rule = dyn Fn(u8, &ItemStack) -> bool + Send + Sync;
pub(super) type Route = dyn Fn(&ItemStack) -> u64 + Send + Sync;

struct MenuSlot {
    slot: NormalSlot,
    index: u8,
    access: Arc<Mutex<Vec<SlotAccess>>>,
    policies: Arc<Mutex<Vec<u8>>>,
    seeded: Arc<Mutex<Vec<bool>>>,
    admin: Arc<AtomicBool>,
    results: Arc<AtomicU64>,
    accepts: Arc<Rule>,
    limit: u8,
}

impl Slot for MenuSlot {
    fn get_inventory(&self) -> Arc<dyn Inventory> {
        self.slot.get_inventory()
    }
    fn get_index(&self) -> usize {
        self.slot.get_index()
    }
    fn set_id(&self, id: usize) {
        self.slot.set_id(id);
    }
    fn mark_dirty(&self) {
        self.slot.mark_dirty();
    }
    fn can_insert(&self, stack: &ItemStack) -> bool {
        let index = usize::from(self.index);
        let policy = lock(&self.policies)[index];
        lock(&self.access)[index].insert
            && self.results.load(Ordering::Relaxed) & (1 << index) == 0
            && (policy == 0
                || (!lock(&self.seeded)[index]
                    && (policy != MENU_INFINITE_ADMIN || self.admin.load(Ordering::Relaxed))))
            && (self.accepts)(self.index, stack)
    }
    fn get_max_item_count(&self) -> u8 {
        let native = self.slot.get_max_item_count();
        if self.limit == 0 {
            native
        } else {
            native.min(self.limit)
        }
    }
    fn can_take_items(&self, _: &dyn InventoryPlayer) -> bool {
        lock(&self.access)[usize::from(self.index)].take
    }
    fn allow_modification(&self, _: &dyn InventoryPlayer) -> bool {
        let access = lock(&self.access)[usize::from(self.index)];
        (access.take || access.insert)
            && self.results.load(Ordering::Relaxed) & (1 << self.index) == 0
    }
}

struct TrialScreen {
    behaviour: ScreenHandlerBehaviour,
    count: usize,
    route: Arc<Route>,
    route_mask: u64,
    wide_drag: Option<(i32, ItemStack)>,
}

impl TrialScreen {
    fn insert_routed(&self, stack: &mut ItemStack, mask: u64) -> bool {
        let mut moved = false;
        if stack.is_stackable() {
            for (index, slot) in self.behaviour.slots[..self.count].iter().enumerate() {
                if stack.is_empty() {
                    break;
                }
                if mask & (1 << index) == 0 || !slot.can_insert(stack) {
                    continue;
                }
                let mut target = slot.get_stack();
                if target.is_empty() || !target.are_items_and_components_equal(stack) {
                    continue;
                }
                let amount = stack.item_count.min(
                    slot.get_max_item_count_for_stack(&target)
                        .saturating_sub(target.item_count),
                );
                if amount != 0 {
                    target.increment(amount);
                    stack.decrement(amount);
                    slot.set_stack(target);
                    moved = true;
                }
            }
        }
        if !stack.is_empty() {
            for (index, slot) in self.behaviour.slots[..self.count].iter().enumerate() {
                if mask & (1 << index) != 0 && slot.get_stack().is_empty() && slot.can_insert(stack)
                {
                    let amount = slot
                        .get_max_item_count_for_stack(stack)
                        .min(stack.item_count);
                    if amount != 0 {
                        slot.set_stack(stack.split(amount));
                        slot.mark_dirty();
                        moved = true;
                        break;
                    }
                }
            }
        }
        moved
    }
}

impl ScreenHandler for TrialScreen {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn get_behaviour(&self) -> &ScreenHandlerBehaviour {
        &self.behaviour
    }
    fn get_behaviour_mut(&mut self) -> &mut ScreenHandlerBehaviour {
        &mut self.behaviour
    }
    fn quick_move(&mut self, player: &dyn InventoryPlayer, slot: i32) -> ItemStack {
        let Ok(index) = usize::try_from(slot) else {
            return ItemStack::EMPTY.clone();
        };
        let Some(source) = self.behaviour.slots.get(index).cloned() else {
            return ItemStack::EMPTY.clone();
        };
        let mut stack = source.get_stack();
        if stack.is_empty() || !source.can_take_items(player) {
            return ItemStack::EMPTY.clone();
        }
        let original = stack.clone();
        let Ok(count) = i32::try_from(self.count) else {
            return ItemStack::EMPTY.clone();
        };
        let moved = if index < self.count {
            self.insert_item(&mut stack, count, count + 36, true)
        } else {
            let mask = (self.route)(&stack) & self.route_mask;
            self.insert_routed(&mut stack, mask)
                || (mask & MENU_ROUTE_PLAYER_FALLBACK != 0
                    && if slot < count + 27 {
                        self.insert_item(&mut stack, count + 27, count + 36, false)
                    } else {
                        self.insert_item(&mut stack, count, count + 27, false)
                    })
        };
        if !moved {
            return ItemStack::EMPTY.clone();
        }
        source.set_stack(if stack.is_empty() {
            ItemStack::EMPTY.clone()
        } else {
            stack
        });
        original
    }
}

fn same_stack(left: &ItemStack, right: &ItemStack) -> bool {
    (left.is_empty() && right.is_empty())
        || (left.item_count == right.item_count && left.are_items_and_components_equal(right))
}

fn same_stacks(left: &[ItemStack], right: &[ItemStack]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| same_stack(left, right))
}

fn toggle_bundle_selection(stack: &mut ItemStack, index: i32) {
    // A mutable lookup alone would copy the default empty contents into
    // the component patch and invalidate the exact slot preimage.
    let Some(bundle) = stack.get_data_component::<BundleContentsImpl>() else {
        return;
    };
    if bundle.selected_item == BundleContentsImpl::NO_SELECTED_ITEM_INDEX
        && bundle.index_is_outside_allowed_bounds(index)
    {
        return;
    }
    if let Some(bundle) = stack.get_data_component_mut::<BundleContentsImpl>() {
        bundle.toggle_selected_item(index);
    }
}

/// A native-sized display stack stands in for an unlimited saved seed.
fn projected_seed(stack: &ItemStack, policy: u8) -> ItemStack {
    let mut projected = if policy == 0 || stack.is_empty() {
        stack.clone()
    } else {
        stack.copy_with_count(stack.get_max_stack_size())
    };
    toggle_bundle_selection(&mut projected, BundleContentsImpl::NO_SELECTED_ITEM_INDEX);
    projected
}

fn projected_slot_matches(seed: &ItemStack, policy: u8, actual: &ItemStack) -> bool {
    if policy == 0 || seed.is_empty() {
        same_stack(seed, actual)
    } else {
        actual.item_count == seed.get_max_stack_size()
            && seed.are_items_and_components_equal(actual)
    }
}

fn projected_matches(state: &State, stacks: &[ItemStack]) -> bool {
    state.stacks.len() == stacks.len()
        && state
            .stacks
            .iter()
            .zip(&state.policies)
            .zip(stacks)
            .all(|((seed, policy), actual)| projected_slot_matches(seed, *policy, actual))
}

/// The companion's reserved screen-state compound is presentation only. Both
/// stacks must already be markers, and every other component, identity and
/// count must still match; never ignore a change to a real inventory stack.
fn same_screen_marker(seed: &ItemStack, actual: &ItemStack) -> bool {
    const KEY: &str = "moddedmc:screen_state";
    if seed.is_empty() || actual.is_empty() || seed.item_count != actual.item_count {
        return false;
    }
    let mut seed = seed.clone();
    let mut actual = actual.clone();
    for stack in [&mut seed, &mut actual] {
        let Some(data) = stack.get_data_component_mut::<CustomDataImpl>() else {
            return false;
        };
        if data.data.get_compound(KEY).is_none() {
            return false;
        }
        data.data.child_tags.remove(KEY);
    }
    same_stack(&seed, &actual)
}

fn only_screen_state_changed(state: &State, stacks: &[ItemStack]) -> bool {
    state.wide.is_none()
        && state.stacks.len() == stacks.len()
        && state
            .stacks
            .iter()
            .zip(stacks)
            .enumerate()
            .all(|(i, (seed, actual))| {
                let access = state.access[i];
                let policy = state.policies[i];
                projected_slot_matches(seed, policy, actual)
                    || (policy == 0
                        && !access.take
                        && !access.insert
                        && state.controls & (1 << i) == 0
                        && same_screen_marker(seed, actual))
            })
}

/// Only explicit item-name labels in inaccessible, non-action slots may
/// have changed. No other component, identity, count, or inventory state is ignored.
fn only_locked_item_names_changed(state: &State, stacks: &[ItemStack], forbidden: u64) -> bool {
    if state.wide.is_some()
        || stacks.len() > 54
        || state.stacks.len() != stacks.len()
        || state.access.len() != stacks.len()
        || state.policies.len() != stacks.len()
        || state.policies.iter().any(|&policy| policy != 0)
    {
        return false;
    }
    let mut changed = false;
    let exact = state
        .stacks
        .iter()
        .zip(stacks)
        .enumerate()
        .all(|(i, (seed, actual))| {
            if same_stack(seed, actual) {
                return true;
            }
            changed = true;
            let access = state.access[i];
            if access.take
                || access.insert
                || (state.controls | state.return_slots | forbidden) & (1 << i) != 0
                || seed.is_empty()
                || actual.is_empty()
            {
                return false;
            }
            let mut seed = seed.clone();
            let mut actual = actual.clone();
            for stack in [&mut seed, &mut actual] {
                if !stack
                    .patch
                    .iter()
                    .any(|(id, value)| *id == DataComponent::ItemName && value.is_some())
                {
                    return false;
                }
                stack.patch.retain(|(id, _)| *id != DataComponent::ItemName);
            }
            same_stack(&seed, &actual)
        });
    changed && exact
}

/// A refreshed locked label may never authorize any other inventory effect.
fn exact_player_return(
    before: &PlayerSnapshot,
    after: &PlayerSnapshot,
    slot: usize,
    old_cursor: &ItemStack,
    new_cursor: &ItemStack,
) -> bool {
    let equipment = &before.equipment().equipment;
    let after_equipment = &after.equipment().equipment;
    slot < PlayerInventory::MAIN_SIZE
        && !old_cursor.is_empty()
        && new_cursor.is_empty()
        && before.main()[slot].is_empty()
        && same_stack(&after.main()[slot], old_cursor)
        && before.selected() == after.selected()
        && equipment.len() == after_equipment.len()
        && equipment.iter().all(|(slot, stack)| {
            after_equipment
                .get(slot)
                .is_some_and(|other| same_stack(stack, other))
        })
        && before
            .main()
            .iter()
            .zip(after.main())
            .enumerate()
            .all(|(i, (old, new))| i == slot || same_stack(old, new))
}

/// Only extraction may change an occupied infinite slot. Restore its exact
/// original seed after the trial so the persisted bag never gains fake items.
fn restore_seeds(state: &State, proposed: &mut [ItemStack], admin: bool) -> bool {
    for ((seed, policy), trial) in state.stacks.iter().zip(&state.policies).zip(proposed) {
        if *policy == 0 {
            continue;
        }
        if seed.is_empty() {
            if !trial.is_empty() && *policy == MENU_INFINITE_ADMIN && !admin {
                return false;
            }
        } else {
            if !trial.is_empty()
                && (!seed.are_items_and_components_equal(trial)
                    || trial.item_count > seed.get_max_stack_size())
            {
                return false;
            }
            trial.clone_from(seed);
        }
    }
    true
}

struct Catalogue {
    samples: u64,
    quick_move_inputs: u64,
    player_quick_move: bool,
    callback: Arc<GhostAction>,
}

pub(in crate::inventory_menu) struct ManagedScreen {
    inner: TrialScreen,
    view: View,
    access: Arc<Mutex<Vec<SlotAccess>>>,
    policies: Arc<Mutex<Vec<u8>>>,
    seeded: Arc<Mutex<Vec<bool>>>,
    admin: Arc<AtomicBool>,
    player_inventory: Arc<PlayerInventory>,
    trial_inventory: Arc<SimpleInventory>,
    trial_player: Arc<PlayerInventory>,
    validity: Arc<ValidateMenu>,
    actions: Vec<(usize, super::super::ControlAction)>,
    cursor_actions: u64,
    result_actions: u64,
    hotbar_actions: u64,
    offhand_actions: u64,
    cursor_debit_mask: u64,
    paid_control_mask: u64,
    pub(in crate::inventory_menu) hotbar_debit: Option<super::super::hotbar_debit::Capture>,
    catalogue: Option<Catalogue>,
    pending_action: Option<MenuAction>,
    retired_for_player_return: bool,
    results: Arc<AtomicU64>,
    pub(in crate::inventory_menu) presentation: Option<Presentation>,
    pub(in crate::inventory_menu) search: Option<Search>,
    pub(in crate::inventory_menu) transfer:
        Option<crate::inventory_menu::presentation::transfer::Binding>,
    pub(in crate::inventory_menu) recipe_book: Option<crate::inventory_menu::recipe_book::Book>,
    pub(in crate::inventory_menu) context: Arc<[u8]>,
    pub(super) route_filter: Option<super::abi::InventoryMenuRouteFilter>,
    persist: Arc<PersistManaged>,
    seen_wide: Mutex<Option<WideState>>,
    send_counts: Arc<SendCounts>,
    last_counts: Option<Vec<u32>>,
    conversion: Option<Arc<ConversionRule>>,
}

type SendCounts = dyn Fn(u8, &[u32]) -> bool + Send + Sync;
pub(super) type ConversionRule =
    dyn Fn(usize, &ItemStack, &ItemStack) -> Option<ItemStack> + Send + Sync;

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Edit { converted: Option<usize> },
    Return { slot: usize, ground: bool },
}

pub(super) type PersistManaged = dyn Fn(
        &dyn InventoryPlayer,
        &MenuTransfer<'_>,
        Option<(&[WideStack], &[WideStack])>,
        Operation,
        &mut Option<Award>,
    ) -> bool
    + Send
    + Sync;

impl ManagedScreen {
    pub(in crate::inventory_menu) fn install_presentation(
        &mut self,
        layout: &Layout,
        status: Status,
    ) -> Option<&Presentation> {
        if self.presentation.is_some() || self.catalogue.is_some() || self.search.is_some() {
            return None;
        }
        let state = lock(&self.view);
        let state = state.as_ref()?;
        let presentation = Presentation::new(layout, status, &state.access, state.controls)?;
        self.results.store(presentation.result, Ordering::Relaxed);
        Some(self.presentation.insert(presentation))
    }

    pub(in crate::inventory_menu) fn claim_presentation_input(
        &mut self,
        player: &dyn InventoryPlayer,
        token: u64,
        sequence: u32,
        slot: u8,
    ) -> bool {
        !player.is_spectator()
            && self.can_use(player)
            && self
                .presentation
                .as_mut()
                .is_some_and(|presentation| presentation.claim_input(token, sequence, slot))
            && self
                .control_action(usize::from(slot), false, false)
                .is_some()
    }

    pub(in crate::inventory_menu) fn presentation_action(
        &self,
        player: &dyn InventoryPlayer,
        slot: u8,
    ) -> Option<MenuAction> {
        if player.is_spectator() || !self.can_use(player) {
            return None;
        }
        self.control_action(usize::from(slot), false, false)
    }

    fn control_action(
        &self,
        index: usize,
        quick_move: bool,
        actual_pickup: bool,
    ) -> Option<MenuAction> {
        let (_, callback) = self.actions.iter().find(|(slot, _)| *slot == index)?;
        let empty = lock(&self.inner.behaviour.cursor_stack).is_empty();
        let result = self.result_actions & (1 << index) != 0;
        let allowed = result
            || !quick_move
                && self.presentation.as_ref().map_or_else(
                    || empty || self.cursor_actions & (1 << index) != 0,
                    |presentation| presentation.permits_control(index, empty),
                );
        allowed.then(|| {
            let callback = Arc::clone(callback);
            // This per-screen state is not shared even when a new viewer opens the same backing store.
            let marker = result.then(|| Arc::clone(&self.results));
            let primary_result_cursor =
                (actual_pickup && result).then(|| lock(&self.inner.behaviour.cursor_stack).clone());
            let cursor_offer = (actual_pickup && self.allows_cursor_debit(index))
                .then(|| lock(&self.inner.behaviour.cursor_stack).clone())
                .filter(|stack| !stack.is_empty());
            let paid_view = (actual_pickup && self.is_paid_control(index, &self.results))
                .then(|| Arc::clone(&self.results));
            let action: MenuAction = Arc::new(move |player| {
                callback(
                    player,
                    super::super::ControlPress::Click {
                        quick_move,
                        result: marker.as_deref(),
                        cursor_offer: cursor_offer.clone(),
                        primary_result_cursor: primary_result_cursor.clone(),
                        paid_view: paid_view.clone(),
                    },
                );
            });
            action
        })
    }

    pub(in crate::inventory_menu) fn allow_paid_controls(&mut self, mask: u64) -> bool {
        if mask == 0
            || mask
                & (self.result_actions
                    | self.hotbar_actions
                    | self.offhand_actions
                    | self.cursor_debit_mask)
                != 0
            || !self.has_controls(mask)
            || !lock(&self.view)
                .as_ref()
                .is_some_and(|state| state.controls & mask == mask && read_only_slots(state, mask))
        {
            return false;
        }
        self.paid_control_mask |= mask;
        true
    }

    pub(in crate::inventory_menu) fn is_paid_control(
        &self,
        index: usize,
        marker: &AtomicU64,
    ) -> bool {
        if !std::ptr::eq(self.results.as_ref(), marker) || index >= u64::BITS as usize {
            return false;
        }
        let mask = 1 << index;
        self.paid_control_mask & mask != 0
            && (self.result_actions
                | self.hotbar_actions
                | self.offhand_actions
                | self.cursor_debit_mask)
                & mask
                == 0
            && lock(&self.inner.behaviour.cursor_stack).is_empty()
            && lock(&self.view)
                .as_ref()
                .is_some_and(|state| state.controls & mask == mask && read_only_slots(state, mask))
    }

    pub(in crate::inventory_menu) fn allows_swap_control(&self, index: usize, slot: u8) -> bool {
        let Some(mask) = 1u64.checked_shl(u32::try_from(index).unwrap_or(u32::MAX)) else {
            return false;
        };
        let active = if slot == abi::MENU_SWAP_OFFHAND {
            self.offhand_actions
        } else {
            self.hotbar_actions
        };
        active & mask != 0
            && lock(&self.inner.behaviour.cursor_stack).is_empty()
            && lock(&self.view)
                .as_ref()
                .is_some_and(|state| read_only_slots(state, mask))
    }

    fn control_hotbar_action(&self, index: usize, button: i32) -> Option<MenuAction> {
        let button = u8::try_from(button)
            .ok()
            .filter(|&slot| slot < 9 || slot == abi::MENU_SWAP_OFFHAND)?;
        if !self.allows_swap_control(index, button) {
            return None;
        }
        let (_, callback) = self.actions.iter().find(|(slot, _)| *slot == index)?;
        let callback = Arc::clone(callback);
        Some(Arc::new(move |player| {
            callback(player, super::super::ControlPress::Hotbar(button));
        }))
    }

    pub(super) fn is_view_of(&self, view: &View) -> bool {
        Arc::ptr_eq(&self.view, view)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        sync_id: u8,
        player: &dyn InventoryPlayer,
        view: View,
        validity: Arc<ValidateMenu>,
        actions: Vec<(usize, super::super::ControlAction)>,
        accepts: &Arc<Rule>,
        route: Arc<Route>,
        limits: &[u8],
        persist: Arc<PersistManaged>,
        send_counts: Arc<SendCounts>,
        conversion: Option<Arc<ConversionRule>>,
    ) -> Option<Self> {
        let count = lock(&view).as_ref()?.stacks.len();
        let window = match count / 9 {
            1 => WindowType::Generic9x1,
            2 => WindowType::Generic9x2,
            3 => WindowType::Generic9x3,
            4 => WindowType::Generic9x4,
            5 => WindowType::Generic9x5,
            6 => WindowType::Generic9x6,
            _ => return None,
        };
        let player_inventory = player.get_inventory();
        let trial_inventory = Arc::new(SimpleInventory::new(count));
        let trial_player = Arc::new(PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::clone(&player_inventory.equipment_slots),
        ));
        let access = Arc::new(Mutex::new(lock(&view).as_ref()?.access.clone()));
        let policies = Arc::new(Mutex::new(lock(&view).as_ref()?.policies.clone()));
        let seeded = Arc::new(Mutex::new(vec![false; count]));
        let admin = Arc::new(AtomicBool::new(false));
        let results = Arc::new(AtomicU64::new(0));
        let mut inner = TrialScreen {
            behaviour: ScreenHandlerBehaviour::new(sync_id, Some(window)),
            count,
            route,
            route_mask: u64::MAX,
            wide_drag: None,
        };
        inner.behaviour.container_slots = count;
        for index in 0..count {
            inner.add_slot(Arc::new(MenuSlot {
                slot: NormalSlot::new(trial_inventory.clone(), index),
                index: u8::try_from(index).ok()?,
                access: Arc::clone(&access),
                policies: Arc::clone(&policies),
                seeded: Arc::clone(&seeded),
                admin: Arc::clone(&admin),
                results: Arc::clone(&results),
                accepts: Arc::clone(accepts),
                limit: *limits.get(index)?,
            }));
        }
        let player_slots: Arc<dyn Inventory> = trial_player.clone();
        inner.add_player_slots(&player_slots);
        let menu = Self {
            inner,
            view,
            access,
            policies,
            seeded,
            admin,
            player_inventory,
            trial_inventory,
            trial_player,
            validity,
            actions,
            cursor_actions: 0,
            result_actions: 0,
            hotbar_actions: 0,
            offhand_actions: 0,
            cursor_debit_mask: 0,
            paid_control_mask: 0,
            hotbar_debit: None,
            catalogue: None,
            pending_action: None,
            retired_for_player_return: false,
            results,
            presentation: None,
            search: None,
            transfer: None,
            recipe_book: None,
            context: Arc::from([]),
            route_filter: None,
            persist,
            seen_wide: Mutex::new(None),
            send_counts,
            last_counts: None,
            conversion,
        };
        menu.refresh();
        Some(menu)
    }

    fn return_inputs(&self, player: &dyn InventoryPlayer) {
        let mut remaining = lock(&self.view)
            .as_ref()
            .map_or(0, |state| state.return_slots);
        while remaining != 0 {
            let index = remaining.trailing_zeros() as usize;
            remaining &= remaining - 1;
            let mut view = lock(&self.view);
            let Some(state) = view.as_mut() else {
                return;
            };
            if state.stacks[index].is_empty() {
                continue;
            }

            // A durable menu checkpoint can publish one overflow stack. Settle
            // one slot per transaction so even a full inventory can close safely.
            let mut proposed = state.stacks.clone();
            let mut stack = std::mem::replace(&mut proposed[index], ItemStack::EMPTY.clone());
            let before = PlayerSnapshot::capture(&self.player_inventory);
            before.project(&self.trial_player);
            let ground = state.drop_inputs;
            if !ground {
                self.trial_player.insert_stack_anywhere(&mut stack);
            }
            let after = PlayerSnapshot::capture(&self.trial_player);
            let mut effects = Vec::new();
            after.record_equipment_changes(&before, &self.player_inventory, &mut effects);
            let cursor = lock(&self.inner.behaviour.cursor_stack).clone();
            let save = player.prepare_menu_save(&cursor);
            let drops = if stack.is_empty() {
                &[][..]
            } else {
                std::slice::from_ref(&stack)
            };
            if !after.commit_with_inventory_event(
                &self.player_inventory,
                &before,
                player,
                |after| {
                    (self.persist)(
                        player,
                        &MenuTransfer {
                            before_container: &state.stacks,
                            after_container: &proposed,
                            overflow: &[],
                            before_player: &before,
                            after_player: after,
                            before_cursor: &cursor,
                            after_cursor: &cursor,
                            drops,
                            player_save: save.as_ref(),
                        },
                        None,
                        Operation::Return {
                            slot: index,
                            ground,
                        },
                        &mut None,
                    )
                },
            ) {
                // The backing record still owns this and all later inputs.
                return;
            }
            state.stacks = proposed;
            drop(view);
            for effect in effects {
                effect.apply(player);
            }
            // A workstation releasing its contents is not a player throw.
            if !ground {
                for dropped in drops {
                    player.record_durable_menu_drop(dropped);
                }
            }
        }
    }

    pub(super) fn accept_cursor_clicks(&mut self, slots: u64) -> bool {
        if !self.has_controls(slots) {
            return false;
        }
        self.cursor_actions = slots;
        true
    }

    pub(super) fn allow_result_actions(&mut self, slots: u64) -> bool {
        if !self.has_controls(slots)
            || self
                .catalogue
                .as_ref()
                .is_some_and(|c| c.samples & slots != 0)
        {
            return false;
        }
        self.result_actions = slots;
        true
    }

    pub(super) fn allow_hotbar_actions(&mut self, slots: u64) -> bool {
        self.allow_swap_actions(slots, false)
    }

    pub(in crate::inventory_menu) fn allow_swap_actions(
        &mut self,
        slots: u64,
        offhand: bool,
    ) -> bool {
        if !self.has_controls(slots)
            || self
                .catalogue
                .as_ref()
                .is_some_and(|c| c.samples & slots != 0)
            || !lock(&self.view)
                .as_ref()
                .is_some_and(|state| read_only_slots(state, slots))
        {
            return false;
        }
        if offhand {
            self.offhand_actions = slots;
        } else {
            self.hotbar_actions = slots;
        }
        true
    }

    pub(in crate::inventory_menu) fn allow_cursor_debit(&mut self, slots: u64) -> bool {
        if !self.has_controls(slots)
            || self.result_actions & slots != slots
            || self
                .catalogue
                .as_ref()
                .is_some_and(|c| c.samples & slots != 0)
            || !lock(&self.view)
                .as_ref()
                .is_some_and(|state| read_only_slots(state, slots))
        {
            return false;
        }
        self.cursor_debit_mask = slots;
        true
    }

    pub(in crate::inventory_menu) fn allows_cursor_debit(&self, index: usize) -> bool {
        let Some(mask) = 1u64.checked_shl(u32::try_from(index).unwrap_or(u32::MAX)) else {
            return false;
        };
        self.cursor_debit_mask & mask != 0
            && self.result_actions & mask != 0
            && lock(&self.view)
                .as_ref()
                .is_some_and(|state| read_only_slots(state, mask))
    }

    pub(in crate::inventory_menu) fn is_result_from(
        &self,
        slot: usize,
        marker: &AtomicU64,
    ) -> bool {
        std::ptr::eq(self.results.as_ref(), marker)
            && slot < u64::BITS as usize
            && self.result_actions & (1 << slot) != 0
    }

    pub(super) const fn has_result_actions(&self) -> bool {
        self.result_actions != 0
    }

    pub(in crate::inventory_menu) const fn has_catalogue(&self) -> bool {
        self.catalogue.is_some()
    }

    pub(in crate::inventory_menu) fn panel_controls(&self, scroll: [u8; 2]) -> bool {
        let mask = (1 << scroll[0]) | (1 << scroll[1]);
        self.has_catalogue() && mask & self.result_actions == 0 && self.has_controls(mask)
    }

    pub(in crate::inventory_menu) fn panel_action(
        &mut self,
        click: GhostClick,
    ) -> Option<MenuAction> {
        let callback = Arc::clone(&self.catalogue.as_ref()?.callback);
        self.inner.wide_drag = None;
        self.inner.behaviour.drag_slots.clear();
        Some(Arc::new(move |player| callback(player, &click)))
    }

    pub(in crate::inventory_menu) fn allow_catalogue(
        &mut self,
        samples: u64,
        quick_move_inputs: u64,
        player_quick_move: bool,
        callback: Arc<GhostAction>,
    ) -> bool {
        if samples == 0
            || samples & (self.result_actions | self.hotbar_actions) != 0
            || !self.has_controls(samples)
            || lock(&self.view).as_ref().is_none_or(|state| {
                quick_move_inputs & !state.return_slots != 0
                    || (self.presentation.is_some()
                        && (quick_move_inputs != 0
                            || player_quick_move
                            || !read_only_slots(state, samples)))
            })
        {
            return false;
        }
        self.catalogue = Some(Catalogue {
            samples,
            quick_move_inputs,
            player_quick_move,
            callback,
        });
        true
    }

    pub(in crate::inventory_menu) fn wheel_samples(&self) -> Option<u64> {
        self.catalogue
            .as_ref()
            .filter(|c| c.player_quick_move)
            .map(|c| c.samples)
    }

    /// Native result slots can be selected for a preview but are never editable catalogue cells.
    pub(in crate::inventory_menu) const fn registered_results(&self) -> u64 {
        self.result_actions
    }

    /// Resolve an opted-in wheel target to the current native slot, never to a client stack.
    pub(in crate::inventory_menu) fn modified_target(
        &self,
        index: usize,
        button: i32,
    ) -> Option<GhostClick> {
        let catalogue = self.catalogue.as_ref()?;
        let slot = self.inner.behaviour.slots.get(index)?;
        let stack = slot.get_stack();
        if stack.is_empty() {
            return None;
        }
        let player_slot = if index < self.inner.count {
            let mut visible = catalogue.samples;
            if button == abi::MENU_CATALOGUE_PREVIEW {
                visible |= self.registered_results();
            }
            if visible & (1 << index) == 0
                || !lock(&self.view).as_ref().is_some_and(|v| {
                    v.stacks
                        .get(index)
                        .is_some_and(|s| crate::player_transactions::same(s, &stack))
                })
            {
                return None;
            }
            None
        } else {
            let physical = slot.get_index();
            if !catalogue.player_quick_move
                || physical >= 36
                || !matches!(
                    button,
                    abi::MENU_CATALOGUE_WHEEL_FROM_INVENTORY
                        | abi::MENU_CATALOGUE_WHEEL_TO_INVENTORY
                )
                || !crate::player_transactions::same(
                    &self.player_inventory.get_stack(physical),
                    &stack,
                )
            {
                return None;
            }
            Some(physical)
        };
        Some(GhostClick {
            kind: GhostClickKind::Pickup,
            slot: Some(index),
            player_slot,
            button,
            drag_slots: 0,
            stack,
            cursor: lock(&self.inner.behaviour.cursor_stack).clone(),
        })
    }

    fn catalogue_click(&mut self, slot: i32, button: i32, action: &SlotActionType) -> bool {
        let (Some(catalogue), Ok(index)) = (&self.catalogue, usize::try_from(slot)) else {
            return false;
        };
        let sample = index < self.inner.count && catalogue.samples & (1 << index) != 0;
        let input = index < self.inner.count && catalogue.quick_move_inputs & (1 << index) != 0;
        let from_player = index >= self.inner.count && catalogue.player_quick_move;
        let kind = match action {
            SlotActionType::Throw if sample && button == 0 => GhostClickKind::SelectOne,
            SlotActionType::Pickup if sample && matches!(button, 0 | 1) => GhostClickKind::Pickup,
            SlotActionType::QuickMove
                if (sample || input || from_player) && matches!(button, 0 | 1) =>
            {
                GhostClickKind::QuickMove
            }
            _ => return sample || ((input || from_player) && *action == SlotActionType::QuickMove),
        };
        let Some(target) = self.inner.behaviour.slots.get(index) else {
            return true;
        };
        let player_slot = from_player.then(|| target.get_index());
        let stack = target.get_stack();
        // A catalogue click refers to the sample or player slot the viewer last saw.
        // Do not turn a stale packet into a request for its replacement.
        let current = player_slot.map_or_else(
            || {
                lock(&self.view).as_ref().is_some_and(|state| {
                    crate::player_transactions::same(&state.stacks[index], &stack)
                })
            },
            |slot| crate::player_transactions::same(&self.player_inventory.get_stack(slot), &stack),
        );
        if !current {
            self.sync_state();
            return true;
        }
        let click = GhostClick {
            kind,
            slot: Some(index),
            player_slot,
            button,
            drag_slots: 0,
            stack,
            cursor: lock(&self.inner.behaviour.cursor_stack).clone(),
        };
        self.pending_action = self.panel_action(click);
        true
    }

    pub(in crate::inventory_menu) fn admits_physical_search(&self, slots: u64) -> bool {
        let count = self.inner.behaviour.container_slots;
        slots != 0
            && slots.checked_shr(u32::try_from(count).unwrap_or(u32::MAX)) == Some(0)
            && self
                .actions
                .iter()
                .all(|(index, _)| slots & (1u64 << index) == 0)
    }

    pub(in crate::inventory_menu) fn admits_slot_style(&self, samples: u64, gestures: u64) -> bool {
        if samples == 0
            || (samples | gestures).checked_shr(
                u32::try_from(self.inner.behaviour.container_slots).unwrap_or(u32::MAX),
            ) != Some(0)
            || (gestures != 0
                && self
                    .catalogue
                    .as_ref()
                    .is_none_or(|route| gestures & !route.samples != 0))
        {
            return false;
        }
        lock(&self.view)
            .as_ref()
            .is_some_and(|state| read_only_slots(state, samples | gestures))
    }

    fn has_controls(&self, slots: u64) -> bool {
        let known = self
            .actions
            .iter()
            .fold(0, |mask, (slot, _)| mask | (1u64 << slot));
        slots & !known == 0
    }

    fn stale_locked_labels(&self, state: &State, stacks: &[ItemStack]) -> bool {
        let forbidden = self.results.load(Ordering::Relaxed)
            | self.cursor_actions
            | self.result_actions
            | self.hotbar_actions
            | self.offhand_actions
            | self.cursor_debit_mask
            | self.paid_control_mask
            | self
                .actions
                .iter()
                .fold(0, |mask, (slot, _)| mask | (1 << slot));
        self.access
            .try_lock()
            .is_ok_and(|access| *access == state.access)
            && self
                .policies
                .try_lock()
                .is_ok_and(|policies| *policies == state.policies)
            && self.seen_wide.try_lock().is_ok_and(|wide| wide.is_none())
            && only_locked_item_names_changed(state, stacks, forbidden)
    }

    fn player_return_index(
        &self,
        slot: i32,
        button: i32,
        action: &SlotActionType,
        player: &dyn InventoryPlayer,
        revision: i32,
    ) -> Option<usize> {
        let index = usize::try_from(slot).ok()?;
        let behaviour = &self.inner.behaviour;
        if self.retired_for_player_return
            || player.is_spectator()
            || player.has_infinite_materials()
            || !Arc::ptr_eq(&self.player_inventory, &player.get_inventory())
            || button != 0
            || *action != SlotActionType::Pickup
            || index < self.inner.count
            || behaviour.container_slots != self.inner.count
            || behaviour.slots.len() != self.inner.count + PlayerInventory::MAIN_SIZE
            || behaviour.sync_handler.is_none()
            || behaviour.revision.load(Ordering::Relaxed) as i32 != revision
            || self.catalogue.is_some()
            || self.pending_action.is_some()
            || self.inner.wide_drag.is_some()
            || !behaviour.drag_slots.is_empty()
        {
            return None;
        }
        Some(index)
    }

    fn exact_return_before(
        &self,
        slot: i32,
        button: i32,
        action: &SlotActionType,
        player: &dyn InventoryPlayer,
        revision: i32,
    ) -> Option<PlayerReturnBefore> {
        let index = self.player_return_index(slot, button, action, player, revision)?;
        let behaviour = &self.inner.behaviour;
        let target = behaviour.slots.get(index)?;
        let trial: Arc<dyn Inventory> = self.trial_player.clone();
        let physical = target.get_index();
        let cursor = lock(&behaviour.cursor_stack).clone();
        let before = PlayerSnapshot::capture(&self.player_inventory);
        if !Arc::ptr_eq(&target.get_inventory(), &trial)
            || physical >= PlayerInventory::MAIN_SIZE
            || cursor.is_empty()
            || !before.main()[physical].is_empty()
            || !before.same_state(&PlayerSnapshot::capture(&self.trial_player))
            || !behaviour
                .previous_tracked_stacks
                .get(index)?
                .received_stack
                .as_ref()
                .is_some_and(ItemStack::is_empty)
            || !behaviour
                .previous_cursor_stack
                .received_stack
                .as_ref()
                .is_some_and(|stack| same_stack(stack, &cursor))
        {
            return None;
        }
        Some(PlayerReturnBefore {
            screen_slot: slot,
            inventory_slot: physical,
            revision,
            player: before,
            cursor,
        })
    }

    fn project(&self, state: &State) {
        lock(&self.access).clone_from(&state.access);
        lock(&self.seen_wide).clone_from(&state.wide);
        lock(&self.policies).clone_from(&state.policies);
        for (occupied, stack) in lock(&self.seeded).iter_mut().zip(&state.stacks) {
            *occupied = !stack.is_empty();
        }
        let mut slots = self
            .trial_inventory
            .stacks
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for ((slot, stack), policy) in slots.iter_mut().zip(&state.stacks).zip(&state.policies) {
            let expected_count = if *policy == 0 || stack.is_empty() {
                stack.item_count
            } else {
                stack.get_max_stack_size()
            };
            if slot.item_count != expected_count || !slot.are_items_and_components_equal(stack) {
                *slot = projected_seed(stack, *policy);
            }
        }
    }

    fn refresh(&self) {
        if let Some(state) = lock(&self.view).as_ref() {
            self.project(state);
        }
        PlayerSnapshot::capture(&self.player_inventory).project(&self.trial_player);
    }

    fn try_refresh(&self) -> bool {
        // A managed mutation can synchronously trigger player inventory sync
        // while its persistence callback still holds this exact view.
        let view = match self.view.try_lock() {
            Ok(view) => view,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => return false,
        };
        if let Some(state) = view.as_ref() {
            self.project(state);
        }
        drop(view);
        PlayerSnapshot::capture(&self.player_inventory).project(&self.trial_player);
        true
    }

    fn send_exact_counts(&mut self) {
        if self.inner.behaviour.sync_handler.is_none() {
            return;
        }
        let counts = lock(&self.seen_wide)
            .as_ref()
            .map(|state| state.slots.iter().map(WideStack::count).collect::<Vec<_>>());
        if let Some(counts) = counts
            && self.last_counts.as_ref() != Some(&counts)
            && (self.send_counts)(self.inner.behaviour.sync_id, &counts)
        {
            self.last_counts = Some(counts);
        }
    }
}

impl ScreenHandler for ManagedScreen {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn get_behaviour(&self) -> &ScreenHandlerBehaviour {
        self.inner.get_behaviour()
    }
    fn get_behaviour_mut(&mut self) -> &mut ScreenHandlerBehaviour {
        self.inner.get_behaviour_mut()
    }
    fn take_slot_action(&mut self) -> Option<MenuAction> {
        self.pending_action.take()
    }
    fn can_use(&self, player: &dyn InventoryPlayer) -> bool {
        (self.validity)(player)
    }
    fn quick_move(&mut self, player: &dyn InventoryPlayer, slot: i32) -> ItemStack {
        if lock(&self.seen_wide).is_some() {
            return ItemStack::EMPTY.clone();
        }
        self.inner.quick_move(player, slot)
    }
    fn begin_ordinary_close(&mut self) {
        self.retired_for_player_return = true;
    }
    fn player_return_unretired(&self) -> bool {
        !self.retired_for_player_return
    }
    fn on_closed(&mut self, player: &dyn InventoryPlayer) {
        self.retired_for_player_return = true;
        let persist = Arc::clone(&self.persist);
        pumpkin_inventory::native_menu::settle_cursor(
            player,
            &self.player_inventory,
            &self.trial_player,
            &self.inner.behaviour.cursor_stack,
            &move |player, transfer| {
                persist(
                    player,
                    transfer,
                    None,
                    Operation::Edit { converted: None },
                    &mut None,
                )
            },
        );
        self.return_inputs(player);
    }
    fn send_content_updates(&mut self) {
        if !self.try_refresh() {
            // The next regular screen update will publish the committed view
            // and player slots together, rather than sending a stale projection.
            return;
        }
        self.inner.send_content_updates();
        self.send_exact_counts();
    }

    fn sync_state(&mut self) {
        self.refresh();
        self.inner.sync_state();
        self.send_exact_counts();
    }

    fn set_selected_bundle_item_index(&mut self, slot_index: i32, selected_item_index: i32) {
        let Ok(index) = usize::try_from(slot_index) else {
            return;
        };
        if index < self.inner.count {
            if lock(&self.policies)[index] != 0 {
                return;
            }
            let mut slots = self
                .trial_inventory
                .stacks
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            toggle_bundle_selection(&mut slots[index], selected_item_index);
        } else if let Some(slot) = self.inner.get_behaviour().slots.get(index) {
            let mut slots = self
                .player_inventory
                .main_inventory
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(stack) = slots.get_mut(slot.get_index()) {
                toggle_bundle_selection(stack, selected_item_index);
            }
        }
    }

    fn player_return_before(
        &self,
        slot: i32,
        button: i32,
        action: &SlotActionType,
        player: &dyn InventoryPlayer,
        revision: i32,
    ) -> Option<PlayerReturnBefore> {
        // Optional pre-listener admission must not take a new blocking
        // view lock on ordinary controls, other gestures, or a busy mutation.
        self.player_return_index(slot, button, action, player, revision)?;
        {
            let view = self.view.try_lock().ok()?;
            let state = view.as_ref()?;
            let stacks = self.trial_inventory.stacks.try_read().ok()?;
            if !self.stale_locked_labels(state, &stacks) {
                return None;
            }
        }
        // The ordinary transaction rechecks the live labels and exact preimage
        // after listeners. Do not hold the optional view lock during capture.
        self.exact_return_before(slot, button, action, player, revision)
    }

    fn on_player_return_slot_click(
        &mut self,
        slot: i32,
        button: i32,
        action: SlotActionType,
        player: &dyn InventoryPlayer,
        before: &PlayerReturnBefore,
        fence: &mut dyn PlayerReturnCommitFence,
    ) -> PlayerReturnClick {
        self.checked_slot_click(slot, button, action, player, Some((before, fence)))
    }

    fn on_slot_click(
        &mut self,
        slot: i32,
        button: i32,
        action: SlotActionType,
        player: &dyn InventoryPlayer,
    ) {
        let _ = self.checked_slot_click(slot, button, action, player, None);
    }
}

impl ManagedScreen {
    #[allow(
        clippy::too_many_lines,
        reason = "Keep the complete click transaction and its commit order together."
    )]
    fn checked_slot_click(
        &mut self,
        slot: i32,
        button: i32,
        action: SlotActionType,
        player: &dyn InventoryPlayer,
        protected: Option<(&PlayerReturnBefore, &mut dyn PlayerReturnCommitFence)>,
    ) -> PlayerReturnClick {
        let (return_before, return_fence) = match protected {
            Some((before, fence)) => (Some(before), Some(fence)),
            None => (None, None),
        };
        self.hotbar_debit = None;
        if return_before.is_some() && self.retired_for_player_return {
            return PlayerReturnClick::Refused;
        }
        if player.is_spectator() || !self.can_use(player) {
            return if return_before.is_some() {
                PlayerReturnClick::Refused
            } else {
                PlayerReturnClick::Ordinary
            };
        }
        if self.catalogue_click(slot, button, &action) {
            return PlayerReturnClick::Ordinary;
        }
        if let Ok(index) = usize::try_from(slot)
            && self.actions.iter().any(|(slot, _)| *slot == index)
        {
            if button == 0 && matches!(action, SlotActionType::Pickup | SlotActionType::QuickMove) {
                self.pending_action = self.control_action(
                    index,
                    action == SlotActionType::QuickMove,
                    action == SlotActionType::Pickup,
                );
            } else if action == SlotActionType::Swap {
                self.pending_action = self.control_hotbar_action(index, button);
            }
            return PlayerReturnClick::Ordinary;
        }
        if let Ok(index) = usize::try_from(slot)
            && index < self.inner.count
            && self.results.load(Ordering::Relaxed) & (1 << index) != 0
            && !matches!(action, SlotActionType::Pickup | SlotActionType::QuickMove)
        {
            return PlayerReturnClick::Ordinary;
        }
        let mut view = lock(&self.view);
        let Some(state) = view.as_mut() else {
            return if return_before.is_some() {
                PlayerReturnClick::Refused
            } else {
                PlayerReturnClick::Ordinary
            };
        };
        let stale_wide = match (&*lock(&self.seen_wide), &state.wide) {
            (None, None) => false,
            (Some(a), Some(b)) => !a.same(b),
            _ => true,
        };
        let (projection_matches, presentation_changed) = {
            let stacks = self
                .trial_inventory
                .stacks
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let matches = projected_matches(state, &stacks);
            (
                matches,
                !matches && only_screen_state_changed(state, &stacks),
            )
        };
        let stale = *lock(&self.access) != state.access
            || stale_wide
            || *lock(&self.policies) != state.policies
            || (!projection_matches && !presentation_changed);
        let exceptional = if stale {
            return_before.and_then(|expected| {
                let stacks = self
                    .trial_inventory
                    .stacks
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !self.stale_locked_labels(state, &stacks) {
                    return None;
                }
                let actual =
                    self.exact_return_before(slot, button, &action, player, expected.revision)?;
                (actual.screen_slot == expected.screen_slot
                    && actual.inventory_slot == expected.inventory_slot
                    && actual.player.same_state(&expected.player)
                    && same_stack(&actual.cursor, &expected.cursor))
                .then_some(actual.inventory_slot)
            })
        } else {
            None
        };
        if stale && exceptional.is_none() {
            if return_before.is_some() {
                return PlayerReturnClick::Refused;
            }
            self.inner.wide_drag = None;
            self.inner.behaviour.drag_slots.clear();
            self.project(state);
            self.inner.sync_state();
            return PlayerReturnClick::Ordinary;
        }
        if presentation_changed || exceptional.is_some() {
            // Publish the current marker into the trial before the click. The
            // transfer and persistence callback still receive the exact live
            // preimage, including that marker, under the managed view lock.
            self.project(state);
        }
        let before = PlayerSnapshot::capture(&self.player_inventory);
        before.project(&self.trial_player);
        // Vanilla can retry quick_move several times in one gesture. Use the
        // same permitted destinations for every iteration of this transaction.
        self.inner.route_mask = if action == SlotActionType::QuickMove
            && let Some(filter) = self.route_filter
            && let Ok(index) = usize::try_from(slot)
            && index >= self.inner.count
            && let Some(source) = self.inner.behaviour.slots.get(index)
        {
            super::filtered_routes(filter, &self.context, &source.get_stack(), state)
                | MENU_ROUTE_PLAYER_FALLBACK
        } else {
            u64::MAX
        };
        let cursor = self.inner.behaviour.cursor_stack.clone();
        let old_cursor = lock(&cursor).clone();
        if exceptional.is_some()
            && !return_before.is_some_and(|expected| {
                before.same_state(&expected.player) && same_stack(&old_cursor, &expected.cursor)
            })
        {
            return PlayerReturnClick::Refused;
        }
        let mut effects = Vec::new();
        let infinite = state.policies.iter().any(|&policy| policy != 0);
        let admin = infinite && super::super::is_gamemaster(player);
        self.admin.store(admin, Ordering::Relaxed);
        let mut wide = state.wide.clone();
        let mut converted = None;
        if let Some(wide) = wide.as_mut() {
            if action == SlotActionType::Pickup
                && button == 1
                && let Some(conversion) = &self.conversion
                && let Ok(index) = usize::try_from(slot)
                && let Some(old) = wide.slots.get(index)
                && old.count() == 1
                && !old_cursor.is_empty()
                && self.inner.behaviour.slots[index].can_take_items(player)
                && let Some(target) = conversion(index, old.template(), &old_cursor)
                && !old.matches(&target)
                && self.inner.behaviour.slots[index].can_insert(&target)
                && let Some(replacement) = WideStack::new(&target, 1)
                && replacement.fits(wide.limit(index, &target))
            {
                self.inner.wide_drag = None;
                self.inner.behaviour.drag_slots.clear();
                wide.slots[index] = replacement;
                if !player.has_infinite_materials() {
                    let mut held = lock(&cursor);
                    held.decrement(1);
                    if held.is_empty() {
                        *held = ItemStack::EMPTY.clone();
                    }
                }
                converted = Some(index);
            } else {
                self.inner.wide_click(
                    slot,
                    button,
                    action,
                    player,
                    &self.trial_player,
                    wide,
                    &mut effects,
                );
            }
            self.trial_inventory
                .stacks
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone_from(&wide.project());
        } else {
            self.inner.on_slot_click_with_effects(
                slot,
                button,
                action,
                player,
                &mut SlotClickEffects::Staged {
                    inventory: &self.trial_player,
                    effects: &mut effects,
                },
            );
        }
        self.admin.store(false, Ordering::Relaxed);
        let projected = self
            .trial_inventory
            .stacks
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut proposed = std::borrow::Cow::Borrowed(projected.as_slice());
        if infinite && !restore_seeds(state, proposed.to_mut(), admin) {
            *lock(&cursor) = old_cursor;
            drop(proposed);
            drop(projected);
            drop(view);
            self.refresh();
            self.inner.sync_state();
            return PlayerReturnClick::Ordinary;
        }
        let changed = if let (Some(before), Some(after)) = (&state.wide, &wide) {
            !before.same(after)
        } else {
            !same_stacks(&state.stacks, &proposed)
        };
        let after = PlayerSnapshot::capture(&self.trial_player);
        if let Some(index) = exceptional
            && (changed
                || wide.is_some()
                || converted.is_some()
                || infinite
                || !effects.is_empty()
                || !exact_player_return(&before, &after, index, &old_cursor, &lock(&cursor)))
        {
            *lock(&cursor) = old_cursor;
            return PlayerReturnClick::Refused;
        }
        after.record_equipment_changes(&before, &self.player_inventory, &mut effects);
        let new_cursor = lock(&cursor).clone();
        let drops: Vec<_> = effects
            .iter()
            .filter_map(|effect| match effect {
                SlotClickEffect::Drop(stack, _) => Some(stack.clone()),
                SlotClickEffect::Equipment(..) | SlotClickEffect::ItemAction(_) => None,
            })
            .collect();
        let player_changed = !before.same_state(&after)
            || !same_stack(&old_cursor, &new_cursor)
            || !drops.is_empty();
        // No external validity or staged item hook runs under the new fence.
        // Hold the exact native owner only for the already checked player-only
        // durable publication, and never wait on the reversed screen locks.
        let mut lease = match (exceptional, return_fence) {
            (Some(_), Some(fence)) => fence.try_enter(),
            _ => None,
        };
        if exceptional.is_some()
            && (lease.is_none()
                || self.retired_for_player_return
                || !new_cursor.is_empty()
                || !same_stack(&new_cursor, &lock(&cursor))
                || !return_before.is_some_and(|expected| {
                    expected.revision
                        == self.inner.behaviour.revision.load(Ordering::Relaxed) as i32
                }))
        {
            *lock(&cursor) = old_cursor;
            return PlayerReturnClick::Refused;
        }
        let mut save = (changed || player_changed)
            .then(|| player.prepare_menu_save(&old_cursor))
            .flatten();
        let selection = if exceptional.is_some() {
            // Follow the existing menu-save -> selection ordering. A changed
            // selected slot or a busy gate refuses the entire staged gesture.
            let Some(selection) = self.player_inventory.try_selection_gate() else {
                *lock(&cursor) = old_cursor;
                return PlayerReturnClick::Refused;
            };
            if save.is_none()
                || !before.same_state(&PlayerSnapshot::capture(&self.player_inventory))
            {
                *lock(&cursor) = old_cursor;
                return PlayerReturnClick::Refused;
            }
            Some(selection)
        } else {
            None
        };
        let mut cooking_award = None;
        let committed =
            after.commit_with_inventory_event(&self.player_inventory, &before, player, |after| {
                (!changed && !player_changed)
                    || (self.persist)(
                        player,
                        &MenuTransfer {
                            before_container: &state.stacks,
                            after_container: &proposed,
                            overflow: &[],
                            before_player: &before,
                            after_player: after,
                            before_cursor: &old_cursor,
                            after_cursor: &new_cursor,
                            drops: &drops,
                            player_save: save.as_ref(),
                        },
                        state
                            .wide
                            .as_ref()
                            .zip(wide.as_ref())
                            .map(|(before, after)| {
                                (before.slots.as_slice(), after.slots.as_slice())
                            }),
                        Operation::Edit { converted },
                        &mut cooking_award,
                    )
            });
        if committed {
            if changed {
                state.stacks.clone_from_slice(&proposed);
                state.wide = wide;
                lock(&self.seen_wide).clone_from(&state.wide);
            }
        } else {
            *lock(&cursor) = old_cursor;
        }
        if exceptional.is_some() {
            drop(selection);
            drop(save.take());
            drop(lease.take());
        }
        drop(proposed);
        drop(projected);
        drop(view);
        if committed {
            if let Some(award) = cooking_award {
                let previous = self.pending_action.take();
                self.pending_action = Some(Arc::new(move |player| {
                    if let Some(player) = player.as_any().downcast_ref::<super::super::Player>() {
                        cooking_awards::publish(player, &award);
                    }
                    if let Some(previous) = &previous {
                        previous(player);
                    }
                }));
            }
            for effect in effects {
                if save.is_some()
                    && let SlotClickEffect::Drop(stack, _) = &effect
                {
                    player.record_durable_menu_drop(stack);
                    continue;
                }
                effect.apply(player);
            }
            // The trial may have depleted an infinite display stack. Restore the
            // projection before the next click or client synchronization.
            if infinite {
                self.refresh();
            }
        } else if exceptional.is_none() {
            self.refresh();
            self.inner.sync_state();
        }
        if exceptional.is_some() {
            if committed {
                PlayerReturnClick::Committed
            } else {
                PlayerReturnClick::Refused
            }
        } else {
            PlayerReturnClick::Ordinary
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn default_bundle_projection_and_empty_selection_preserve_the_patch() {
        let original = ItemStack::new(1, &Item::BUNDLE);
        let mut trial = projected_seed(&original, 0);
        assert!(same_stack(&original, &trial));
        for index in [0, -1, i32::MAX] {
            toggle_bundle_selection(&mut trial, index);
            assert!(same_stack(&original, &trial));
            assert_eq!(original.to_nbt(), trial.to_nbt());
        }
    }

    #[test]
    fn bundle_selection_is_local_and_does_not_change_nested_stack_identity() {
        let mut original = ItemStack::new(1, &Item::BLUE_BUNDLE);
        original.set_data_component(BundleContentsImpl::new(vec![
            ItemStack::new(2, &Item::DIAMOND),
            ItemStack::new(3, &Item::EMERALD),
        ]));
        let mut trial = projected_seed(&original, 0);
        let selection = |item: &ItemStack| {
            item.get_data_component::<BundleContentsImpl>()
                .map(|bundle| bundle.selected_item)
        };
        for (index, expected) in [(1, 1), (1, -1), (0, 0), (2, -1), (1, 1)] {
            toggle_bundle_selection(&mut trial, index);
            assert_eq!(selection(&trial), Some(expected));
            assert_eq!(selection(&original), Some(-1));
            assert!(same_stack(&original, &trial));
            assert_eq!(original.to_nbt(), trial.to_nbt());
        }
        assert_eq!(selection(&projected_seed(&trial, 0)), Some(-1));
    }
}

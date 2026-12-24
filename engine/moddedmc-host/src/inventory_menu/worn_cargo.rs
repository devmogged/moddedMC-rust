//! The native, owner-backed player inventory extension. Its 73 visible
//! slots are a private projection; every actual click is settled against
//! the player's current physical chest item and the existing save journal.
use std::{
    any::Any,
    sync::{Arc, Mutex, Weak, atomic::Ordering},
};

use pumpkin_core::{
    entity::{EntityBase, player::Player},
    world::World,
};
use pumpkin_data::{
    data_component_impl::{ContainerImpl, EquipmentSlot},
    item_stack::ItemStack,
};
use pumpkin_inventory::{
    crafting::recipe_provider::RecipeProvider,
    inventory::Inventory,
    native_menu::{PlayerSnapshot, WornCargoAdmission, WornCargoTrial},
    screen_handler::{
        InventoryPlayer, MenuAction, ScreenHandler, ScreenHandlerBehaviour, SharedScreenHandler,
        SlotClickEffect, WornClickBefore, WornRecipeBookPlan,
    },
};
use pumpkin_protocol::java::server::play::SlotActionType;

use crate::{
    lock,
    menu_checkpoint::{WornCargoBefore, owner_cargo_matches},
    player_transactions::{WornCargoCommit, commit_worn_cargo_trial},
};

const CARGO: usize = 27;
const GRID: usize = 4;
const CHEST: usize = 38;

fn empty(count: usize) -> Vec<ItemStack> {
    vec![ItemStack::EMPTY.clone(); count]
}

fn actual_cargo(owner: &ItemStack) -> Option<Vec<ItemStack>> {
    let mut slots = empty(CARGO);
    let mut seen = 0u32;
    if let Some(contents) = owner.get_data_component::<ContainerImpl>() {
        for (index, stack) in &contents.items {
            let index = usize::from(*index);
            let slot = slots.get_mut(index)?;
            if seen & (1 << index) != 0
                || stack.is_empty()
                || stack.item_count > stack.get_max_stack_size()
            {
                return None;
            }
            seen |= 1 << index;
            *slot = stack.clone();
        }
    }
    owner_cargo_matches(owner, &slots).then_some(slots)
}

pub struct WornCargoScreen {
    actual: Weak<Player>,
    world: Weak<World>,
    active_view: Option<Weak<Mutex<dyn ScreenHandler>>>,
    logical: String,
    namespace: String,
    token: [u8; 16],
    tag_generation: u64,
    owner_anchor: ItemStack,
    trial: WornCargoTrial,
    // These are the exact current grid and owner cargo shown to the client.
    // Only a successful durable native proposal may replace them.
    grid: Vec<ItemStack>,
    cargo: Vec<ItemStack>,
    exited: bool,
    closed: bool,
    cancelled: bool,
    // One complete gesture can be consumed only once, even when an actual
    // blocking inventory listener reenters an otherwise unchanged native view.
    gesture_epoch: u64,
    pending: Option<MenuAction>,
}

/// One exact pending offer, borrowed only while preparing its native screen.
#[derive(Clone, Copy)]
pub struct WornCargoOpen<'a> {
    pub sync: u8,
    pub logical: &'a str,
    pub expected: &'a ItemStack,
    pub initial_grid: &'a [ItemStack],
    pub token: [u8; 16],
    pub tag_generation: u64,
}

impl WornCargoScreen {
    /// Construct only after the real native player's acknowledged custom
    /// inventory-view handshake. This does not install or open a screen.
    pub(crate) fn new(
        player: &Arc<Player>,
        open: WornCargoOpen<'_>,
        recipes: Option<Arc<dyn RecipeProvider>>,
        admits: Arc<WornCargoAdmission>,
    ) -> Option<Self> {
        let WornCargoOpen {
            sync,
            logical,
            expected,
            initial_grid,
            token,
            tag_generation,
        } = open;
        if sync == 0
            || initial_grid.len() != GRID
            || tag_generation == 0
            || player.is_creative()
            || player.is_spectator()
            || player.has_unclaimed_paid_crafting()
        {
            return None;
        }
        let namespace = logical.split_once(':')?.0;
        let image = PlayerSnapshot::capture(player.inventory());
        let owner = image.equipment().get(&EquipmentSlot::CHEST);
        if owner.item_count != 1 || owner.item.identifier() != logical || !owner.are_equal(expected)
        {
            return None;
        }
        let cargo = actual_cargo(&owner)?;
        let grid = initial_grid.to_vec();
        let mut trial = WornCargoTrial::new(sync, player.inventory(), recipes, admits)?;
        if !trial.project(&image, &grid, &cargo, ItemStack::EMPTY) {
            return None;
        }
        Some(Self {
            actual: Arc::downgrade(player),
            world: Arc::downgrade(&player.world()),
            active_view: None,
            logical: logical.to_owned(),
            namespace: namespace.to_owned(),
            token,
            tag_generation,
            owner_anchor: owner,
            trial,
            grid,
            cargo,
            exited: false,
            closed: false,
            cancelled: false,
            gesture_epoch: 0,
            pending: None,
        })
    }

    fn live(&self, player: &Player) -> bool {
        !self.closed
            && !self.exited
            && !player.is_creative()
            && !player.is_spectator()
            && player.as_java().is_some()
            && player.living_entity.is_alive()
            && !player.get_entity().is_removed()
            && player
                .world()
                .server
                .upgrade()
                .is_some_and(|server| server.datapack_manager.generation() == self.tag_generation)
            && self
                .actual
                .upgrade()
                .is_some_and(|actual| std::ptr::eq(actual.as_ref(), player))
            && self
                .world
                .upgrade()
                .is_some_and(|world| Arc::ptr_eq(&world, &player.world()))
    }

    /// Bind the actual newly allocated native handler once, before the
    /// acknowledged installation. A token and equal cargo alone do not own
    /// another current view. No self Arc is retained or fabricated.
    pub(crate) fn bind_view(&mut self, view: &SharedScreenHandler) -> bool {
        if self.active_view.is_some() || self.closed {
            return false;
        }
        self.active_view = Some(Arc::downgrade(view));
        true
    }

    fn active_screen(&self, player: &Player) -> Option<SharedScreenHandler> {
        let exact = self.active_view.as_ref()?.upgrade()?;
        // Our screen is already locked by the native operation; avoid
        // reversing a concurrent current-handler -> screen lock.
        let active = player.current_screen_handler.try_lock().ok()?;
        Arc::ptr_eq(&exact, &active).then_some(exact)
    }

    fn current(&self, player: &Player) -> Option<(PlayerSnapshot, ItemStack)> {
        if !self.live(player) || self.active_screen(player).is_none() {
            return None;
        }
        let image = PlayerSnapshot::capture(player.inventory());
        let owner = image.equipment().get(&EquipmentSlot::CHEST);
        if owner.item_count != 1
            || owner.item.identifier().as_ref() != self.logical.as_str()
            || !owner.are_equal(&self.owner_anchor)
            || !owner_cargo_matches(&owner, &self.cargo)
        {
            return None;
        }
        Some((image, owner))
    }

    /// A normal registered callback of this actual worn item's own type may
    /// update Binding or other real metadata on its physical chest slot.
    /// Only that observed before/after callback may renew this exact anchor;
    /// another native edit with merely the same logical item and cargo never
    /// silently replaces the owner of this open view.
    pub(crate) fn observe_owner_tick(
        &mut self,
        player: &Player,
        before: &ItemStack,
        after: &ItemStack,
    ) -> bool {
        if self.cancelled
            || !self.live(player)
            || self.active_screen(player).is_none()
            || !self.owner_anchor.are_equal(before)
            || before.item_count != 1
            || after.item_count != 1
            || before.item.id != after.item.id
            || after.item.identifier().as_ref() != self.logical.as_str()
            || !owner_cargo_matches(before, &self.cargo)
            || !owner_cargo_matches(after, &self.cargo)
            || !player.inventory().get_stack(CHEST).are_equal(after)
        {
            return false;
        }
        self.owner_anchor = after.clone();
        true
    }

    const fn next_gesture(&mut self) -> bool {
        let Some(next) = self.gesture_epoch.checked_add(1) else {
            return false;
        };
        self.gesture_epoch = next;
        true
    }

    fn revision(&self) -> i32 {
        self.trial.behaviour().revision.load(Ordering::Relaxed) as i32
    }

    fn result_preview(&self) -> Option<ItemStack> {
        Some(self.trial.behaviour().slots.first()?.get_cloned_stack())
    }

    fn cursor(&self) -> ItemStack {
        lock(&self.trial.behaviour().cursor_stack).clone()
    }

    /// Mark precisely this live instance unusable. The ordinary native
    /// screen lifecycle closes it, so a delayed CANCEL can never close a
    /// different screen that replaced it.
    pub(crate) fn cancel_token(&mut self, token: [u8; 16], sync: u8) -> bool {
        if self.closed || self.token != token || self.sync_id() != sync {
            return false;
        }
        self.cancelled = true;
        true
    }

    fn close_after_click(&mut self) {
        let exited = self.exited;
        let token = self.token;
        let sync = self.sync_id();
        self.pending = Some(Arc::new(move |viewer| {
            let Some(player) = viewer.as_any().downcast_ref::<Player>() else {
                return;
            };
            player.close_acknowledged_worn_cargo(token, sync, || {
                if exited {
                    super::worn_cargo_session::notify_owner_exit(player, token, sync);
                }
            });
        }));
    }

    fn restore(&mut self, previous: &PlayerSnapshot, cursor: &ItemStack) {
        assert!(
            self.trial
                .project(previous, &self.grid, &self.cargo, cursor)
        );
        self.trial.cancel_drag();
        self.trial.sync_state();
    }

    fn publish(&mut self, player: &Player, previous: &PlayerSnapshot, paid: WornCargoCommit) {
        let WornCargoCommit {
            player: after,
            grid,
            cargo,
            cursor,
            mut effects,
            exited,
        } = paid;
        assert!(self.trial.project(&after, &grid, &cargo, &cursor));
        self.grid = grid;
        self.cargo = cargo;
        self.exited = exited;
        if !exited {
            self.owner_anchor = after.equipment().get(&EquipmentSlot::CHEST);
        }
        // The private native trial may have proposed an intermediate ordinary
        // equipment notice. Recompute once from the actual amended owner
        // component and published player state instead.
        effects.retain(|effect| !matches!(effect, SlotClickEffect::Equipment(..)));
        after.record_equipment_changes(previous, player.inventory(), &mut effects);
        for effect in effects {
            match effect {
                SlotClickEffect::Drop(stack, _) => player.record_durable_menu_drop(&stack),
                other => other.apply(player),
            }
        }
    }

    /// The real native placement planner only quotes physical ordinary
    /// player stacks and the current ordered 2x2 grid. Its resulting main
    /// inventory must never be written until the same owner/grid/cursor
    /// checkpoint that protects actual result/Pickup/QuickMove accepts.
    fn settle_book_plan(&mut self, player: &Player, plan: WornRecipeBookPlan<'_>) -> bool {
        if self.cancelled {
            return false;
        }
        let Some((previous, owner)) = self.current(player) else {
            return false;
        };
        let Some(server) = player.world().server.upgrade() else {
            return false;
        };
        let Some(active) = self.active_screen(player) else {
            return false;
        };
        let cursor = self.cursor();
        let same = |left: &[ItemStack], right: &[ItemStack]| {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| left.are_equal(right))
        };
        if !cursor.is_empty()
            || !same(previous.main(), plan.player_before)
            || !same(&self.grid, plan.grid_before)
            || plan.revision.is_none()
            || server.recipe_manager.recipe_revision() != plan.revision
        {
            self.sync_state();
            return false;
        }
        // Selection can change a real result preview without changing the
        // ordered physical inputs. Invalidate any interrupted click witness.
        if !self.next_gesture() {
            return false;
        }
        self.trial.cancel_drag();
        let Some(placement) = plan.placement else {
            // The same paid input can already be present with no room to
            // increment it. Preserve the ordinary native selection behavior.
            if let Some(id) = plan.recipe_id {
                self.trial.select_recipe_by_id(id);
            }
            return true;
        };
        let Some(save) = server
            .player_data_storage
            .prepare_worn_cargo_save(player, &cursor, &self.grid)
        else {
            self.sync_state();
            return false;
        };
        assert!(
            self.trial
                .project(&previous, &self.grid, &self.cargo, &cursor)
        );
        let Some(proposal) = self.trial.recipe_book_proposal(&previous, placement) else {
            drop(save);
            self.restore(&previous, &cursor);
            return false;
        };
        let before = WornCargoBefore {
            owner: &self.namespace,
            tag_generation: self.tag_generation,
            active_view: Some(&active),
            recipe_revision: plan.revision,
            expected_owner: &owner,
            player: &previous,
            grid: &self.grid,
            cargo: &self.cargo,
            cursor: &cursor,
        };
        let committed = commit_worn_cargo_trial(player, &save, &before, proposal);
        drop(save);
        let Some(paid) = committed else {
            self.restore(&previous, &cursor);
            return false;
        };
        self.publish(player, &previous, paid);
        if server.recipe_manager.recipe_revision() == plan.revision
            && let Some(id) = plan.recipe_id
        {
            self.trial.select_recipe_by_id(id);
        }
        true
    }

    /// None denotes an actual ordinary close, not an arbitrary synthetic
    /// click. Every native grid/cursor refund uses the same journal path.
    fn settle(
        &mut self,
        player: &Player,
        click: Option<(i32, i32, SlotActionType, &WornClickBefore)>,
    ) -> bool {
        let Some((previous, owner)) = self.current(player) else {
            return false;
        };
        let Some(active) = self.active_screen(player) else {
            return false;
        };
        let cursor = self.cursor();
        let Some(server) = player.world().server.upgrade() else {
            return false;
        };
        let recipe_revision = server.recipe_manager.recipe_revision();
        if let Some((_, _, _, before)) = &click {
            let same = |a: &[ItemStack], b: &[ItemStack]| {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.are_equal(b))
            };
            if self.cancelled
                || before.epoch != self.gesture_epoch
                || before.revision != self.revision()
                || recipe_revision != Some(before.recipe_revision)
                || !previous.same_state(&before.player)
                || !same(&self.grid, &before.grid)
                || !same(&self.cargo, &before.cargo)
                || !cursor.are_equal(&before.cursor)
                || self
                    .result_preview()
                    .is_none_or(|preview| !preview.are_equal(&before.preview))
                || !self.next_gesture()
            {
                return false;
            }
        }
        let Some(save) = server
            .player_data_storage
            .prepare_worn_cargo_save(player, &cursor, &self.grid)
        else {
            return false;
        };
        let is_click = click.is_some();
        assert!(
            self.trial
                .project(&previous, &self.grid, &self.cargo, &cursor)
        );
        let mut proposal = if let Some((slot, button, action, _)) = click {
            let Some(proposal) = self.trial.propose(player, slot, button, action) else {
                drop(save);
                self.restore(&previous, &cursor);
                return false;
            };
            proposal
        } else {
            self.trial.close_proposal(false)
        };
        if !proposal
            .player
            .equipment()
            .get(&EquipmentSlot::CHEST)
            .are_equal(&owner)
        {
            // Native equipment admission owns whether the actual old item
            // can move. An accepted exit must return the actual grid under
            // this same settlement and preserve the real carried cursor.
            self.trial.finish_grid_on_close(&mut proposal, true);
        }
        let before = WornCargoBefore {
            owner: &self.namespace,
            tag_generation: self.tag_generation,
            active_view: Some(&active),
            recipe_revision,
            expected_owner: &owner,
            player: &previous,
            grid: &self.grid,
            cargo: &self.cargo,
            cursor: &cursor,
        };
        let committed = commit_worn_cargo_trial(player, &save, &before, proposal);
        drop(save);
        let Some(paid) = committed else {
            if is_click {
                self.restore(&previous, &cursor);
            } else {
                // The client is already closing. Restore the shadow, but send
                // no obsolete extended-container packet after the close.
                assert!(
                    self.trial
                        .project(&previous, &self.grid, &self.cargo, &cursor)
                );
                self.trial.cancel_drag();
            }
            return false;
        };
        self.publish(player, &previous, paid);
        true
    }
}

impl ScreenHandler for WornCargoScreen {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn get_behaviour(&self) -> &ScreenHandlerBehaviour {
        self.trial.behaviour()
    }
    fn get_behaviour_mut(&mut self) -> &mut ScreenHandlerBehaviour {
        self.trial.behaviour_mut()
    }

    fn worn_cargo_session_token(&self) -> Option<[u8; 16]> {
        Some(self.token)
    }

    fn settle_worn_recipe_book(
        &mut self,
        player: &dyn InventoryPlayer,
        plan: WornRecipeBookPlan<'_>,
    ) -> bool {
        player
            .as_any()
            .downcast_ref::<Player>()
            .is_some_and(|player| self.settle_book_plan(player, plan))
    }

    fn can_use(&self, player: &dyn InventoryPlayer) -> bool {
        let Some(player) = player.as_any().downcast_ref::<Player>() else {
            return false;
        };
        if self.cancelled || !self.live(player) {
            return false;
        }
        let owner = player.inventory().get_stack(CHEST);
        owner.item_count == 1
            && owner.item.identifier().as_ref() == self.logical.as_str()
            && owner.are_equal(&self.owner_anchor)
            && owner_cargo_matches(&owner, &self.cargo)
    }

    fn allows_immediate_slot_click(&self) -> bool {
        false
    }

    fn is_slot_valid(&self, slot: i32) -> bool {
        // Only the real 73 native slots and ordinary outside/cursor forms.
        slot == -999 || slot == -1 || (0..73).contains(&slot)
    }

    fn worn_click_before(
        &self,
        player: &dyn InventoryPlayer,
        revision: i32,
    ) -> Option<WornClickBefore> {
        let player = player.as_any().downcast_ref::<Player>()?;
        let (actual, _) = self.current(player)?;
        if self.cancelled
            || revision != self.revision()
            || self.gesture_epoch == u64::MAX
            || !self.trial.matches_live_player(&actual)
        {
            return None;
        }
        let server = player.world().server.upgrade()?;
        Some(WornClickBefore {
            player: actual,
            grid: self.grid.clone(),
            cargo: self.cargo.clone(),
            cursor: self.cursor(),
            preview: self.result_preview()?,
            revision,
            recipe_revision: server.recipe_manager.recipe_revision()?,
            epoch: self.gesture_epoch,
        })
    }

    fn cancel(&mut self) {
        self.gesture_epoch = self.gesture_epoch.saturating_add(1);
        self.trial.cancel_drag();
        self.sync_state();
    }

    fn quick_move(&mut self, _: &dyn InventoryPlayer, _: i32) -> ItemStack {
        // Only the private native staged trial handles a real QuickMove.
        ItemStack::EMPTY.clone()
    }

    fn take_slot_action(&mut self) -> Option<MenuAction> {
        self.pending.take()
    }

    fn journaled_player_grid(&self) -> Option<Vec<ItemStack>> {
        Some(self.grid.clone())
    }

    fn take_unsettled_journaled_grid(&mut self) -> Option<Vec<ItemStack>> {
        // The actual owner/grid is closing. The core moves precisely these
        // physical ingredients to its previously existing recovery buffer.
        // The cargo shadow and result preview are not recovery resources.
        (self.closed && self.grid.iter().any(|stack| !stack.is_empty()))
            .then(|| std::mem::replace(&mut self.grid, empty(GRID)))
    }

    fn send_content_updates(&mut self) {
        if self.exited {
            self.trial.send_content_updates();
        } else if let Some(player) = self.actual.upgrade()
            && let Some((actual, _)) = self.current(&player)
        {
            self.trial.refresh_player(&actual);
            self.trial.send_content_updates();
        }
    }

    fn sync_state(&mut self) {
        if let Some(player) = self.actual.upgrade()
            && let Some((actual, _)) = self.current(&player)
        {
            self.trial.refresh_player(&actual);
        }
        self.trial.sync_state();
    }

    fn set_selected_bundle_item_index(&mut self, _: i32, _: i32) {
        // Do not mutate the shadow or bypass the owner journal. This
        // additional native bundle presentation action needs its own quote.
        self.sync_state();
    }

    fn on_slot_click(&mut self, _: i32, _: i32, _: SlotActionType, _: &dyn InventoryPlayer) {
        // No eventless direct path into an acknowledged physical owner.
        self.cancel();
    }

    fn on_worn_slot_click(
        &mut self,
        slot: i32,
        button: i32,
        action: SlotActionType,
        player: &dyn InventoryPlayer,
        before: &WornClickBefore,
    ) -> bool {
        let Some(player) = player.as_any().downcast_ref::<Player>() else {
            return false;
        };
        if self.cancelled || !self.is_slot_valid(slot) {
            return false;
        }
        let accepted = self.settle(player, Some((slot, button, action, before)));
        if accepted && self.exited {
            self.close_after_click();
        }
        accepted
    }

    fn on_closed(&mut self, player: &dyn InventoryPlayer) {
        if self.closed {
            return;
        }
        if !self.exited
            && let Some(player) = player.as_any().downcast_ref::<Player>()
        {
            // On a missing/stale payer or refused journal, core captures the
            // unchanged physical grid immediately after this close callback.
            self.settle(player, None);
        }
        self.closed = true;
    }
}

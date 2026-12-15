//! Wide storage clicks operate on logical slots and the existing trial player
//! and cursor. The shared view and world are published only after persistence.
#[allow(clippy::wildcard_imports)] // Child of screen.rs; shares its private types.
use super::*;

impl TrialScreen {
    #[allow(clippy::too_many_arguments)]
    #[expect(clippy::too_many_lines, reason = "one wide click transaction")]
    pub(super) fn wide_click(
        &mut self,
        slot: i32,
        button: i32,
        action: SlotActionType,
        player: &dyn InventoryPlayer,
        trial_player: &Arc<PlayerInventory>,
        wide: &mut WideState,
        effects: &mut Vec<SlotClickEffect>,
    ) {
        let index = usize::try_from(slot).ok();
        if index.is_some_and(|i| i >= self.behaviour.slots.len()) {
            return;
        }
        if action != SlotActionType::QuickCraft {
            self.wide_drag = None;
            self.behaviour.drag_slots.clear();
        }
        let cursor = Arc::clone(&self.behaviour.cursor_stack);
        match action {
            SlotActionType::QuickMove if matches!(button, 0 | 1) => {
                if let Some(i) = index {
                    self.wide_quick_move(i, player, wide);
                }
            }
            SlotActionType::QuickCraft => self.wide_drag(slot, button, player, wide),
            SlotActionType::PickupAll if button == 0 => {
                self.wide_pickup_all(player, wide, &mut lock(&cursor));
            }
            SlotActionType::Pickup
                if matches!(button, 0 | 1) && index.is_some_and(|i| i < self.count) =>
            {
                let Some(i) = index else { return };
                let native = &self.behaviour.slots[i];
                let mut cursor = lock(&cursor);
                let limit = wide.limit(i, &cursor);
                let stack = &mut wide.slots[i];
                let can_take = native.can_take_items(player);
                let can_insert = !cursor.is_empty() && native.can_insert(&cursor);
                if cursor.is_empty() {
                    if can_take {
                        let amount = if button == 0 {
                            stack.count()
                        } else {
                            stack.count().div_ceil(2)
                        };
                        *cursor = stack.take(amount);
                    }
                } else if stack.is_empty() || stack.matches(&cursor) {
                    if can_insert {
                        let amount = if button == 0 { cursor.item_count } else { 1 };
                        stack.insert(&mut cursor, amount, limit);
                    } else if can_take && stack.matches(&cursor) {
                        let room = cursor
                            .get_max_stack_size()
                            .saturating_sub(cursor.item_count);
                        let taken = stack.take(u32::from(room));
                        cursor.increment(taken.item_count);
                    }
                } else if can_take && can_insert {
                    stack.swap_native(&mut cursor, limit);
                }
            }
            SlotActionType::Swap
                if index.is_some_and(|i| i < self.count)
                    && ((0..9).contains(&button) || button == 40) =>
            {
                let Some(i) = index else { return };
                let native = &self.behaviour.slots[i];
                let mut held = trial_player.get_stack(button as usize);
                let limit = wide.limit(i, &held);
                let stack = &mut wide.slots[i];
                if held.is_empty() {
                    if native.can_take_items(player) {
                        held = stack.take(u32::MAX);
                    }
                } else if native.can_insert(&held) {
                    if stack.is_empty() {
                        let amount = held.item_count;
                        stack.insert(&mut held, amount, limit);
                    } else if native.can_take_items(player) {
                        stack.swap_native(&mut held, limit);
                    }
                }
                trial_player.set_stack(button as usize, held);
            }
            SlotActionType::Throw
                if index.is_some_and(|i| i < self.count) && matches!(button, 0 | 1) =>
            {
                let Some(i) = index else { return };
                if lock(&cursor).is_empty() && self.behaviour.slots[i].can_take_items(player) {
                    // One ordinary native drop per click, also for an oversized storage slot.
                    let dropped = wide.slots[i].take(if button == 0 { 1 } else { u32::MAX });
                    if !dropped.is_empty() {
                        effects.push(SlotClickEffect::Drop(dropped, true));
                    }
                }
            }
            SlotActionType::Clone if index.is_some_and(|i| i < self.count) => {
                let Some(i) = index else { return };
                let mut cursor = lock(&cursor);
                if player.has_infinite_materials() && cursor.is_empty() && !wide.slots[i].is_empty()
                {
                    let template = wide.slots[i].template();
                    *cursor = template.copy_with_count(template.get_max_stack_size());
                }
            }
            // No projected container stack may enter the native click algorithm.
            _ if index.is_none_or(|i| i >= self.count) => {
                self.on_slot_click_with_effects(
                    slot,
                    button,
                    action,
                    player,
                    &mut SlotClickEffects::Staged {
                        inventory: trial_player,
                        effects,
                    },
                );
            }
            _ => {}
        }
    }

    fn wide_quick_move(
        &mut self,
        index: usize,
        player: &dyn InventoryPlayer,
        wide: &mut WideState,
    ) {
        let source = Arc::clone(&self.behaviour.slots[index]);
        if !source.can_take_items(player) {
            return;
        }
        let count = self.count as i32;
        if index < self.count {
            let stack = &mut wide.slots[index];
            // At most one successful iteration per ordinary player slot plus
            // a final partial batch. Never loop proportional to the logical count.
            for _ in 0..=36 {
                let mut batch = stack.project();
                if batch.is_empty() {
                    break;
                }
                let before = batch.item_count;
                if !self.insert_item(&mut batch, count, count + 36, true) {
                    break;
                }
                let moved = before.saturating_sub(batch.item_count);
                if moved == 0 {
                    break;
                }
                let _ = stack.take(u32::from(moved));
            }
            return;
        }
        let mut stack = source.get_stack();
        if stack.is_empty() {
            return;
        }
        let original = stack.item_count;
        let route = (self.route)(&stack) & self.route_mask;
        // Matching destinations before empty slots, as for native quick moves.
        for empty in [false, true] {
            for i in 0..wide.slots.len() {
                if stack.is_empty() {
                    break;
                }
                let limit = wide.limit(i, &stack);
                let target = &mut wide.slots[i];
                if target.is_empty() == empty
                    && route & (1 << i) != 0
                    && self.behaviour.slots[i].can_insert(&stack)
                {
                    let amount = stack.item_count;
                    target.insert(&mut stack, amount, limit);
                }
            }
        }
        if stack.item_count == original && route & MENU_ROUTE_PLAYER_FALLBACK != 0 {
            if index < self.count + 27 {
                self.insert_item(&mut stack, count + 27, count + 36, false);
            } else {
                self.insert_item(&mut stack, count, count + 27, false);
            }
        }
        source.set_stack(if stack.is_empty() {
            ItemStack::EMPTY.clone()
        } else {
            stack
        });
    }

    fn wide_pickup_all(
        &self,
        player: &dyn InventoryPlayer,
        wide: &mut WideState,
        cursor: &mut ItemStack,
    ) {
        if cursor.is_empty() {
            return;
        }
        for (i, slot) in self.behaviour.slots.iter().enumerate() {
            let room = cursor
                .get_max_stack_size()
                .saturating_sub(cursor.item_count);
            if room == 0 {
                break;
            }
            if !slot.can_take_items(player) || !slot.allow_modification(player) {
                continue;
            }
            let taken = if i < self.count {
                if !wide.slots[i].matches(cursor) {
                    continue;
                }
                wide.slots[i].take(u32::from(room))
            } else {
                let stack = slot.get_stack();
                if !stack.are_items_and_components_equal(cursor) {
                    continue;
                }
                slot.safe_take(room, room, player)
            };
            cursor.increment(taken.item_count);
        }
    }

    #[allow(clippy::too_many_lines)] // One vanilla drag protocol state machine.
    fn wide_drag(
        &mut self,
        slot: i32,
        button: i32,
        player: &dyn InventoryPlayer,
        wide: &mut WideState,
    ) {
        let phase = button & 3;
        let mode = (button >> 2) & 3;
        let cursor_handle = Arc::clone(&self.behaviour.cursor_stack);
        let mut cursor = lock(&cursor_handle);
        if phase == 0 {
            self.behaviour.drag_slots.clear();
            self.wide_drag = (!cursor.is_empty()
                && (mode < 2 || mode == 2 && player.has_infinite_materials()))
            .then(|| (mode, cursor.clone()));
            return;
        }
        if self
            .wide_drag
            .as_ref()
            .is_none_or(|(saved_mode, saved)| *saved_mode != mode || !same_stack(saved, &cursor))
        {
            self.wide_drag = None;
            self.behaviour.drag_slots.clear();
            return;
        }
        if phase == 1 {
            let Ok(i) = usize::try_from(slot) else { return };
            let Some(target) = self.behaviour.slots.get(i) else {
                return;
            };
            if !target.can_insert(&cursor) {
                return;
            }
            let room = if i < self.count {
                let stack = &wide.slots[i];
                let limit = wide.limit(i, &cursor);
                (stack.is_empty() || stack.matches(&cursor))
                    && stack.count()
                        < if limit == 0 {
                            u32::from(cursor.get_max_stack_size())
                        } else {
                            limit
                        }
            } else {
                let stack = target.get_stack();
                (stack.is_empty() || stack.are_items_and_components_equal(&cursor))
                    && stack.item_count < target.get_max_item_count_for_stack(&cursor)
            };
            if room && !self.behaviour.drag_slots.contains(&(i as u32)) {
                self.behaviour.drag_slots.push(i as u32);
            }
            return;
        }
        let indices = std::mem::take(&mut self.behaviour.drag_slots);
        self.wide_drag = None;
        if phase != 2 || indices.is_empty() {
            return;
        }
        let amount = if mode == 0 {
            (usize::from(cursor.item_count) / indices.len()) as u8
        } else if mode == 1 {
            1
        } else {
            cursor.get_max_stack_size()
        };
        for i in indices.into_iter().map(|i| i as usize) {
            if cursor.is_empty() {
                break;
            }
            let Some(target) = self.behaviour.slots.get(i) else {
                continue;
            };
            if !target.can_insert(&cursor) {
                continue;
            }
            let mut offered = if mode == 2 {
                cursor.copy_with_count(amount)
            } else {
                cursor.clone()
            };
            if i < self.count {
                let limit = wide.limit(i, &offered);
                wide.slots[i].insert(&mut offered, amount, limit);
            } else {
                let mut stack = target.get_stack();
                if !stack.is_empty() && !stack.are_items_and_components_equal(&offered) {
                    continue;
                }
                let accepted = amount.min(offered.item_count).min(
                    target
                        .get_max_item_count_for_stack(&offered)
                        .saturating_sub(stack.item_count),
                );
                if accepted > 0 {
                    if stack.is_empty() {
                        stack = offered.copy_with_count(accepted);
                    } else {
                        stack.increment(accepted);
                    }
                    target.set_stack(stack);
                    offered.decrement(accepted);
                }
            }
            if mode != 2 {
                *cursor = offered;
            }
        }
    }
}

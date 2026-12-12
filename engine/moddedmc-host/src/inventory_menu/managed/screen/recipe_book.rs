//! Execute recipe placement with the same checkpoint and managed callback as a slot click.
use super::{
    InventoryPlayer, ItemStack, ManagedScreen, MenuTransfer, PlayerSnapshot, ScreenHandler, State,
    lock,
};
use crate::inventory_menu::recipe_book::{Layout, Recipe};

mod recipe_placement;
use recipe_placement::{Placement, current_batch, plan};

impl ManagedScreen {
    fn recipe_grid_valid(state: &State, layout: &Layout) -> bool {
        let count = state.stacks.len();
        let mut used = 0u64;
        if state.wide.is_some()
            || state.policies.iter().any(|&policy| policy != 0)
            || layout.result >= count
            || layout
                .container
                .is_some_and(|slot| slot >= count || slot == layout.result)
        {
            return false;
        }
        for &slot in &layout.inputs {
            if slot >= count
                || slot == layout.result
                || layout.container == Some(slot)
                || (used | state.controls) & (1 << slot) != 0
                || !state.access[slot].take
                || !state.access[slot].insert
            {
                return false;
            }
            used |= 1 << slot;
        }
        true
    }

    pub(in crate::inventory_menu) fn recipe_layout_valid(&self, layout: &Layout) -> bool {
        lock(&self.view)
            .as_ref()
            .is_some_and(|state| Self::recipe_grid_valid(state, layout))
    }

    fn recipe_plan(
        &self,
        layout: &Layout,
        recipe: &Recipe,
        inputs: &[ItemStack],
        player: &[ItemStack],
        batch: u8,
    ) -> Option<Placement> {
        plan(
            inputs,
            player,
            &recipe.ingredients,
            batch,
            &|index, stack, batch| {
                let slot = &self.inner.behaviour.slots[layout.inputs[index]];
                slot.can_insert(stack) && slot.get_max_item_count_for_stack(stack) >= batch
            },
        )
    }

    pub(in crate::inventory_menu) fn recipe_craftable(
        &self,
        layout: &Layout,
        recipe: &Recipe,
        player: &dyn InventoryPlayer,
    ) -> bool {
        if player.is_spectator() || !self.can_use(player) {
            return false;
        }
        let view = lock(&self.view);
        let Some(state) = view
            .as_ref()
            .filter(|state| Self::recipe_grid_valid(state, layout))
        else {
            return false;
        };
        let inputs = layout
            .inputs
            .iter()
            .map(|&i| state.stacks[i].clone())
            .collect::<Vec<_>>();
        let before = PlayerSnapshot::capture(&self.player_inventory);
        self.recipe_plan(layout, recipe, &inputs, before.main(), 1)
            .is_some()
    }

    pub(in crate::inventory_menu) fn place_managed_recipe(
        &mut self,
        layout: &Layout,
        recipe: &Recipe,
        all: bool,
        player: &dyn InventoryPlayer,
    ) -> bool {
        if player.is_spectator()
            || !self.can_use(player)
            || !lock(&self.inner.behaviour.cursor_stack).is_empty()
        {
            return false;
        }
        let mut view = lock(&self.view);
        let Some(state) = view
            .as_mut()
            .filter(|state| Self::recipe_grid_valid(state, layout))
        else {
            return false;
        };
        self.project(state);
        let inputs = layout
            .inputs
            .iter()
            .map(|&i| state.stacks[i].clone())
            .collect::<Vec<_>>();
        let before = PlayerSnapshot::capture(&self.player_inventory);
        let batch = current_batch(&inputs, &recipe.ingredients, recipe.shaped);
        let proposed = if all {
            (1..=99)
                .rev()
                .find_map(|count| self.recipe_plan(layout, recipe, &inputs, before.main(), count))
        } else {
            self.recipe_plan(
                layout,
                recipe,
                &inputs,
                before.main(),
                batch.unwrap_or(0).saturating_add(1),
            )
        };
        let Some(proposed) = proposed else {
            return false;
        };
        let mut next = state.stacks.clone();
        for (&index, stack) in layout.inputs.iter().zip(proposed.input) {
            next[index] = stack;
        }
        before.project(&self.trial_player);
        self.trial_player
            .main_inventory
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone_from_slice(&proposed.player);
        let after = PlayerSnapshot::capture(&self.trial_player);
        if super::same_stacks(&state.stacks, &next) && before.same_state(&after) {
            return true;
        }
        let cursor = ItemStack::EMPTY.clone();
        let save = player.prepare_menu_save(&cursor);
        let mut effects = Vec::new();
        after.record_equipment_changes(&before, &self.player_inventory, &mut effects);
        let committed = after.commit(&self.player_inventory, &before, |after| {
            (self.persist)(
                player,
                &MenuTransfer {
                    before_container: &state.stacks,
                    after_container: &next,
                    overflow: &[],
                    before_player: &before,
                    after_player: after,
                    before_cursor: &cursor,
                    after_cursor: &cursor,
                    drops: &[],
                    player_save: save.as_ref(),
                },
                None,
                super::Operation::Edit { converted: None },
            )
        });
        if committed {
            state.stacks = next;
            self.inner.wide_drag = None;
            self.inner.behaviour.drag_slots.clear();
        }
        drop(view);
        if committed {
            for effect in effects {
                effect.apply(player);
            }
            self.send_content_updates();
        } else {
            self.refresh();
            self.inner.sync_state();
        }
        committed
    }
}

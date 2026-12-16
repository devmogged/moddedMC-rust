//! Sophisticated Core's crafting matrix consumes the chosen recipe's original
//! cells. Refill skips any cell that returns a container or a changed tool.
use std::sync::Arc;

use moddedmc_api::{
    content::World,
    crafting::{self, RecipeMatch},
};

use super::{
    API, Compound, Inventory, State, amount, bytes, count, decode_stack, player_insert, same_item,
};

#[derive(Clone, Default)]
pub(super) struct Recipes {
    matches: Arc<[RecipeMatch]>,
    index: usize,
}

fn images(state: &State) -> Option<Vec<Vec<u8>>> {
    state
        .inputs
        .iter()
        .map(|cell| match cell {
            None => Some(Vec::new()),
            Some(stack) => bytes(stack),
        })
        .collect()
}

fn same_recipe(a: &RecipeMatch, b: &RecipeMatch) -> bool {
    a.id == b.id && a.serializer == b.serializer && a.result == b.result
}

impl Recipes {
    pub(super) fn selected(&self) -> Option<&RecipeMatch> {
        self.matches.get(self.index)
    }

    pub(super) fn has_alternates(&self) -> bool {
        self.matches.len() > 1
    }

    pub(super) fn cycle(&mut self, forward: bool) -> Option<()> {
        if !self.has_alternates() {
            return None;
        }
        let len = self.matches.len();
        self.index = (self.index + if forward { 1 } else { len - 1 }) % len;
        Some(())
    }

    pub(super) fn update(&mut self, world: World<'_>, state: &State) -> Option<()> {
        if state.inputs.iter().all(Option::is_none) {
            *self = Self::default();
            return Some(());
        }
        let choices = crafting::require().ok()?.enumerate_recipes(
            world,
            3,
            3,
            &images(state)?,
            crafting::MAX_CRAFTING_CHOICES,
        )?;
        self.index = self
            .selected()
            .and_then(|old| choices.matches.iter().position(|new| same_recipe(old, new)))
            .unwrap_or_default();
        self.matches = choices.matches.into();
        Some(())
    }

    // All arguments are candidates. The caller publishes them together only
    // after every remainder and the complete result have found a destination.
    pub(super) fn consume(
        &self,
        world: World<'_>,
        state: &mut State,
        inventory: &mut Inventory,
        player: &mut [Vec<u8>],
    ) -> Option<()> {
        let selected = self.selected()?;
        let grid = images(state)?;
        let api = crafting::require().ok()?;
        let placement = if selected.id.is_some() {
            api.match_selected_placement(world, 3, 3, &grid, selected)?
        } else {
            // An unnamed built-in is only safe as the matching default.
            let first = api.match_placement(world, 3, 3, &grid)?;
            if !same_recipe(selected, &first.recipe) {
                return None;
            }
            first
        };
        for (cell, placed) in state.inputs.iter_mut().zip(placement.cells) {
            let Some(input) = cell.as_ref() else { continue };
            if state.refill && placed.remainder.is_none() && refill(inventory, player, input)? {
                continue;
            }
            let n = count(input)?;
            *cell = if n == 1 {
                None
            } else {
                Some(amount(input, n - 1)?)
            };
            if let Some(raw) = placed.remainder {
                let returned = decode_stack(&raw)?;
                let limit = API.get()?.stacks.info(&raw)?.max_count;
                match cell {
                    None if count(&returned)? <= limit => *cell = Some(returned),
                    Some(left)
                        if same_item(left, &returned)
                            && count(left)?.checked_add(count(&returned)?)? <= limit =>
                    {
                        *left = amount(left, count(left)? + count(&returned)?)?;
                    }
                    _ => player_insert(player, &returned, limit)?,
                }
            }
        }
        Some(())
    }
}

fn refill(inventory: &mut Inventory, player: &mut [Vec<u8>], input: &Compound) -> Option<bool> {
    if inventory.count_matching(input) > 0 {
        return inventory.debit_matching(input, 1).then_some(true);
    }
    for raw in player.iter_mut().filter(|stack| !stack.is_empty()) {
        let item = decode_stack(raw)?;
        if same_item(&item, input) {
            let n = count(&item)?;
            *raw = if n == 1 {
                Vec::new()
            } else {
                bytes(&amount(&item, n - 1)?)?
            };
            return Some(true);
        }
    }
    Some(false)
}

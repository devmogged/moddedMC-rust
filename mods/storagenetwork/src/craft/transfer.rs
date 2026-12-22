//! RequestRecipeTransferHandler and RecipeMessage for both crafting views.
use super::{
    API, Api, CraftState, GRIDS, Grid, MAIN, OPERATIONS, Player, RUNTIME, Runtime, Stack, World,
    clear, commit_archive, comparator, images, inventory, live, managed_recipe_transfer::Recipe,
    parse_cells, player_inventory, read, redraw, same_stack, slot_edits, still_valid, uuid_key,
};

pub(super) fn submit(world: World<'_>, player: &Player<'_>, id: u64, recipe: Recipe<'_>) {
    let (Some(api), Some(grid_api), Ok(_guard)) = (
        RUNTIME.get().copied(),
        API.get().copied(),
        OPERATIONS.lock(),
    ) else {
        return;
    };
    let Some(mut grid) = GRIDS.lock().ok().and_then(|grids| grids.get(&id).cloned()) else {
        return;
    };
    if grid.pending_craft.is_some()
        || !still_valid(api, player, world, &grid)
        || grid
            .remote
            .as_ref()
            .is_some_and(|remote| !remote.present(player))
        || player
            .with_entity_context(|_, entity| grid_api.mobs.uuid(entity))
            .flatten()
            != Some(grid.uuid)
    {
        return;
    }
    let Some((_, archive)) = read(grid_api, world) else {
        return;
    };
    if archive
        .cells(grid.uuid)
        .iter()
        .zip(&grid.shown)
        .all(|(saved, shown)| same_stack(saved.as_deref(), shown.as_deref()))
    {
        // Partial inserts stay in their cells. A transfer never overwrites them.
        clear(api, grid_api, world, &grid, None);
        grid.selected_recipe = Some(recipe.id.to_owned());
        fill(api, grid_api, world, player, &grid, recipe);
    }
    redraw(world, id, grid);
}

fn fill(
    api: Runtime,
    grid_api: Api,
    world: World<'_>,
    player: &Player<'_>,
    grid: &Grid,
    recipe: Recipe<'_>,
) -> Option<()> {
    let net = grid.network(api, world)?;
    let (bytes, archive) = read(grid_api, world)?;
    let mut state = CraftState {
        matrix: parse_cells(&archive.cells(grid.uuid))?,
        archive,
        bytes,
        owner: uuid_key(grid.uuid),
    };
    let (snapshot, mut slots) = player_inventory(grid_api, player)?;
    if !snapshot.cursor.is_empty() {
        return None;
    }
    let mut entries = inventory::linked_list(&live(api, world), &net)?;
    let mut paid_by_player = Vec::new();
    let mut extracted = false;
    // RequestRecipeTransferHandler caps each ordered ingredient independently.
    let max_alternatives = crate::settings::active().recipe_max_alternatives;
    for (cell, alternatives) in recipe.cells.into_iter().enumerate() {
        if state.matrix[cell].is_some() {
            continue;
        }
        for id in alternatives.into_iter().take(max_alternatives) {
            let sample = Stack::parse(&crate::indicator(id)?)?;
            if let Some(slot) = slots[..MAIN]
                .iter_mut()
                .find(|slot| slot.as_ref().is_some_and(|stack| stack.same_item(&sample)))
            {
                let stack = slot.as_ref()?;
                *slot = if stack.count == 1 {
                    None
                } else {
                    Some(Stack::parse(&stack.with_count(stack.count - 1)?)?)
                };
                paid_by_player.push((cell, sample));
                break;
            }
            if entries.iter_mut().any(|entry| {
                entry.item.same_item(&sample)
                    && state.take_network(api, grid_api, world, cell, entry)
            }) {
                extracted = true;
                break;
            }
        }
    }
    if extracted {
        comparator::mark_root(&net.root);
    }
    // Keep planned player credits out of the archive until their matching
    // inventory debits can commit in the very same transaction.
    if !paid_by_player.is_empty() {
        for (cell, item) in paid_by_player {
            state.matrix[cell] = Some(item);
        }
        let replacement = state.encode()?;
        let after = images(&slots);
        let edits = slot_edits(&after, &snapshot.slots);
        commit_archive(
            grid_api,
            player,
            state.bytes.as_deref(),
            &replacement,
            &edits,
            None,
        )
        .then_some(())?;
    }
    Some(())
}

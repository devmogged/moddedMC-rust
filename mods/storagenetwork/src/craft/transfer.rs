//! RequestRecipeTransferHandler and RecipeMessage for both crafting views.
use super::{
    API, Api, CraftAction, CraftState, GRIDS, Grid, MAIN, OPERATIONS, Player, RUNTIME, Runtime,
    Stack, World, clear, commit_archive, comparator, images, inventory, live,
    managed_recipe_transfer::Recipe, parse_cells, player_inventory, queue_action, read, same_stack,
    slot_edits, still_valid, uuid_key,
};

use moddedmc_api::player_transactions::InventorySnapshot;

type Inventory = (InventorySnapshot, Vec<Option<Stack>>);

#[derive(Clone)]
pub(super) struct QueuedRecipe {
    id: String,
    cells: [Vec<String>; 9],
    tick: u64,
}

pub(super) fn submit(world: World<'_>, player: &Player<'_>, id: u64, recipe: Recipe<'_>) {
    let (Some(api), Some(grid_api), Ok(_guard)) = (
        RUNTIME.get().copied(),
        API.get().copied(),
        OPERATIONS.lock(),
    ) else {
        return;
    };
    let Some(grid) = GRIDS.lock().ok().and_then(|grids| grids.get(&id).cloned()) else {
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
    // The host already resolved the recipe. Keep only the released per-cell
    // alternative cap; the ingredient strings are borrowed by this callback.
    let cap = crate::settings::active().recipe_max_alternatives;
    queue_action(
        id,
        CraftAction::Recipe(QueuedRecipe {
            id: recipe.id.to_owned(),
            cells: recipe
                .cells
                .map(|cell| cell.into_iter().take(cap).map(str::to_owned).collect()),
            tick: moddedmc_api::tick_count(),
        }),
    );
}

/// Recipe selection, Clear and refill use the same provider-owned serial
/// tick. The player and their exact live menu are checked by the tick caller.
pub(super) fn settle(
    api: Runtime,
    grid_api: Api,
    source: World<'_>,
    player: &Player<'_>,
    grid: &mut Grid,
    recipe: QueuedRecipe,
) {
    if moddedmc_api::tick_count().saturating_sub(recipe.tick) > 4 {
        return;
    }
    let Some((_, archive)) = read(grid_api, source) else {
        return;
    };
    if archive
        .cells(grid.uuid)
        .iter()
        .zip(&grid.shown)
        .all(|(saved, shown)| same_stack(saved.as_deref(), shown.as_deref()))
    {
        // The host checked the cursor before dispatch. It can change before
        // this source tick, so recheck it before returning any existing cell.
        let Some(inventory) =
            player_inventory(grid_api, player).filter(|(snapshot, _)| snapshot.cursor.is_empty())
        else {
            return;
        };
        // Partial inserts stay in their cells. A transfer never overwrites them.
        clear(api, grid_api, source, grid, None);
        grid.selected_recipe = Some(recipe.id);
        fill(api, grid_api, source, player, grid, recipe.cells, inventory);
    }
}

fn fill(
    api: Runtime,
    grid_api: Api,
    world: World<'_>,
    player: &Player<'_>,
    grid: &Grid,
    cells: [Vec<String>; 9],
    (snapshot, mut slots): Inventory,
) -> Option<()> {
    let net = grid.network(api, world)?;
    let (bytes, archive) = read(grid_api, world)?;
    let mut state = CraftState {
        matrix: parse_cells(&archive.cells(grid.uuid))?,
        archive,
        bytes,
        owner: uuid_key(grid.uuid),
    };
    let mut entries = inventory::terminal_list(&live(api, world), &net)?;
    let mut paid_by_player = Vec::new();
    let mut extracted = false;
    for (cell, alternatives) in cells.into_iter().enumerate() {
        if state.matrix[cell].is_some() {
            continue;
        }
        for id in alternatives {
            let sample = Stack::parse(&crate::indicator(&id)?)?;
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

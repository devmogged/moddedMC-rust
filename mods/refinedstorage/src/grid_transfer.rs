//! RecipeMatrixContainer and PatternGridBlockEntity crafting recipe transfers.
use crate::{
    CRAFT_STACK, Network, OPERATIONS, Player, RUNTIME, Role, Runtime, SESSIONS, Session, Stack,
    ViewMode,
    craft::Pattern,
    graph, grid_search,
    item_exchange::{Change, ExternalSlots},
    manager, matching_recipes, matrix, matrix_menu, pattern_layout, patterns,
    player_storage::HeldDebit,
    processing,
    security_manager::{self, Permission},
    settings::{Compound, Settings},
    show_view, special, storage_policy, stored,
    transfer::{self, Provider},
};
use moddedmc_api::{
    Pos,
    containers::CatalogueView,
    content::{EntitySnapshot, World},
    inventory_menu::Action,
    managed_recipe_transfer::Recipe,
    multi_entity_cas::Participant,
};
use std::{cmp::Reverse, collections::HashMap};

pub(super) fn submit(world: World<'_>, player: &Player<'_>, id: u64, recipe: Recipe<'_>) {
    let (Some(api), Ok(_guard)) = (RUNTIME.get().copied(), OPERATIONS.lock()) else {
        return;
    };
    let Some(session) = SESSIONS.lock().ok().and_then(|all| all.get(&id).cloned()) else {
        return;
    };
    let Some(grid) = session.grid.as_ref() else {
        return;
    };
    let Some(before) = grid_search::current(api, world, player, &session) else {
        return;
    };
    let Ok(net) = graph(api, world, session.site) else {
        return;
    };
    let view = Transfer {
        api,
        world,
        player,
        net: &net,
        site: session.site,
    };
    match session.role {
        Role::CraftingGrid => {
            if session.matrix.as_ref().is_none_or(|saved| {
                !matrix::decode(&before.nbt).is_some_and(|(current, _)| current.same(saved))
            }) {
                return;
            }
            view.fill(before, recipe);
            // Refresh even on partial progress. Every committed cell is real.
            matrix_menu::refresh(api, world, &session.dimension, session.site, true);
            return;
        }
        Role::PatternGrid => {
            if view.ghost(&before, recipe).is_none() {
                return;
            }
        }
        _ => return,
    }
    // Pattern type, available actions and result controls can all change.
    show_view(
        player,
        world,
        session.site,
        session.page,
        session.opened,
        ViewMode::GridSearch(&grid.query),
    );
}

struct Transfer<'a, 'w> {
    api: Runtime,
    world: World<'w>,
    player: &'a Player<'a>,
    net: &'a Network,
    site: Pos,
}

// ResourceSorters takes one snapshot after clearing. The same order applies
// to repeated ingredients even as the current transfer spends that stock.
#[derive(Default)]
struct Available {
    total: u64,
    stored: u64,
    slots: Vec<(u32, Stack)>,
}

type Counts<'a> = HashMap<&'a str, Available>;

fn add(counts: &mut Counts<'_>, item: &Stack, count: u64) {
    if let Some(value) = counts.get_mut(item.id.as_str())
        && item.plain()
    {
        value.total = value.total.saturating_add(count);
    }
}

impl Transfer<'_, '_> {
    fn rank<'a>(&self, recipe: &mut Recipe<'a>, ghost: bool) -> Option<Counts<'a>> {
        let mut counts: Counts<'a> = recipe
            .cells
            .iter()
            .flatten()
            .map(|&name| (name, Available::default()))
            .collect();
        stored(self.api, self.world, self.net, |item, amount| {
            add(&mut counts, item, amount);
            true
        })?;
        for value in counts.values_mut() {
            value.stored = value.total;
        }
        self.player.with_entity_context(|_, entity| {
            for slot in 0..41 {
                let Some(raw) = entity.player_inventory_stack(slot) else {
                    continue;
                };
                let Some(item) = Stack::parse(&raw) else {
                    continue;
                };
                if item.id == "refinedstorage:pattern"
                    && let Some(pattern) = manager::read_pattern(&raw)
                    && let Some(layout) = pattern_layout(self.api, self.world, &pattern)
                {
                    for (output, amount) in layout.outputs {
                        add(&mut counts, &output.0, amount);
                    }
                }
                if let Some(value) = counts.get_mut(item.id.as_str())
                    && item.plain()
                {
                    value.total = value.total.saturating_add(u64::from(item.count));
                    value.slots.push((slot, item));
                }
            }
        })?;
        if ghost {
            for layout in patterns(self.api, self.world, self.net, true).layouts {
                for (output, amount) in layout.outputs {
                    add(&mut counts, &output.0, amount);
                }
            }
        }
        for cell in &mut recipe.cells {
            cell.sort_by_key(|id| Reverse(counts[id].total));
        }
        Some(counts)
    }

    fn select(&self, pattern: &mut Pattern, id: &str) -> bool {
        if let Some(choices) = matching_recipes(self.api.crafting, self.world, pattern)
            && let Some(selected) = choices
                .iter()
                .find(|recipe| recipe.id.as_deref() == Some(id))
        {
            return pattern.remember_recipe(selected);
        }
        false
    }

    // The Pattern Grid can record an unavailable resource. Never debit a real
    // slot, and persist the switch out of processing or smithing in the same edit.
    fn ghost(&self, before: &EntitySnapshot, mut recipe: Recipe<'_>) -> Option<()> {
        self.rank(&mut recipe, true)?;
        let mut root: Compound = fastnbt::from_bytes(&before.nbt).ok()?;
        let mut pattern = Pattern::decode(&root)?;
        pattern.clear();
        for (index, cell) in recipe.cells.iter().enumerate() {
            if let Some(id) = cell.first() {
                pattern.set(index, Some(&Stack::of(id)?)).then_some(())?;
            }
        }
        self.select(&mut pattern, recipe.id);
        pattern.encode(&mut root)?;
        let mut processing = processing::Editor::decode(&root)?;
        processing.enabled = false;
        processing.selected = None;
        processing.encode(&mut root)?;
        let mut editor = special::Editor::decode(&root)?;
        editor.pattern_type = special::PatternType::Crafting;
        editor.encode(&mut root)?;
        let after = fastnbt::to_bytes(&root).ok()?;
        self.world
            .compare_entity(self.site, before, &after)
            .then_some(())
    }

    fn allowed(&self, permission: Permission) -> bool {
        security_manager::allowed(self.api, self.world, self.site, self.player, permission)
    }

    fn fill(&self, before: EntitySnapshot, mut recipe: Recipe<'_>) -> Option<()> {
        let mut grid = Grid::new(before)?;
        let targets = storage_policy::targets(self.api, self.world, self.net, false)?;
        let external = transfer::external_connections(self.world, self.net);
        if !grid.matrix.is_empty() {
            self.clear(&mut grid, &transfer::providers(&external, &targets, true))?;
            if !grid.matrix.is_empty() {
                return None;
            }
        }
        let mut counts = self.rank(&mut recipe, false)?;
        let sources = transfer::providers(&external, &targets, false);
        let extract = self.allowed(Permission::Extract);
        for (index, alternatives) in recipe.cells.iter().enumerate() {
            for &id in alternatives {
                let available = counts.get_mut(id)?;
                if extract && available.stored != 0 {
                    let sample = Stack::of(id)?;
                    if self.exchange(&mut grid, &sources, index, &sample, false)? {
                        available.stored -= 1;
                        break;
                    }
                    available.stored = 0;
                }
                if let Some((slot, item)) =
                    available.slots.iter_mut().find(|(_, item)| item.count > 0)
                {
                    let one = Stack::of(id)?;
                    grid.matrix.items[index] = Some(one);
                    let replacement = matrix::replacement(&grid.before, &grid.matrix)?;
                    self.player.with_entity_context(|world, entity| {
                        let mut debit = HeldDebit::from_inventory_slot(entity, world, *slot, item)?;
                        debit
                            .commit(self.api, self.site, &grid.before, &replacement, 1)
                            .then_some(())
                    })??;
                    grid.before.nbt = replacement;
                    item.count -= 1;
                    break;
                }
            }
        }
        // The normal matrix matcher still authorizes every result. Remember
        // the exact choice only if the fully paid matrix really matches.
        let mut root: Compound = fastnbt::from_bytes(&grid.before.nbt).ok()?;
        let mut pattern = Pattern::decode(&root)?;
        self.select(&mut pattern, recipe.id).then_some(())?;
        pattern.encode(&mut root)?;
        let bytes = fastnbt::to_bytes(&root).ok()?;
        self.world
            .compare_entity(self.site, &grid.before, &bytes)
            .then_some(())
    }

    fn clear(&self, grid: &mut Grid, targets: &[Provider<'_>]) -> Option<()> {
        self.allowed(Permission::Insert).then_some(())?;
        for index in 0..matrix::SLOTS {
            if let Some(item) = grid.matrix.items[index].clone() {
                self.exchange(grid, targets, index, &item, true)?;
            }
        }
        Some(())
    }

    // A rejected preimage stops the transfer. A provider without stock or
    // space simply gives the next provider its turn.
    fn exchange(
        &self,
        grid: &mut Grid,
        providers: &[Provider<'_>],
        index: usize,
        item: &Stack,
        insert: bool,
    ) -> Option<bool> {
        let mut remaining = item.count;
        let mut apply = |change: Change<'_>, moved: u32, rest: u32| {
            let left = rest.checked_sub(moved)?;
            grid.matrix.items[index] = if !insert {
                Some(item.clone())
            } else if left == 0 {
                None
            } else {
                Some(Stack::parse(&item.with_count(left)?)?)
            };
            let replacement = matrix::with_pattern(&grid.before, &grid.matrix, &grid.pattern)?;
            let other = Participant {
                position: self.site,
                expected: &grid.before,
                replacement: &replacement,
            };
            change.commit(self.api, self.world, other).then_some(())?;
            grid.before.nbt = replacement;
            Some(left)
        };
        for provider in providers {
            match provider {
                Provider::Digital(target) => {
                    let Some((before, replacement, moved)) = target.prepare_move_as(
                        self.world,
                        item,
                        remaining,
                        insert,
                        Some(self.player.name()),
                    ) else {
                        continue;
                    };
                    let change = Change::Entity {
                        site: target.site,
                        before,
                        replacement,
                    };
                    remaining = apply(change, moved.accepted, remaining)?;
                }
                Provider::Physical(endpoint, policy) => {
                    if endpoint.pos == self.site {
                        continue;
                    }
                    let Some(slots) = ExternalSlots::open(self.api, self.world, *endpoint) else {
                        continue;
                    };
                    for slot in 0..slots.size {
                        let Some((_, moved, change)) =
                            slots.plan(slot, policy, item, remaining, insert, false)
                        else {
                            continue;
                        };
                        remaining = apply(change, moved, remaining)?;
                        if remaining == 0 {
                            break;
                        }
                    }
                }
            }
            if remaining == 0 {
                break;
            }
        }
        Some(remaining != item.count)
    }
}

struct Grid {
    before: EntitySnapshot,
    matrix: matrix::Matrix,
    pattern: Pattern,
}

impl Grid {
    fn new(before: EntitySnapshot) -> Option<Self> {
        let (matrix, pattern) = matrix::decode(&before.nbt)?;
        Some(Self {
            before,
            matrix,
            pattern,
        })
    }
}

/// CraftingGridResultSlot.onTake and onQuickCraft. Pay each complete recipe
/// before refilling its empty cells. A crash between these decisions can leave
/// a space in the grid, but cannot spend a network item without its credit.
pub(super) fn craft(
    api: Runtime,
    ctx: &Action<'_>,
    session: &Session,
    before: EntitySnapshot,
) -> bool {
    let world = ctx.world;
    let site = session.site;
    let (Some(mut grid), Some(cursor), Ok(net)) = (
        Grid::new(before),
        api.cursor.get(&ctx.player, api.matrix_kind, ctx.inventory),
        graph(api, world, site),
    ) else {
        return false;
    };
    if !session
        .matrix
        .as_ref()
        .is_some_and(|shown| shown.same(&grid.matrix))
    {
        matrix_menu::queue(&session.dimension, site);
        return false;
    }
    let view = Transfer {
        api,
        world,
        player: &ctx.player,
        net: &net,
        site,
    };
    let targets = storage_policy::targets(api, world, &net, false).unwrap_or_default();
    let external = transfer::external_connections(world, &net);
    let sources = if view.allowed(Permission::Extract) {
        transfer::providers(&external, &targets, false)
    } else {
        Vec::new()
    };
    let to_inventory = ctx.tag == CRAFT_STACK || ctx.quick_move;
    let menu = CatalogueView {
        player: &ctx.player,
        menu: (api.matrix_kind, ctx.inventory),
        cursor: &cursor,
    };
    let mut first: Option<Stack> = None;
    let mut crafted = 0;
    let mut limit = 1;
    while crafted < limit {
        let Some(choices) = matching_recipes(api.crafting, world, &grid.pattern) else {
            break;
        };
        let Some(selected) = grid.pattern.selected_recipe(&choices) else {
            break;
        };
        let Some(result) = Stack::parse(&selected.result) else {
            break;
        };
        if let Some(original) = &first {
            if !original.same_item(&result) {
                break;
            }
        } else if to_inventory {
            let Some(info) = api.stacks.info(&result.raw) else {
                break;
            };
            limit = info.max_count;
            first = Some(result.clone());
        }
        let Some(remainders) = grid
            .pattern
            .placement(api.crafting, world, selected)
            .and_then(|placement| Pattern::placement_remainders(&placement))
        else {
            break;
        };
        let mut extra = Vec::new();
        let Some(refills) = grid.matrix.take(&remainders, &mut extra) else {
            break;
        };
        let Some(replacement) = matrix::with_pattern(&grid.before, &grid.matrix, &grid.pattern)
        else {
            break;
        };
        let source = Participant {
            position: site,
            expected: &grid.before,
            replacement: &replacement,
        };
        let extra: Vec<_> = extra.iter().map(|stack| stack.raw.as_slice()).collect();
        if !api.result_transfer.withdraw_result(
            world,
            menu,
            source,
            &result.raw,
            to_inventory,
            &extra,
        ) {
            break;
        }
        crafted += result.count;
        grid.before.nbt = replacement;
        for (index, item) in refills {
            if view
                .exchange(&mut grid, &sources, index, &item, false)
                .is_none()
            {
                return true;
            }
        }
        grid.matrix.sync(&mut grid.pattern);
    }
    crafted != 0
}

/// CraftingGridBlockEntity.clearMatrix(false) leaves refused items in the matrix.
pub(super) fn clear(api: Runtime, world: World<'_>, site: Pos, player: &Player<'_>) -> bool {
    let (Ok(net), Some(before)) = (graph(api, world, site), world.entity_snapshot(site)) else {
        return false;
    };
    let Some(mut grid) = Grid::new(before) else {
        return false;
    };
    let Some(targets) = storage_policy::targets(api, world, &net, true) else {
        return false;
    };
    let external = transfer::external_connections(world, &net);
    let view = Transfer {
        api,
        world,
        site,
        player,
        net: &net,
    };
    let previous = grid.matrix.clone();
    view.clear(&mut grid, &transfer::providers(&external, &targets, true));
    !previous.same(&grid.matrix)
}

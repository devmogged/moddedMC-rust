//! RecipeMatrixContainer and PatternGridBlockEntity crafting recipe transfers.
use crate::{
    CRAFT_STACK, Network, OPERATIONS, Player, RUNTIME, Role, Runtime, SESSIONS, Session, Stack,
    ViewMode,
    craft::Pattern,
    grid_search,
    item_exchange::{self, Change, Route},
    manager, matching_recipes, matrix, matrix_menu, pattern_layout, patterns,
    player_storage::HeldDebit,
    processing,
    security_manager::{self, Permission},
    settings::{Compound, Settings},
    show_view, special, storage_policy, stored,
    transfer::{self, Provider},
    with_grid_network,
};
use moddedmc_api::{
    Pos,
    containers::{self, CatalogueView, LinkedItemEnd},
    content::{EntitySnapshot, World},
    inventory_menu::Action,
    managed_recipe_transfer::Recipe,
    multi_entity_cas::Participant,
};
use std::{cmp::Reverse, collections::HashMap};

/// Normal Crafting buttons run synchronously unless their actual distant
/// provider needs the established owner-tick snapshot scope used by a Grid.
pub(super) fn linked_sided_action(api: Runtime, world: World<'_>, session: &Session) -> bool {
    let Some(link) = session.wired_grid else {
        return false;
    };
    containers::require_snapshot_item_plans().is_ok()
        && crate::bridge::with_wired_grid(api, world, session.site, Some(link), |source, net, _| {
            Some(!linked_external(world, source, net, false).is_empty())
        }) == Some(true)
}

fn linked_external(
    local: World<'_>,
    source: World<'_>,
    net: &Network,
    insert: bool,
) -> Vec<(transfer::Endpoint, transfer::External)> {
    if local.dimension_id() == source.dimension_id() {
        Vec::new()
    } else {
        transfer::external_connections(source, net, insert)
    }
}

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
    with_grid_network(
        api,
        world,
        session.site,
        session.wired_grid,
        |source, net| {
            let view = Transfer {
                api,
                world,
                source,
                player,
                net,
                site: session.site,
                wired: session.wired_grid,
            };
            if !view.allowed(Permission::Open) {
                return None;
            }
            match session.role {
                Role::CraftingGrid => {
                    if session.matrix.as_ref().is_none_or(|saved| {
                        !matrix::decode(&before.nbt).is_some_and(|(current, _)| current.same(saved))
                    }) {
                        return None;
                    }
                    view.fill(before, recipe);
                    // Refresh even on partial progress. Every committed cell is real.
                    matrix_menu::refresh(api, world, &session.dimension, session.site, true);
                    return Some(());
                }
                Role::PatternGrid => view.ghost(&before, recipe)?,
                _ => return None,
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
            Some(())
        },
    );
}

struct Transfer<'a, 'local, 'source> {
    api: Runtime,
    world: World<'local>,
    source: World<'source>,
    player: &'a Player<'a>,
    net: &'a Network,
    site: Pos,
    wired: Option<crate::bridge::WiredGrid>,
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

impl Transfer<'_, '_, '_> {
    fn rank<'a>(&self, recipe: &mut Recipe<'a>, ghost: bool) -> Option<Counts<'a>> {
        let mut counts: Counts<'a> = recipe
            .cells
            .iter()
            .flatten()
            .map(|&name| (name, Available::default()))
            .collect();
        if let Some(wired) = self.wired {
            for target in self
                .targets(false)?
                .iter()
                .filter(|target| !target.is_interface())
            {
                for record in target.records(self.source)? {
                    add(&mut counts, &record.sample, record.count);
                }
            }
            for remote in wired.receiver_targets(self.api)? {
                for record in remote.target.records(self.world)? {
                    add(&mut counts, &record.sample, record.count);
                }
            }
            for (endpoint, policy) in linked_external(self.world, self.source, self.net, false) {
                item_exchange::foreign_stock(self.api, self.source, endpoint, &policy, |item| {
                    add(&mut counts, item, u64::from(item.count));
                    Some(())
                })?;
            }
        } else {
            stored(self.api, self.source, self.net, |item, amount| {
                add(&mut counts, item, amount);
                true
            })?;
        }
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
                        if let Some(item) = output.item() {
                            add(&mut counts, item, amount);
                        }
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
                    if let Some(item) = output.item() {
                        add(&mut counts, item, amount);
                    }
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
        let site = self.wired.map_or(self.site, |_| self.net.controller);
        security_manager::allowed(self.api, self.source, site, self.player, Permission::Open)
            && security_manager::allowed(self.api, self.source, site, self.player, permission)
    }

    fn targets(&self, insert: bool) -> Option<Vec<storage_policy::Target>> {
        storage_policy::targets(self.api, self.source, self.net, insert)
    }

    fn external(&self, insert: bool) -> Vec<(transfer::Endpoint, transfer::External)> {
        // The linked matrix uses its own pure sided path.
        // Never invoke a remote legacy handler to fill or clear it.
        if self.wired.is_some() {
            Vec::new()
        } else {
            transfer::external_connections(self.world, self.net, insert)
        }
    }

    fn fill(&self, before: EntitySnapshot, mut recipe: Recipe<'_>) -> Option<()> {
        let mut grid = Grid::new(before)?;
        let targets = self.targets(false)?;
        let external = self.external(false);
        if !grid.matrix.is_empty() {
            let returns = self.targets(true)?;
            let destinations = self.external(true);
            self.clear(
                &mut grid,
                &transfer::providers(&destinations, &returns, true),
            )?;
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
        if self.wired.is_some() {
            return self.linked_exchange(grid, index, item, insert);
        }
        let route = Route {
            api: self.api,
            world: self.world,
            actor: self.player.name(),
            skip: Some(self.site),
            providers,
            insert,
        };
        let mut changed = false;
        route.apply(item, item.count, |change, _, left| {
            grid.matrix.items[index] = if !insert {
                Some(item.clone())
            } else if left == 0 {
                None
            } else {
                Some(Stack::parse(&item.with_count(left)?)?)
            };
            let replacement = matrix::with_pattern(&grid.before, &grid.matrix, &grid.pattern)?;
            let settle = || {
                change.commit(
                    self.api,
                    self.world,
                    Participant {
                        position: self.site,
                        expected: &grid.before,
                        replacement: &replacement,
                    },
                )
            };
            if !settle() {
                // The host takes nonblocking checkpoints. A busy checkpoint
                // just after payout can leave a refill unpaid. Retry once
                // with both original preimages, never a replacement source.
                same_image(self.world, self.site, &grid.before).then_some(())?;
                settle().then_some(())?;
            }
            grid.before.nbt = replacement;
            changed = true;
            Some(())
        })?;
        Some(changed)
    }

    fn linked_exchange(
        &self,
        grid: &mut Grid,
        index: usize,
        item: &Stack,
        insert: bool,
    ) -> Option<bool> {
        let transfer = containers::require_linked_item_transfer().ok()?;
        let wired = self.wired?;
        // Re-resolve this exact paid route and snapshot the provider order
        // before each matrix edit; the previous craft may have changed it.
        crate::bridge::with_wired_grid(
            self.api,
            self.world,
            self.site,
            Some(wired),
            |source, net, link| {
                let permission = if insert {
                    Permission::Insert
                } else {
                    Permission::Extract
                };
                if ![Permission::Open, permission].into_iter().all(|rule| {
                    security_manager::allowed(self.api, source, net.controller, self.player, rule)
                }) {
                    return None;
                }
                let main = storage_policy::targets(self.api, source, net, insert)?;
                let adjacent = link.receiver_targets(self.api)?;
                let external = linked_external(self.world, source, net, insert);
                let mut providers = transfer::providers(&external, &main, insert)
                    .into_iter()
                    .map(|provider| (source, provider, true))
                    .chain(
                        adjacent
                            .iter()
                            .map(|remote| (self.world, Provider::Digital(&remote.target), false)),
                    )
                    .filter(|(_, provider, _)| {
                        !matches!(provider, Provider::Digital(target) if target.is_interface())
                    })
                    .collect::<Vec<_>>();
                providers.sort_by_key(|(_, provider, _)| provider.order(insert));

                let mut settle = |owner: World<'_>,
                                  remote: bool,
                                  change: Change<'_>,
                                  count,
                                  left|
                 -> Option<()> {
                    let mut matrix = grid.matrix.clone();
                    matrix.items[index] = if insert {
                        if left == 0 {
                            None
                        } else {
                            Some(Stack::parse(&item.with_count(left)?)?)
                        }
                    } else {
                        Some(Stack::parse(&item.with_count(count)?)?)
                    };
                    let replacement = matrix::with_pattern(&grid.before, &matrix, &grid.pattern)?;
                    let moved = crate::mixed_export::native_stack(item, count)?;
                    let compare = || {
                        let local = Participant {
                            position: self.site,
                            expected: &grid.before,
                            replacement: &replacement,
                        };
                        if !remote {
                            change.commit(self.api, self.world, local)
                        } else if insert {
                            transfer.compare(
                                self.world,
                                LinkedItemEnd::Content(local),
                                owner,
                                change.storage(),
                                &moved,
                            )
                        } else {
                            transfer.compare(
                                owner,
                                change.storage(),
                                self.world,
                                LinkedItemEnd::Content(local),
                                &moved,
                            )
                        }
                    };
                    if !compare() {
                        // Retry at most once with the same complete plans and the
                        // same live link. The exact native slot compare remains
                        // responsible for its own current sided preimage.
                        let target_current = match &change {
                            Change::Entity { site, before, .. } => same_image(owner, *site, before),
                            Change::Slot { .. } => true,
                        };
                        if !target_current
                            || !same_image(self.world, self.site, &grid.before)
                            || crate::bridge::with_wired_grid(
                                self.api,
                                self.world,
                                self.site,
                                Some(wired),
                                |_, _, _| Some(()),
                            )
                            .is_none()
                            || !compare()
                        {
                            return None;
                        }
                    }
                    grid.before.nbt = replacement;
                    grid.matrix = matrix;
                    Some(())
                };

                let mut remaining = item.count;
                for (owner, provider, remote) in providers {
                    match provider {
                        Provider::Digital(target) => {
                            let Some((before, replacement, paid)) = target.prepare_move_as(
                                owner,
                                item,
                                remaining,
                                insert,
                                Some(self.player.name()),
                            ) else {
                                continue;
                            };
                            if paid.accepted > remaining || paid.accepted != paid.stored {
                                // Never void a matrix remainder.
                                continue;
                            }
                            let left = remaining - paid.accepted;
                            settle(
                                owner,
                                remote,
                                Change::Entity {
                                    site: target.site,
                                    before,
                                    replacement,
                                },
                                paid.accepted,
                                left,
                            )?;
                            remaining = left;
                        }
                        Provider::Physical(..) => {
                            Route {
                                api: self.api,
                                world: owner,
                                actor: self.player.name(),
                                skip: None,
                                providers: &[provider],
                                insert,
                            }
                            .apply_foreign(
                                item,
                                remaining,
                                |change, paid, left| {
                                    settle(owner, remote, change, paid.accepted, left)?;
                                    remaining = left;
                                    Some(())
                                },
                            )?;
                        }
                    }
                    if remaining == 0 || (!insert && remaining < item.count) {
                        break;
                    }
                }
                Some(remaining != item.count)
            },
        )
    }
}

fn same_image(world: World<'_>, site: Pos, before: &EntitySnapshot) -> bool {
    world.entity_snapshot(site).is_some_and(|live| {
        live.state == before.state
            && live.incarnation == before.incarnation
            && fastnbt::from_bytes::<Compound>(&live.nbt)
                .ok()
                .zip(fastnbt::from_bytes::<Compound>(&before.nbt).ok())
                .is_some_and(|(actual, wanted)| actual == wanted)
    })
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
    with_grid_network(
        api,
        ctx.world,
        session.site,
        session.wired_grid,
        |source, net| {
            let view = Transfer {
                api,
                world: ctx.world,
                source,
                player: &ctx.player,
                net,
                site: session.site,
                wired: session.wired_grid,
            };
            Some(craft_at(view, ctx, session, before))
        },
    )
    .unwrap_or(false)
}

fn craft_at(
    view: Transfer<'_, '_, '_>,
    ctx: &Action<'_>,
    session: &Session,
    before: EntitySnapshot,
) -> bool {
    let Transfer {
        api, world, site, ..
    } = view;
    let (Some(mut grid), Some(cursor)) = (
        Grid::new(before),
        api.cursor.get(&ctx.player, api.matrix_kind, ctx.inventory),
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
    if !view.allowed(Permission::Open) {
        return false;
    }
    let targets = view.targets(false).unwrap_or_default();
    let external = view.external(false);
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
pub(super) fn clear(
    api: Runtime,
    world: World<'_>,
    session: &Session,
    player: &Player<'_>,
) -> bool {
    let site = session.site;
    with_grid_network(api, world, site, session.wired_grid, |source, net| {
        let view = Transfer {
            api,
            world,
            source,
            site,
            player,
            net,
            wired: session.wired_grid,
        };
        let mut grid = Grid::new(world.entity_snapshot(site)?)?;
        let targets = view.targets(true)?;
        let external = view.external(true);
        let previous = grid.matrix.clone();
        view.clear(&mut grid, &transfer::providers(&external, &targets, true));
        Some(!previous.same(&grid.matrix))
    })
    .unwrap_or(false)
}

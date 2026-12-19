//! Measured external fluid iterations. Reuse the existing task's saved buffer
//! and settlement primitives so neither a tank credit nor a task debit can win alone.
use crate::{
    Runtime,
    autocrafting::{self, Resource},
    blocks, chaining_root, interface, loaded_node, network, sink_id, storage_policy,
    task::{Layout, SinkDetails, SinkResult, Sinks, Storage, Task, TaskState},
};
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    fluid_world,
    multi_entity_cas::Participant,
    services::{fluid_handlers, item_fluid},
};
use std::cell::{Cell as Flag, RefCell};

pub(crate) fn uses_fluid(task: &Task<Resource>) -> bool {
    matches!(task.resource, Resource::Fluid(_))
        || task
            .initial_requirements
            .entries()
            .iter()
            .chain(task.internal.entries())
            .any(|(key, _)| matches!(key, Resource::Fluid(_)))
        || task.patterns.iter().any(|pattern| {
            pattern.layout.ingredients.iter().any(|ingredient| {
                ingredient
                    .inputs
                    .iter()
                    .any(|key| matches!(key, Resource::Fluid(_)))
            })
        })
}

pub(crate) fn supports(task: &Task<Resource>) -> bool {
    if !uses_fluid(task) {
        return true;
    }
    let supported = |pattern: &crate::task::TaskPattern<Resource>| {
        // Once a task contains fluid, its external providers may also have an
        // item-only input (e.g. a returned marked catalyst). The physical sink
        // still has to simulate and admit all inputs in one staged operation.
        pattern.layout.external
            && !pattern.layout.ingredients.is_empty()
            && pattern
                .layout
                .ingredients
                .iter()
                .all(|ingredient| !ingredient.inputs.is_empty())
    };
    let patterns = &task.patterns;
    let mut roots = patterns
        .iter()
        .enumerate()
        .filter_map(|(i, pattern)| pattern.root.then_some(i));
    let Some(root) = roots.next() else {
        return false;
    };
    if roots.next().is_some() || !patterns.iter().all(supported) {
        return false;
    }
    if patterns.len() == 1 {
        return true;
    }
    // Exact typed intermediate returns belong to the task's internal storage,
    // not a digital disk. Independent upstream machines may feed the same
    // final recipe; one producer may also supply more than one downstream step.
    connected_intermediates(root, patterns.len(), patterns.iter().map(|p| &p.layout))
}

fn connected_intermediates<'a>(
    root: usize,
    count: usize,
    layouts: impl Iterator<Item = &'a Layout<Resource>> + Clone,
) -> bool {
    fn identity(key: &Resource) -> (bool, &str) {
        match key {
            Resource::Fluid(fluid) => (true, &fluid.id),
            Resource::Item(item) => (false, &item.id),
        }
    }
    let mut outputs = std::collections::HashMap::<_, Vec<_>>::new();
    for (provider, layout) in layouts.clone().enumerate() {
        for (resource, _) in &layout.outputs {
            outputs
                .entry(identity(resource))
                .or_default()
                .push((provider, resource));
        }
    }
    if root >= count {
        return false;
    }
    let mut upstream = vec![Vec::new(); count];
    let mut consumers = vec![0usize; count];
    let mut edges = std::collections::HashSet::new();
    for (consumer, layout) in layouts.enumerate() {
        for ingredient in &layout.ingredients {
            let mut supplier = None;
            for wanted in &ingredient.inputs {
                for &(provider, produced) in outputs.get(&identity(wanted)).into_iter().flatten() {
                    if produced != wanted {
                        continue;
                    }
                    // One exact resource may be required by several recipes.
                    // Two distinct producers for that same ingredient are not
                    // interchangeable and a fuzzy alternative isn't authority.
                    if ingredient.inputs.len() != 1
                        || provider == consumer
                        || provider == root
                        || supplier.is_some_and(|known| known != provider)
                    {
                        return false;
                    }
                    supplier = Some(provider);
                }
            }
            if let Some(provider) = supplier
                && edges.insert((provider, consumer))
            {
                upstream[consumer].push(provider);
                consumers[provider] += 1;
            }
        }
    }
    // Peel from the single requested product, releasing a shared supplier
    // only when all its consumers were visited. This rejects detached stages
    // and cycles, including cycles with an outgoing path to the root.
    let mut pending = vec![root];
    let mut visited = 0;
    while let Some(consumer) = pending.pop() {
        visited += 1;
        for &provider in &upstream[consumer] {
            consumers[provider] -= 1;
            if consumers[provider] == 0 {
                pending.push(provider);
            }
        }
    }
    visited == count
}

struct Cell {
    pos: Pos,
    before: EntitySnapshot,
    after: Vec<u8>,
}

impl Cell {
    fn participant(&self) -> Participant<'_> {
        Participant {
            position: self.pos,
            expected: &self.before,
            replacement: &self.after,
        }
    }
}

enum Staged {
    Storage(Cell),
    Interface(Cell),
    Vessel {
        pos: Pos,
        side: u8,
        state: u32,
        id: String,
        amount: u32,
    },
}

struct Stock<'a, 'w> {
    api: Runtime,
    world: World<'w>,
    net: &'a network::Network,
    staged: &'a RefCell<Option<Staged>>,
}

impl Stock<'_, '_> {
    fn move_resource(&self, resource: &Resource, amount: u64, insert: bool) -> u64 {
        if amount == 0 || self.staged.borrow().is_some() {
            return 0;
        }
        let Some(targets) = storage_policy::targets(self.api, self.world, self.net, insert) else {
            return 0;
        };
        for target in targets {
            let prepared = match resource {
                Resource::Item(item) => target
                    .prepare_move(
                        self.world,
                        item,
                        amount.min(u64::from(u32::MAX)) as u32,
                        insert,
                    )
                    .map(|(before, after, moved)| (before, after, u64::from(moved.accepted))),
                Resource::Fluid(fluid) => target
                    .prepare_fluid_move(self.world, fluid, amount, insert)
                    .and_then(|(before, after, (accepted, stored))| {
                        // Returning a paid resource never sends it to a void-filtered cell.
                        (!insert || accepted == stored).then_some((before, after, accepted))
                    }),
            };
            if let Some((before, after, moved)) = prepared
                && moved > 0
            {
                self.staged.replace(Some(Staged::Storage(Cell {
                    pos: target.site,
                    before,
                    after,
                })));
                return moved;
            }
        }
        0
    }
}

impl Storage<Resource> for Stock<'_, '_> {
    fn extract(&mut self, key: &Resource, amount: u64) -> u64 {
        self.move_resource(key, amount, false)
    }

    fn insert(&mut self, key: &Resource, amount: u64) -> u64 {
        self.move_resource(key, amount, true)
    }
}

struct Machines<'a, 'w> {
    patterns: crate::Patterns<'w>,
    staged: &'a RefCell<Option<Staged>>,
    failed: &'a Flag<bool>,
}

impl Machines<'_, '_> {
    fn predict(&self, root: Pos, inputs: &[(Resource, u64)]) -> Option<Staged> {
        let api = self.patterns.api;
        let world = self.patterns.world;
        let node = loaded_node(api, world, root).ok()??;
        let pos = network::neighbor(root, node.face)?;
        let side = node.face ^ 1;
        let mut state = [UNLOADED_STATE];
        if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
        if blocks::node(api.content, state[0])
            .is_some_and(|node| node.role == crate::Role::Interface)
        {
            let before = world
                .entity_snapshot(pos)
                .filter(|before| before.state == state[0])?;
            let after = interface::Interface::plan_processing_batch(&before.nbt, inputs)?;
            return Some(Staged::Interface(Cell { pos, before, after }));
        }
        // Unrelated providers still need to admit the whole batch. The shared
        // generic handler is exact for just one typed fluid, never a subset.
        let [(Resource::Fluid(resource), amount)] = inputs else {
            return None;
        };
        let qty = u32::try_from(*amount).ok().filter(|amount| *amount > 0)?;
        let fluid = item_fluid::Fluid {
            id: resource.id.clone(),
            components: if resource.components.is_empty() {
                Vec::new()
            } else {
                fastnbt::to_bytes(&resource.components).ok()?
            },
        };
        if let Some(before) = world.entity_snapshot(pos) {
            let after = fluid_world::require_provider_plans().ok()?.plan(
                world,
                (pos, side, &before),
                &fluid,
                qty,
                true,
            )?;
            return Some(Staged::Storage(Cell { pos, before, after }));
        }
        // The existing mixed world port admits stable cauldron fills; it does
        // not admit the separate source-placement strategy in a free world cell.
        let id = api.content.describe_state(state[0])?;
        if !fluid.components.is_empty()
            || !matches!(
                id.as_str(),
                "minecraft:cauldron" | "minecraft:water_cauldron" | "minecraft:lava_cauldron"
            )
            || fluid_handlers::require()
                .ok()?
                .insert(world, pos, side, &fluid.id, qty, true)
                != qty
        {
            return None;
        }
        Some(Staged::Vessel {
            pos,
            side,
            state: state[0],
            id: fluid.id,
            amount: qty,
        })
    }
    fn admit(
        &self,
        layout: &Layout<Resource>,
        sink: usize,
        resources: &[(Resource, u64)],
        simulate: bool,
    ) -> SinkResult {
        if self.staged.borrow().is_some() {
            return SinkResult::Rejected;
        }
        let Some(site) = self.patterns.sink(layout, sink) else {
            return SinkResult::Skipped;
        };
        let Some(root) = chaining_root(self.patterns.api, self.patterns.world, site) else {
            return SinkResult::Skipped;
        };
        // Do not advance another actor's persistent lock as an unrelated write.
        let Some(crafter) = autocrafting::load(self.patterns.world, root) else {
            return SinkResult::Skipped;
        };
        if crafter.locked || crafter.lock_mode != autocrafting::LockMode::Never {
            return SinkResult::Locked;
        }
        let Some(prepared) = self.predict(root, resources) else {
            return SinkResult::Rejected;
        };
        if !simulate {
            self.staged.replace(Some(prepared));
        }
        SinkResult::Accepted
    }
}

impl Sinks<Resource> for Machines<'_, '_> {
    fn count(&mut self, layout: &Layout<Resource>) -> usize {
        self.patterns.count(layout)
    }

    fn insert(
        &mut self,
        layout: &Layout<Resource>,
        sink: usize,
        resources: &[(Resource, u64)],
        simulate: bool,
    ) -> SinkResult {
        let result = self.admit(layout, sink, resources, simulate);
        if !simulate && result != SinkResult::Accepted {
            self.failed.set(true);
        }
        result
    }

    fn id(&mut self, layout: &Layout<Resource>, sink: usize) -> u64 {
        self.patterns.sink(layout, sink).map_or(0, sink_id)
    }

    fn details(&mut self, layout: &Layout<Resource>, sink: usize) -> Option<SinkDetails<Resource>> {
        self.patterns.details(layout, sink)
    }

    fn received(&mut self, _: &Layout<Resource>, _: u64) {
        // This path admitted only an unlocked, Never-lock destination.
    }
}

pub(crate) fn tick(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    net: &network::Network,
    steps: &mut dyn FnMut(&Layout<Resource>) -> u32,
) {
    let Some(before) = world.entity_snapshot(site) else {
        return;
    };
    let Ok(mut root) = fastnbt::from_bytes(&before.nbt) else {
        return;
    };
    let Some(mut state) = autocrafting::Autocrafter::decode(&root) else {
        return;
    };
    for index in 0..state.tasks.len() {
        if !uses_fluid(&state.tasks[index]) {
            continue;
        }
        let staged = RefCell::new(None);
        let failed = Flag::new(false);
        let mut stock = Stock {
            api,
            world,
            net,
            staged: &staged,
        };
        let mut machines = Machines {
            patterns: crate::patterns(api, world, net, false),
            staged: &staged,
            failed: &failed,
        };
        // A native admission covers one staged inventory operation. Remaining
        // iterations naturally continue on subsequent eligible task ticks.
        let mut once = |layout: &Layout<Resource>| steps(layout).min(1);
        let mut next = state.tasks[index].clone();
        if !next.step(&mut stock, &mut machines, &mut once) || failed.get() {
            continue;
        }
        if next.state == TaskState::Completed {
            state.tasks.remove(index);
        } else {
            state.tasks[index] = next;
        }
        if state.encode(&mut root).is_none() {
            return;
        }
        let Ok(after) = fastnbt::to_bytes(&root) else {
            return;
        };
        let task = Cell {
            pos: site,
            before,
            after,
        };
        match staged.into_inner() {
            Some(Staged::Storage(cell)) if cell.pos != site => {
                let _ = api
                    .multi_entity_cas
                    .compare(world, &[task.participant(), cell.participant()]);
            }
            Some(Staged::Interface(cell)) if cell.pos != site => {
                if api
                    .multi_entity_cas
                    .compare(world, &[task.participant(), cell.participant()])
                {
                    interface::menu::queue(world, cell.pos);
                }
            }
            Some(Staged::Vessel {
                pos,
                side,
                state,
                id,
                amount,
            }) if pos != site => {
                let _ = api.mixed_fluid.compare(
                    world,
                    pos,
                    side,
                    state,
                    None,
                    &id,
                    &[],
                    amount,
                    true,
                    &[task.participant()],
                );
            }
            None => {
                let _ = world.compare_entity(site, &task.before, &task.after);
            }
            Some(_) => {}
        }
        return;
    }
}

struct PendingReceipt {
    pos: Pos,
    before: EntitySnapshot,
    snapshot: crate::settings::Compound,
    state: autocrafting::Autocrafter,
    changed: bool,
}

/// Before storage, the released task may keep a dispatched child's output as
/// its own intermediate. After storage, only actually stored stock may credit
/// a root. Both phases are just plans until the same provider debit commits.
pub(crate) struct ResourceReceipts {
    resource: Resource,
    unclaimed: u32,
    cells: Vec<PendingReceipt>,
}

impl ResourceReceipts {
    pub(crate) fn plan(
        world: World<'_>,
        net: &network::Network,
        resource: Resource,
        amount: u32,
    ) -> Self {
        let mut unclaimed = u64::from(amount);
        let mut cells = Vec::new();
        for site in crate::autocrafters(net) {
            let Some(before) = world.entity_snapshot(site) else {
                continue;
            };
            let Ok(root) = fastnbt::from_bytes(&before.nbt) else {
                continue;
            };
            let Some(mut state) = autocrafting::Autocrafter::decode(&root) else {
                continue;
            };
            if !state.tasks.iter().any(|task| match &resource {
                Resource::Fluid(_) => uses_fluid(task),
                Resource::Item(_) => task.patterns.iter().any(|pattern| {
                    !pattern.root
                        && matches!(&pattern.progress, crate::task::Progress::External(work)
                        if work.expected_outputs.get(&resource) > 0)
                }),
            }) {
                continue;
            }
            let initial = unclaimed;
            for task in &mut state.tasks {
                unclaimed -= task.before_insert(&resource, unclaimed);
                if unclaimed == 0 {
                    break;
                }
            }
            cells.push(PendingReceipt {
                pos: site,
                before,
                snapshot: root,
                state,
                changed: initial != unclaimed,
            });
            if unclaimed == 0 {
                break;
            }
        }
        Self {
            resource,
            unclaimed: unclaimed as u32,
            cells,
        }
    }

    pub(crate) fn unclaimed(&self) -> u32 {
        self.unclaimed
    }

    pub(crate) fn finish(
        self,
        stored: u32,
        room: usize,
    ) -> Option<Vec<crate::fluid_storage::BucketCell>> {
        let mut stored = u64::from(stored);
        let mut edits = Vec::new();
        for mut cell in self.cells {
            let initial = stored;
            for task in &mut cell.state.tasks {
                stored -= task.after_insert(&self.resource, stored);
                if stored == 0 {
                    break;
                }
            }
            if !cell.changed && initial == stored {
                continue;
            }
            if edits.len() == room {
                return None;
            }
            cell.state.encode(&mut cell.snapshot)?;
            edits.push(crate::fluid_storage::BucketCell {
                site: cell.pos,
                before: cell.before,
                replacement: fastnbt::to_bytes(&cell.snapshot).ok()?,
            });
        }
        Some(edits)
    }
}

#[cfg(test)]
mod chain_admission {
    use super::*;
    use crate::{Stack, fluid_storage, task::Ingredient};

    fn fluid(id: &str) -> Resource {
        Resource::Fluid(fluid_storage::Resource::vanilla(id))
    }
    fn stage(input: Resource, output: Resource) -> Layout<Resource> {
        Layout {
            external: true,
            ingredients: vec![Ingredient {
                amount: 1,
                inputs: vec![input],
            }],
            outputs: vec![(output, 1)],
            byproducts: vec![],
        }
    }

    #[test]
    fn admission_follows_a_component_preserving_item_between_measured_stages() {
        let marked = |variant| {
            use fastnbt::Value;
            let stack = Stack::of("minecraft:stick").unwrap();
            let mut nbt: crate::settings::Compound = fastnbt::from_bytes(&stack.raw).unwrap();
            nbt.insert(
                "components".into(),
                Value::Compound(std::collections::HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(std::collections::HashMap::from([(
                        "PatternSeal".into(),
                        Value::Int(variant),
                    )])),
                )])),
            );
            Resource::Item(Stack::parse(&fastnbt::to_bytes(&nbt).unwrap()).unwrap())
        };
        let mut middle = stage(marked(11), fluid("minecraft:water"));
        let first = stage(fluid("minecraft:lava"), marked(11));
        let last = stage(
            fluid("minecraft:water"),
            Resource::Item(Stack::of("minecraft:water_bucket").unwrap()),
        );
        assert!(connected_intermediates(
            2,
            3,
            [&first, &middle, &last].into_iter()
        ));
        middle.ingredients[0].inputs[0] = marked(12);
        assert!(!connected_intermediates(
            2,
            3,
            [&first, &middle, &last].into_iter()
        ));
    }

    #[test]
    fn links_three_external_providers_by_exact_intermediates_not_listing_order() {
        let water = fluid("minecraft:water");
        let lava = fluid("minecraft:lava");
        let honey = fluid("create:honey");
        let result = Resource::Item(Stack::of("minecraft:water_bucket").unwrap());
        let mut layouts = [
            stage(water.clone(), result),
            stage(honey, lava.clone()),
            stage(lava, water.clone()),
        ];
        assert!(connected_intermediates(0, 3, layouts.iter()));
        let Resource::Fluid(typed) = &mut layouts[0].ingredients[0].inputs[0] else {
            unreachable!()
        };
        typed
            .components
            .insert("test:variant".into(), fastnbt::Value::Int(1));
        assert!(!connected_intermediates(0, 3, layouts.iter()));
    }

    #[test]
    fn competing_producers_fuzzy_links_and_cycles_are_not_paid() {
        let a = fluid("minecraft:water");
        let b = fluid("minecraft:lava");
        let stock = fluid("create:honey");
        let result = Resource::Item(Stack::of("minecraft:bucket").unwrap());
        let root = stage(a.clone(), result);
        let first = stage(stock.clone(), a.clone());
        let duplicate = stage(b.clone(), a.clone());
        assert!(!connected_intermediates(
            0,
            3,
            [&root, &first, &duplicate].into_iter()
        ));
        let mut alternative = root.clone();
        alternative.ingredients[0].inputs.push(stock.clone());
        assert!(!connected_intermediates(
            0,
            2,
            [&alternative, &first].into_iter()
        ));
        let cycle_a = stage(b.clone(), a.clone());
        let cycle_b = stage(a, b);
        assert!(!connected_intermediates(
            0,
            3,
            [&root, &cycle_a, &cycle_b].into_iter()
        ));
    }

    #[test]
    fn two_independently_paid_returns_join_only_at_the_exact_root_pattern() {
        let water = fluid("minecraft:water");
        let lava = fluid("minecraft:lava");
        let seal = Resource::Item(Stack::of("minecraft:stick").unwrap());
        let mut root = stage(
            water.clone(),
            Resource::Item(Stack::of("minecraft:water_bucket").unwrap()),
        );
        root.ingredients.push(Ingredient {
            amount: 1,
            inputs: vec![seal.clone()],
        });
        let first = stage(fluid("create:honey"), seal);
        let second = stage(lava, water);
        assert!(connected_intermediates(
            1,
            3,
            [&first, &root, &second].into_iter()
        ));
    }

    #[test]
    fn one_supplier_can_feed_two_consumers_but_the_root_cannot_supply_itself() {
        let water = fluid("minecraft:water");
        let lava = fluid("minecraft:lava");
        let honey = fluid("create:honey");
        let item = Resource::Item(Stack::of("minecraft:bucket").unwrap());
        let mut layouts = [
            stage(water.clone(), item.clone()),
            stage(honey, lava.clone()),
            stage(lava.clone(), water.clone()),
        ];
        layouts[0].ingredients.push(Ingredient {
            amount: 1,
            inputs: vec![lava],
        });
        assert!(connected_intermediates(0, 3, layouts.iter()));
        layouts[0].ingredients.pop();
        layouts[1].outputs.push((item.clone(), 1));
        layouts[2].ingredients.push(Ingredient {
            amount: 1,
            inputs: vec![item],
        });
        assert!(!connected_intermediates(0, 3, layouts.iter()));
    }
}

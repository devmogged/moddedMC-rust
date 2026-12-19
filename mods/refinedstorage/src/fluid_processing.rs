//! Measured external fluid iterations. Reuse the existing task's saved buffer
//! and settlement primitives so neither a tank credit nor a task debit can win alone.
use crate::{
    Runtime,
    autocrafting::{self, Resource},
    chaining_root, loaded_node, network, sink_id, storage_policy,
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
    matches!(&task.patterns[..], [pattern]
        if pattern.root && pattern.layout.external
        && matches!(&pattern.layout.ingredients[..], [ingredient]
            if matches!(&ingredient.inputs[..], [Resource::Fluid(_)])))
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
    fn predict(
        &self,
        site: Pos,
        resource: &crate::fluid_storage::Resource,
        qty: u32,
    ) -> Option<Staged> {
        let api = self.patterns.api;
        let world = self.patterns.world;
        let root = chaining_root(api, world, site)?;
        let node = loaded_node(api, world, root).ok()??;
        let pos = network::neighbor(root, node.face)?;
        let side = node.face ^ 1;
        let mut state = [UNLOADED_STATE];
        if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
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
        let [(Resource::Fluid(resource), amount)] = resources else {
            return SinkResult::Rejected;
        };
        let Ok(qty) = u32::try_from(*amount) else {
            return SinkResult::Rejected;
        };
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
        let Some(prepared) = self.predict(site, resource, qty) else {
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

/// Stage completed root output credits with the real provider debit and
/// digital receipt. The insertion's voided share is never offered to a task.
pub(crate) fn prepare_returns(
    world: World<'_>,
    net: &network::Network,
    fluid: &crate::fluid_storage::Resource,
    mut stored: u64,
    room: usize,
) -> Option<Vec<crate::fluid_storage::BucketCell>> {
    let mut edits = Vec::new();
    if stored == 0 {
        return Some(edits);
    }
    let resource = Resource::Fluid(fluid.clone());
    for site in crate::autocrafters(net) {
        let Some(before) = world.entity_snapshot(site) else {
            continue;
        };
        let Ok(mut root) = fastnbt::from_bytes(&before.nbt) else {
            continue;
        };
        let Some(mut state) = autocrafting::Autocrafter::decode(&root) else {
            continue;
        };
        let initial = stored;
        for task in &mut state.tasks {
            stored -= task.after_insert(&resource, stored);
            if stored == 0 {
                break;
            }
        }
        if stored != initial {
            if edits.len() == room {
                return None;
            }
            state.encode(&mut root)?;
            edits.push(crate::fluid_storage::BucketCell {
                site,
                before,
                replacement: fastnbt::to_bytes(&root).ok()?,
            });
        }
        if stored == 0 {
            break;
        }
    }
    Some(edits)
}

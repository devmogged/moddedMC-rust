//! Existing external-pattern output listeners and legacy importer interception.

use super::{
    Network, Runtime, Stack, autocrafters, autocrafting, fluid_processing, task, transfer,
};
use moddedmc_api::{Pos, content::World};

/// The network's Autocrafters whose tasks wait for external pattern outputs:
/// the `RootStorageListener`s an insert into the network notifies.
pub(super) struct Waiting {
    sites: Vec<Pos>,
    states: Vec<autocrafting::Autocrafter>,
    changed: Vec<bool>,
}

pub(super) fn waiting_tasks(world: World<'_>, net: &Network) -> Option<Waiting> {
    let mut waiting = Waiting {
        sites: Vec::new(),
        states: Vec::new(),
        changed: Vec::new(),
    };
    for site in autocrafters(net) {
        let Some(state) = autocrafting::load(world, site) else {
            continue;
        };
        let waits = state.tasks.iter().flat_map(|task| &task.patterns).any(|pattern| {
            matches!(&pattern.progress, task::Progress::External(external) if !external.expected_outputs.is_empty())
        });
        if waits {
            waiting.sites.push(site);
            waiting.states.push(state);
            waiting.changed.push(false);
        }
    }
    (!waiting.sites.is_empty()).then_some(waiting)
}

impl Waiting {
    pub(super) fn typed_child_items(
        &self,
    ) -> std::collections::HashMap<&str, Vec<&autocrafting::Resource>> {
        let mut wanted = std::collections::HashMap::<_, Vec<_>>::new();
        for state in &self.states {
            for task in state.tasks.iter().filter(|task| {
                !task.cancelled && (task.guarded_items || fluid_processing::uses_fluid(task))
            }) {
                for pattern in task.patterns.iter().filter(|pattern| !pattern.root) {
                    if let task::Progress::External(work) = &pattern.progress {
                        for (key, _) in work.expected_outputs.entries() {
                            if pattern.claimable_output(key) > 0
                                && let autocrafting::Resource::Item(item) = key
                            {
                                wanted.entry(item.id.as_str()).or_default().push(key);
                            }
                        }
                    }
                }
            }
        }
        wanted
    }

    pub(super) fn guarded_output(&self, key: &autocrafting::Resource, root: bool) -> bool {
        self.states
            .iter()
            .flat_map(|state| &state.tasks)
            .any(|task| {
                (task.guarded_items || fluid_processing::uses_fluid(task))
                    && (root || !task.cancelled)
                    && task
                        .patterns
                        .iter()
                        .any(|pattern| pattern.root == root && pattern.claimable_output(key) > 0)
            })
    }

    pub(super) fn notify(
        &mut self,
        item: &autocrafting::Resource,
        amount: u64,
        claim: impl Fn(&mut task::Task<autocrafting::Resource>, &autocrafting::Resource, u64) -> u64,
    ) -> u64 {
        let mut claimed = 0;
        for (state, changed) in self.states.iter_mut().zip(&mut self.changed) {
            for task in &mut state.tasks {
                let got = claim(task, item, amount - claimed);
                if got > 0 {
                    *changed = true;
                    claimed += got;
                }
                if claimed == amount {
                    return claimed;
                }
            }
        }
        claimed
    }
    pub(super) fn save(self, world: World<'_>) {
        for ((site, state), changed) in self.sites.into_iter().zip(self.states).zip(self.changed) {
            if changed
                && autocrafting::update(world, site, |saved| {
                    saved.tasks = state.tasks;
                    Some(())
                })
                .is_none()
            {
                moddedmc_api::error("refinedstorage: Autocrafter task progress could not be saved");
            }
        }
    }
}

/// An Importer's moves into the network, with `RootStorageImpl.insert`'s
/// listeners: tasks first take outputs of their non-root external patterns
/// straight from the source, then count root outputs that went in.
pub(super) struct Intercepting<'a, 'w> {
    pub(super) live: transfer::Live<'w>,
    pub(super) api: Runtime,
    pub(super) waiting: &'a mut Waiting,
}

impl transfer::Slots for Intercepting<'_, '_> {
    fn size(&mut self, endpoint: transfer::Endpoint) -> Option<u32> {
        self.live.size(endpoint)
    }
    fn stack(&mut self, endpoint: transfer::Endpoint, slot: u32) -> Option<Vec<u8>> {
        self.live.stack(endpoint, slot)
    }
    fn transfer(
        &mut self,
        source: transfer::Endpoint,
        slot: u32,
        expected: &[u8],
        target: transfer::Endpoint,
        target_slot: u32,
        amount: u32,
    ) -> u32 {
        let Some(stack) = Stack::parse(expected) else {
            return 0;
        };
        let item = autocrafting::Resource::Item(stack.clone());
        let mut intercepted = 0;
        if let Some(container) = self
            .api
            .containers
            .at(self.live.world, source.pos, source.face)
            && self.live.stack(source, slot).as_deref() == Some(expected)
        {
            let available = container
                .extract(slot, amount, true)
                .and_then(|taken| Stack::parse(&taken))
                .filter(|taken| taken.same_item(&stack))
                .map_or(0, |taken| taken.count);
            let claimed = self
                .waiting
                .notify(&item, u64::from(available), |task, item, left| {
                    task.before_insert(item, left)
                });
            if claimed > 0 {
                let claimed = u32::try_from(claimed).unwrap_or(u32::MAX);
                intercepted = container
                    .extract(slot, claimed, false)
                    .and_then(|taken| Stack::parse(&taken))
                    .map_or(0, |taken| taken.count);
                if intercepted != claimed {
                    moddedmc_api::error(
                        "refinedstorage: intercepted autocrafting output changed while it was taken",
                    );
                }
            }
        }
        let rest = amount.saturating_sub(intercepted);
        if rest == 0 {
            return intercepted;
        }
        let Some(current) = self.live.stack(source, slot) else {
            return intercepted;
        };
        let moved = self
            .live
            .transfer(source, slot, &current, target, target_slot, rest);
        if moved > 0 {
            self.waiting
                .notify(&item, u64::from(moved), |task, item, left| {
                    task.after_insert(item, left)
                });
        }
        intercepted + moved
    }
}

//! Refined 3.2.1 advances an Autocrafter's transient Java int only after its
//! active block-entity tick. No phase is saved with a task, card or machine.
use super::{
    ContentEvent, Network, Pos, RUNTIME, Role, Runtime, World, autocrafting, blocks, content, graph,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

#[derive(Default)]
struct Phases {
    machines: HashMap<Pos, (u64, i32)>,
    // A one-frame power observation for idle clocks; never payment authority.
    frame: Option<i64>,
    idle_active: HashSet<Pos>,
}
impl Phases {
    fn phase(&self, site: Pos, incarnation: u64) -> u64 {
        self.machines
            .get(&site)
            .filter(|(id, _)| *id == incarnation)
            .map_or(0, |(_, phase)| u64::from(phase.unsigned_abs()))
    }
    fn advance(&mut self, site: Pos, incarnation: u64) {
        let entry = self.machines.entry(site).or_insert((incarnation, 0));
        if entry.0 != incarnation {
            *entry = (incarnation, 0);
        }
        entry.1 = entry.1.wrapping_add(1);
    }
    fn new_frame(&mut self, now: i64) {
        if self.frame != Some(now) {
            self.frame = Some(now);
            self.idle_active.clear();
        }
    }
}
static DIMENSIONS: LazyLock<Mutex<HashMap<&'static str, Phases>>> = LazyLock::new(Mutex::default);

pub(super) fn phase(world: World<'_>, site: Pos, incarnation: u64) -> u64 {
    world
        .dimension_id()
        .and_then(|dim| Some(DIMENSIONS.lock().ok()?.get(dim)?.phase(site, incarnation)))
        .unwrap_or(0)
}

pub(super) fn observe(api: Runtime, dim: &str, events: &[ContentEvent]) {
    let Ok(mut dims) = DIMENSIONS.lock() else {
        return;
    };
    let Some(phases) = dims.get_mut(dim) else {
        return;
    };
    phases.idle_active.clear();
    for event in events {
        if phases.machines.contains_key(&event.position)
            && (matches!(
                event.reason,
                content::UNLOADED | content::MOVED_STATE_CHANGED
            ) || blocks::node(api.content, event.state)
                .is_none_or(|node| node.role != Role::Autocrafter))
        {
            phases.machines.remove(&event.position);
        }
    }
}

fn remember(dim: &'static str, age: i64, net: &Network) {
    if let Ok(mut dims) = DIMENSIONS.lock() {
        let phases = dims.entry(dim).or_default();
        phases.new_frame(age);
        phases.idle_active.extend(
            net.nodes
                .iter()
                .filter_map(|(pos, node)| (node.role == Role::Autocrafter).then_some(*pos)),
        );
    }
}

pub(super) fn tick(world: World<'_>, age: i64, site: Pos, block: u32, incarnation: u64) {
    let (Some(api), Some(dim), Some(snapshot)) = (
        RUNTIME.get().copied(),
        world.dimension_id(),
        world.entity_snapshot(site),
    ) else {
        return;
    };
    if snapshot.incarnation != incarnation || snapshot.state != block {
        return;
    }
    let Some(state) = autocrafting::from_nbt(&snapshot.nbt) else {
        return;
    };
    let enabled = state.redstone == super::storage_policy::Redstone::Ignore
        || state.enabled(world.has_neighbor_signal(site));
    let pending = !state.tasks.is_empty()
        || state.lock_mode != autocrafting::LockMode::Never
        || state.locked
        || state.was_powered;
    if !enabled && !pending {
        return;
    }
    let seen = !pending
        && DIMENSIONS.lock().ok().is_some_and(|dims| {
            dims.get(dim)
                .is_some_and(|p| p.frame == Some(age) && p.idle_active.contains(&site))
        });
    if !seen {
        let Ok(net) = graph(api, world, site) else {
            return;
        };
        remember(dim, age, &net);
        if pending && let Ok(_guard) = super::OPERATIONS.try_lock() {
            super::run_autocrafter(api, world, site, &net, state);
        }
    }
    if enabled && let Ok(mut dims) = DIMENSIONS.lock() {
        dims.entry(dim).or_default().advance(site, incarnation);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn different_active_histories_and_incarnations_have_their_own_phase() {
        let left = Pos { x: 0, y: 1, z: 0 };
        let right = Pos { x: 1, ..left };
        let mut phases = Phases::default();
        for step in 0..15 {
            phases.advance(right, 1);
            if step >= 5 {
                phases.advance(left, 2);
            }
        }
        assert_eq!((phases.phase(left, 2), phases.phase(right, 1)), (10, 15));
        assert_eq!(phases.phase(left, 3), 0);
        phases.advance(left, 3);
        assert_eq!(phases.phase(left, 3), 1);
        phases.machines.insert(left, (3, i32::MAX));
        phases.advance(left, 3);
        assert_eq!(phases.phase(left, 3), 1_u64 << 31);
    }
}

//! Refined 3.2.1's active block-entity tickers have transient Java int phases.
//! Autocrafters and Disk Interfaces use different released phase gates; neither
//! phase is saved with a task, card, cartridge or machine.
use super::{
    ContentEvent, Network, Pos, RUNTIME, Role, Runtime, World, autocrafting, blocks, content,
    disk_interface, graph,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

#[derive(Default)]
struct Phases {
    machines: HashMap<Pos, (u64, i32)>,
    disks: HashMap<Pos, (u64, i32)>,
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
    // UpgradeContainer.ThrottledNetworkNodeTicker tests the old signed
    // counter, then advances it even when doWork will find an inactive node.
    fn disk_tick(&mut self, site: Pos, incarnation: u64) -> i32 {
        let entry = self.disks.entry(site).or_insert((incarnation, 0));
        if entry.0 != incarnation {
            *entry = (incarnation, 0);
        }
        let phase = entry.1;
        entry.1 = phase.wrapping_add(1);
        phase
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

pub(super) fn observe(api: Runtime, world: World<'_>, dim: &str, events: &[ContentEvent]) {
    let Ok(mut dims) = DIMENSIONS.lock() else {
        return;
    };
    let Some(phases) = dims.get_mut(dim) else {
        return;
    };
    phases.idle_active.clear();
    let mut stale_disks = Vec::new();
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
        if let Some(&(incarnation, _)) = phases.disks.get(&event.position)
            && (matches!(
                event.reason,
                content::UNLOADED | content::MOVED_STATE_CHANGED
            ) || blocks::node(api.content, event.state)
                .is_none_or(|node| node.role != Role::DiskInterface))
        {
            stale_disks.push((event.position, incarnation));
        }
    }
    drop(dims);
    // The world read is outside the private phase lock. Do not discard an
    // already-ticked replacement because an older queued event arrived late.
    for (site, incarnation) in stale_disks {
        if world.entity_snapshot(site).is_none_or(|snapshot| {
            snapshot.incarnation != incarnation
                || blocks::node(api.content, snapshot.state)
                    .is_none_or(|node| node.role != Role::DiskInterface)
        }) && let Ok(mut dims) = DIMENSIONS.lock()
            && let Some(phases) = dims.get_mut(dim)
            && phases
                .disks
                .get(&site)
                .is_some_and(|(id, _)| *id == incarnation)
        {
            phases.disks.remove(&site);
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

fn tick_disk(
    api: Runtime,
    world: World<'_>,
    dim: &'static str,
    site: Pos,
    snapshot: &content::EntitySnapshot,
) {
    let Ok(mut dims) = DIMENSIONS.lock() else {
        return;
    };
    let tick = disk_interface::ActiveTick {
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        phase: dims
            .entry(dim)
            .or_default()
            .disk_tick(site, snapshot.incarnation),
    };
    drop(dims);
    let Some(policy) = disk_interface::active_policy(snapshot) else {
        return;
    };
    if !tick.due(policy.work_tick_rate()) || !policy.enabled(world.has_neighbor_signal(site)) {
        return;
    }
    let Ok(_guard) = super::OPERATIONS.try_lock() else {
        return;
    };
    if let Ok(net) = graph(api, world, site) {
        disk_interface::work(api, world, site, &net, Some(tick));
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
    match blocks::node(api.content, block).map(|node| node.role) {
        Some(Role::DiskInterface) => {
            tick_disk(api, world, dim, site, &snapshot);
            return;
        }
        Some(Role::Autocrafter) => {}
        _ => return,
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
        let net = match graph(api, world, site) {
            Ok(net) => net,
            Err(super::network::Error::MissingController) => {
                if state.lock_mode.observes_disconnected_signal()
                    && let Ok(_guard) = super::OPERATIONS.try_lock()
                {
                    super::update_disconnected_autocrafter_lock(
                        world,
                        site,
                        block,
                        Some(incarnation),
                    );
                }
                return;
            }
            Err(_) => return,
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

    #[test]
    fn disk_counter_advances_while_disabled_and_uses_current_rate() {
        let site = Pos { x: 0, y: 1, z: 0 };
        let other = Pos { x: 1, ..site };
        let mut phases = Phases::default();
        let mut due = Vec::new();
        for active_tick in 0..22 {
            let phase = phases.disk_tick(site, 1);
            let enabled = (4..15).contains(&active_tick) || active_tick >= 19;
            let rate = if active_tick < 10 { 9 } else { 7 };
            if enabled
                && (disk_interface::ActiveTick {
                    state: 0,
                    incarnation: 1,
                    phase,
                })
                .due(rate)
            {
                due.push(active_tick);
            }
        }
        assert_eq!(due, [9, 14, 21]);
        assert_eq!(phases.disk_tick(other, 1), 0);
        assert_eq!(phases.disk_tick(site, 2), 0);
        phases.disks.insert(site, (2, i32::MAX));
        assert_eq!(phases.disk_tick(site, 2), i32::MAX);
        assert_eq!(phases.disk_tick(site, 2), i32::MIN);
        assert_eq!(phases.disk_tick(site, 2), i32::MIN + 1);
        let wrapped = disk_interface::ActiveTick {
            state: 0,
            incarnation: 2,
            phase: i32::MIN,
        };
        assert!(wrapped.due(1));
        assert!(!wrapped.due(7));
        assert_eq!(phases.phase(site, 2), 0);
    }
}

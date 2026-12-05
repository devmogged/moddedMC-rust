//! ElectricalNetwork, NetworkPathManager and NetworkPathConductivityContext.
//! Create: New Age 1.2.0 (NeoForge 1.21.1), source branch 1.21.1.
//!
//! This is the synchronous graph/throughput kernel, not a world connector host.
//! Callers supply connector identities and accepted energy amounts. No mod ABI
//! has been frozen; source ordering for equal-length paths needs a Java oracle.

use std::collections::{HashMap, HashSet, VecDeque};

type Connector = u32;
type Edge = (Connector, Connector);

fn pair(a: Connector, b: Connector) -> Edge {
    if a <= b { (a, b) } else { (b, a) }
}

#[derive(Clone, Copy)]
struct Conductivity {
    maximum: i64,
    available: i64,
    last_updated_tick: u64,
    generation: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct PathEdge {
    edge: Edge,
    pub(crate) generation: u64,
    pub(crate) available: i64,
}

pub(crate) struct PathBudget {
    pub(crate) tick: u64,
    pub(crate) edges: Vec<PathEdge>,
}

pub(crate) struct Reservation {
    path: PathBudget,
    pub(crate) offered: i64,
}

/// Source NetworkPathManager with lazy conductivity refill each game tick.
/// The first tick after registering an edge has an empty budget, as in Java.
pub struct ElectricalNetwork {
    links: HashMap<Edge, Conductivity>,
    neighbours: HashMap<Connector, Vec<Connector>>,
    shortest_paths: HashMap<Edge, Option<Vec<Connector>>>,
    tick: u64,
    next_generation: u64,
    max_path_depth: u32,
}

impl ElectricalNetwork {
    pub fn new(max_path_depth: u32) -> Self {
        Self {
            links: HashMap::new(),
            neighbours: HashMap::new(),
            shortest_paths: HashMap::new(),
            tick: 0,
            next_generation: 0,
            max_path_depth,
        }
    }

    pub fn add_connection(&mut self, a: Connector, b: Connector, conductivity: i64) {
        if a == b {
            return;
        }
        let key = pair(a, b);
        if let std::collections::hash_map::Entry::Vacant(entry) = self.links.entry(key) {
            self.next_generation = self
                .next_generation
                .checked_add(1)
                .expect("edge generation exhausted");
            entry.insert(Conductivity {
                maximum: conductivity,
                available: 0,
                last_updated_tick: self.tick,
                generation: self.next_generation,
            });
            self.neighbours.entry(a).or_default().push(b);
            self.neighbours.entry(b).or_default().push(a);
        }
        // Java clears all cached shortest paths even on an existing connection.
        self.shortest_paths.clear();
    }

    pub fn remove_connection(&mut self, a: Connector, b: Connector) {
        if self.links.remove(&pair(a, b)).is_some() {
            if let Some(neighbours) = self.neighbours.get_mut(&a) {
                neighbours.retain(|&other| other != b);
            }
            if let Some(neighbours) = self.neighbours.get_mut(&b) {
                neighbours.retain(|&other| other != a);
            }
        }
        self.shortest_paths.clear();
    }

    /// NetworkPathConductivityContext.updateConductivity increments the
    /// generation. Each edge gets its whole budget on its first read next tick.
    pub fn tick(&mut self) {
        self.tick = self.tick.wrapping_add(1);
    }

    /// Network membership is independent of the pathfinding depth limit.
    /// The Java network counts every consumer in its connected component when
    /// dividing an insert, even if some of them are too far away to receive it.
    pub fn component(&self, start: Connector) -> HashSet<Connector> {
        let mut visited = HashSet::from([start]);
        let mut pending = vec![start];
        while let Some(node) = pending.pop() {
            if let Some(neighbours) = self.neighbours.get(&node) {
                for &next in neighbours {
                    if visited.insert(next) {
                        pending.push(next);
                    }
                }
            }
        }
        visited
    }

    fn find_path(&self, start: Connector, target: Connector) -> Option<Vec<Connector>> {
        // Keep one parent per visited node (as Java's QueueElement does)
        // rather than cloning an entire Vec path on every BFS expansion.
        // Reconstruct only the route we actually return, O(V + E).
        let mut parents = HashMap::from([(start, None::<Connector>)]);
        let mut queue = VecDeque::from([(start, 0_u32)]);
        while let Some((node, depth)) = queue.pop_front() {
            if node == target && depth > 0 {
                let mut reversed = Vec::with_capacity(depth as usize + 1);
                let mut current = node;
                reversed.push(current);
                while let Some(Some(previous)) = parents.get(&current) {
                    current = *previous;
                    reversed.push(current);
                }
                reversed.reverse();
                return Some(reversed);
            }
            if depth >= self.max_path_depth {
                continue;
            }
            if let Some(neighbours) = self.neighbours.get(&node) {
                for &next in neighbours {
                    if let std::collections::hash_map::Entry::Vacant(entry) = parents.entry(next) {
                        entry.insert(Some(node));
                        queue.push_back((next, depth + 1));
                    }
                }
            }
        }
        None
    }

    fn shortest(&mut self, from: Connector, to: Connector) -> Option<Vec<Connector>> {
        let key = pair(from, to);
        if !self.shortest_paths.contains_key(&key) {
            let path = self.find_path(from, to);
            self.shortest_paths.insert(key, path);
        }
        let mut path = self.shortest_paths.get(&key)?.clone()?;
        // The path cache is symmetrical, but the transfer direction is not.
        if path.first() == Some(&to) {
            path.reverse();
        }
        Some(path)
    }

    fn budget_for_path(&self, path: &[Connector]) -> Option<PathBudget> {
        let edges = path
            .windows(2)
            .map(|pair_nodes| {
                let edge = pair(pair_nodes[0], pair_nodes[1]);
                let link = self.links.get(&edge)?;
                Some(PathEdge {
                    edge,
                    generation: link.generation,
                    available: if link.last_updated_tick == self.tick {
                        link.available
                    } else {
                        link.maximum
                    },
                })
            })
            .collect::<Option<Vec<_>>>()?;
        (!edges.is_empty()).then_some(PathBudget {
            tick: self.tick,
            edges,
        })
    }

    /// Snapshot only the selected shortest path. This never mutates live
    /// conductivity or path-cache state.
    pub(crate) fn path_budget(&self, from: Connector, to: Connector) -> Option<PathBudget> {
        let path = self
            .shortest_paths
            .get(&pair(from, to))
            .cloned()
            .unwrap_or_else(|| self.find_path(from, to))?;
        self.budget_for_path(&path)
    }

    /// Reserve bandwidth before entering a foreign callback. Reentrant routes
    /// see the reservation, and no graph lock must span the callback.
    pub(crate) fn reserve(
        &mut self,
        from: Connector,
        to: Connector,
        requested: i64,
    ) -> Option<Reservation> {
        let path = self.shortest(from, to)?;
        let path = self.budget_for_path(&path)?;
        let offered = path
            .edges
            .iter()
            .fold(requested, |n, edge| n.min(edge.available));
        if offered <= 0 {
            return None;
        }
        for edge in &path.edges {
            let link = self.links.get_mut(&edge.edge).expect("path edge");
            link.available = edge.available - offered;
            link.last_updated_tick = self.tick;
        }
        Some(Reservation { path, offered })
    }

    /// Return unaccepted bandwidth only to the original edge generation and
    /// tick. A removed/recreated edge or a new tick cannot inherit a refund.
    pub(crate) fn settle(&mut self, reservation: Reservation, accepted: i64) {
        if reservation.path.tick != self.tick {
            return;
        }
        let refund = reservation.offered - accepted.clamp(0, reservation.offered);
        for edge in reservation.path.edges {
            if let Some(link) = self.links.get_mut(&edge.edge)
                && link.generation == edge.generation
                && link.last_updated_tick == self.tick
            {
                link.available = link.available.saturating_add(refund).min(link.maximum);
            }
        }
    }

    /// One energy handler insert along the shortest path. Java does not use
    /// a longer path when this shortest route is saturated.
    pub fn insert(
        &mut self,
        from: Connector,
        to: Connector,
        requested: i64,
        receiver_acceptance: i64,
    ) -> i64 {
        self.insert_with(from, to, requested, |offered| {
            offered.min(receiver_acceptance)
        })
    }

    /// Commit to the recipient before charging the path. A failed or partial
    /// world transaction must not consume the unaccepted bandwidth.
    pub fn insert_with(
        &mut self,
        from: Connector,
        to: Connector,
        requested: i64,
        accept: impl FnOnce(i64) -> i64,
    ) -> i64 {
        if requested <= 0 {
            return 0;
        }
        let Some(reservation) = self.reserve(from, to, requested) else {
            return 0;
        };
        let transferred = accept(reservation.offered).clamp(0, reservation.offered);
        self.settle(reservation, transferred);
        transferred
    }

    /// `ElectricalNetwork.insert` splits its requested amount by the total
    /// consumer count, including the sender (which is skipped), then revisits
    /// receivers until none can accept more. This operation uses each
    /// receiver's total available capacity; external per-call FE transfer
    /// ceilings remain a separate energy-handler responsibility.
    pub fn distribute(
        &mut self,
        source: Connector,
        requested: i64,
        consumers: &mut [(Connector, i64)],
    ) -> i64 {
        if requested <= 0 || consumers.is_empty() {
            return 0;
        }
        let share =
            requested / consumers.len() as i64 + i64::from(requested % consumers.len() as i64 != 0);
        let mut inserted = 0;
        let mut any = true;
        while inserted < requested && any {
            any = false;
            for (recipient, remaining) in consumers.iter_mut() {
                if *recipient == source {
                    continue;
                }
                let amount = share.min(requested - inserted);
                let taken = self.insert(source, *recipient, amount, *remaining);
                if taken > 0 {
                    *remaining -= taken;
                    inserted += taken;
                    any = true;
                }
            }
        }
        inserted
    }

    pub fn distribute_with(
        &mut self,
        source: Connector,
        requested: i64,
        consumers: &[Connector],
        mut accept: impl FnMut(Connector, i64) -> i64,
    ) -> i64 {
        if requested <= 0 || consumers.is_empty() {
            return 0;
        }
        let count = consumers.len() as i64;
        let share = requested / count + i64::from(requested % count != 0);
        let mut inserted = 0;
        while inserted < requested {
            let before = inserted;
            for &recipient in consumers {
                if recipient == source {
                    continue;
                }
                let amount = share.min(requested - inserted);
                inserted += self.insert_with(source, recipient, amount, |n| accept(recipient, n));
                if inserted == requested {
                    break;
                }
            }
            if inserted == before {
                break;
            }
        }
        inserted
    }

    /// Simulate against a sparse overlay of the touched edges. No live path
    /// cache or conductivity generation is changed by a capacity query.
    pub fn simulate_with(
        &self,
        source: Connector,
        requested: i64,
        consumers: &[Connector],
        mut accept: impl FnMut(Connector, i64) -> i64,
    ) -> i64 {
        if requested <= 0 || consumers.is_empty() {
            return 0;
        }
        let count = consumers.len() as i64;
        let share = requested / count + i64::from(requested % count != 0);
        let mut paths = HashMap::new();
        let mut budgets = HashMap::new();
        let mut inserted = 0;
        while inserted < requested {
            let before = inserted;
            for &recipient in consumers {
                if recipient == source {
                    continue;
                }
                let path = paths.entry(recipient).or_insert_with(|| {
                    self.shortest_paths
                        .get(&pair(source, recipient))
                        .cloned()
                        .unwrap_or_else(|| self.find_path(source, recipient))
                });
                let Some(path) = path else { continue };
                let mut offered = share.min(requested - inserted);
                for edge in path.windows(2) {
                    let key = pair(edge[0], edge[1]);
                    let budget = budgets.entry(key).or_insert_with(|| {
                        self.links.get(&key).map_or(0, |link| {
                            if link.last_updated_tick == self.tick {
                                link.available
                            } else {
                                link.maximum
                            }
                        })
                    });
                    offered = offered.min(*budget);
                }
                if offered <= 0 {
                    continue;
                }
                let taken = accept(recipient, offered).clamp(0, offered);
                for edge in path.windows(2) {
                    *budgets.get_mut(&pair(edge[0], edge[1])).unwrap() -= taken;
                }
                inserted += taken;
                if inserted == requested {
                    break;
                }
            }
            if inserted == before {
                break;
            }
        }
        inserted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulation_preserves_live_shared_budgets_and_respects_prior_commits() {
        let mut network = ElectricalNetwork::new(24);
        for (a, b, rate) in [(1, 2, 10), (2, 3, 6), (2, 4, 9)] {
            network.add_connection(a, b, rate);
        }
        assert_eq!(network.simulate_with(1, 100, &[3, 4], |_, n| n), 0);
        network.tick();
        for _ in 0..2 {
            assert_eq!(network.simulate_with(1, 100, &[3, 4], |_, n| n), 10);
        }
        assert_eq!(network.insert(1, 3, 4, 4), 4);
        assert_eq!(network.simulate_with(1, 100, &[3, 4], |_, n| n), 6);
        assert_eq!(network.distribute_with(1, 100, &[3, 4], |_, n| n), 6);
        assert_eq!(network.simulate_with(1, 100, &[3, 4], |_, n| n), 0);
        network.tick();
        assert_eq!(network.simulate_with(1, 100, &[3, 4], |_, n| n), 10);
    }

    #[test]
    fn failed_commit_preserves_bandwidth() {
        let mut network = ElectricalNetwork::new(24);
        network.add_connection(1, 2, 10);
        network.tick();
        assert_eq!(network.insert_with(1, 2, 10, |_| 0), 0);
        assert_eq!(network.insert_with(1, 2, 10, |n| n.min(4)), 4);
        assert_eq!(network.insert(1, 2, 10, 10), 6);
    }

    #[test]
    fn reservations_share_edges_and_refunds_do_not_cross_generations() {
        let mut network = ElectricalNetwork::new(24);
        network.add_connection(1, 2, 10);
        network.add_connection(2, 3, 10);
        network.tick();
        let first = network.reserve(1, 3, 8).unwrap();
        assert_eq!(first.offered, 8);
        let second = network.reserve(1, 2, 10).unwrap();
        assert_eq!(second.offered, 2);
        network.settle(second, 2);
        network.settle(first, 3);
        assert_eq!(network.path_budget(1, 2).unwrap().edges[0].available, 5);
        let stale = network.reserve(1, 2, 5).unwrap();
        network.remove_connection(1, 2);
        network.add_connection(1, 2, 7);
        network.settle(stale, 0);
        assert_eq!(network.path_budget(1, 2).unwrap().edges[0].available, 0);
        network.tick();
        let previous_tick = network.reserve(1, 2, 7).unwrap();
        network.tick();
        let current_tick = network.reserve(1, 2, 7).unwrap();
        network.settle(previous_tick, 0);
        assert!(network.reserve(1, 2, 1).is_none());
        network.settle(current_tick, 7);
    }

    #[test]
    fn shortest_saturated_route_does_not_fall_back_to_longer_route() {
        // Short path 1->2->4 only carries 1 FE/t, longer 1->3->5->4
        // carries 8 FE/t. Java caches the shortest and refuses fallback.
        let mut network = ElectricalNetwork::new(24);
        for (a, b, rate) in [(1, 2, 1), (2, 4, 1), (1, 3, 8), (3, 5, 8), (5, 4, 8)] {
            network.add_connection(a, b, rate);
        }
        assert_eq!(network.insert(1, 4, 10, 10), 0); // new link, tick 0
        network.tick();
        assert_eq!(network.insert(1, 4, 10, 10), 1);
        assert_eq!(network.insert(1, 4, 10, 10), 0);
        network.tick();
        assert_eq!(network.insert(4, 1, 10, 10), 1);
    }

    #[test]
    fn paths_share_per_edge_budget_and_refresh_next_tick() {
        let mut network = ElectricalNetwork::new(24);
        for (a, b, rate) in [(1, 2, 10), (2, 3, 6), (2, 4, 9)] {
            network.add_connection(a, b, rate);
        }
        network.tick();
        assert_eq!(network.insert(1, 3, 9, 9), 6);
        assert_eq!(network.insert(1, 4, 9, 9), 4);
        assert_eq!(network.insert(1, 4, 9, 9), 0);
        network.tick();
        assert_eq!(network.insert(1, 4, 9, 9), 9);
    }

    #[test]
    fn removing_link_invalidates_cached_path_and_depth_bounds() {
        let mut network = ElectricalNetwork::new(2);
        network.add_connection(1, 2, 12);
        network.add_connection(2, 3, 12);
        network.add_connection(3, 4, 12);
        network.tick();
        assert_eq!(network.insert(1, 4, 12, 12), 0); // three hops
        assert_eq!(network.insert(1, 3, 12, 12), 12);
        network.remove_connection(2, 3);
        assert_eq!(network.insert(1, 3, 12, 12), 0);
        network.add_connection(1, 3, 12); // cached miss invalidated
        network.tick();
        assert_eq!(network.insert(1, 3, 12, 12), 12);
    }

    #[test]
    fn cold_large_path_reference_benchmark_and_correctness() {
        let mut network = ElectricalNetwork::new(2_000);
        for node in 0..2_000 {
            network.add_connection(node, node + 1, 1);
        }
        network.tick();
        let start = std::time::Instant::now();
        assert_eq!(network.insert(0, 2_000, 1, 1), 1);
        eprintln!(
            "ws4_path_2000_nodes_cold_us={}",
            start.elapsed().as_micros()
        );
        // Cached path remains saturated until the following tick.
        assert_eq!(network.insert(0, 2_000, 1, 1), 0);
        network.tick();
        assert_eq!(network.insert(2_000, 0, 1, 1), 1);
    }

    #[test]
    fn distributes_across_consumers_with_source_skipped() {
        let mut network = ElectricalNetwork::new(24);
        network.add_connection(1, 2, 10);
        network.add_connection(1, 3, 10);
        network.tick();
        let mut consumers = [(1, 10), (2, 5), (3, 5)];
        assert_eq!(network.distribute(1, 10, &mut consumers), 10);
        assert_eq!(consumers, [(1, 10), (2, 0), (3, 0)]);
        assert_eq!(network.distribute(1, 10, &mut consumers), 0);
    }
}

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
}

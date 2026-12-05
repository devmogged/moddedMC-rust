//! Loaded New Age connector topology. Saved NBT is the authority; graph
//! updates reconcile the two endpoint records and preserve unaffected budgets.
use std::collections::{HashMap, HashSet};

use moddedmc_api::Pos;

use crate::{
    electrical_network::{ElectricalNetwork, PathBudget, Reservation},
    wiring::WireType,
};

pub type Links = HashMap<Pos, WireType>;

#[derive(Clone)]
struct Node {
    id: u32,
    links: Links,
}

pub struct Topology {
    nodes: HashMap<Pos, Node>,
    pulls: HashSet<Pos>,
    positions: HashMap<u32, Pos>,
    edges: HashMap<(u32, u32), WireType>,
    graph: ElectricalNetwork,
    next_id: u32,
    free_ids: Vec<u32>,
    multiplier: f64,
}

impl Topology {
    pub fn new(depth: u32, multiplier: f64) -> Self {
        Self {
            nodes: HashMap::new(),
            pulls: HashSet::new(),
            positions: HashMap::new(),
            edges: HashMap::new(),
            graph: ElectricalNetwork::new(depth),
            next_id: 0,
            free_ids: Vec::new(),
            multiplier,
        }
    }

    pub fn tick(&mut self) {
        self.graph.tick();
    }

    /// Only loaded, linked pull connectors need a source-capability probe.
    pub fn set_pull(&mut self, pos: Pos, enabled: bool) {
        if enabled && self.nodes.get(&pos).is_some_and(|n| !n.links.is_empty()) {
            self.pulls.insert(pos);
        } else {
            self.pulls.remove(&pos);
        }
    }

    pub fn pulls(&self) -> impl Iterator<Item = Pos> + '_ {
        self.pulls.iter().copied()
    }

    /// Only live, reciprocal links are rendered. Stable world positions,
    /// rather than reusable graph IDs, identify each display group.
    pub(crate) fn visual_edges(&self) -> impl Iterator<Item = (Pos, Pos, WireType)> + '_ {
        self.edges.iter().filter_map(|(&(a, b), &wire)| {
            Some((*self.positions.get(&a)?, *self.positions.get(&b)?, wire))
        })
    }

    fn allocate(&mut self) -> u32 {
        self.free_ids.pop().unwrap_or_else(|| {
            let id = self.next_id;
            self.next_id = self.next_id.checked_add(1).expect("connector ID exhausted");
            id
        })
    }

    fn edge(a: u32, b: u32) -> (u32, u32) {
        (a.min(b), a.max(b))
    }

    /// A loaded endpoint changes, or disappears on unload/removal. Only
    /// matching reciprocal records conduct; an unloaded endpoint cannot be
    /// used as a transit node. Re-loading its NBT restores the connection.
    pub fn sync(&mut self, pos: Pos, links: Option<Links>) {
        let previous = self.nodes.remove(&pos);
        if previous.is_none() && links.is_none() {
            return;
        }
        let mut affected = HashSet::new();
        if let Some(node) = &previous {
            affected.extend(node.links.keys().copied());
        }
        let id = previous.as_ref().map_or_else(|| self.allocate(), |n| n.id);
        if let Some(links) = links {
            affected.extend(links.keys().copied());
            self.nodes.insert(pos, Node { id, links });
            self.positions.insert(id, pos);
        }
        for other in affected {
            if other == pos {
                continue;
            }
            let Some(peer) = self.nodes.get(&other) else {
                continue;
            };
            let edge = Self::edge(id, peer.id);
            let wire = self
                .nodes
                .get(&pos)
                .and_then(|node| node.links.get(&other))
                .copied()
                .filter(|wire| peer.links.get(&pos) == Some(wire));
            if self.edges.get(&edge).copied() == wire {
                continue;
            }
            if self.edges.remove(&edge).is_some() {
                self.graph.remove_connection(edge.0, edge.1);
            }
            if let Some(wire) = wire {
                self.graph
                    .add_connection(edge.0, edge.1, wire.conductivity(self.multiplier));
                self.edges.insert(edge, wire);
            }
        }
        if !self.nodes.contains_key(&pos) {
            self.positions.remove(&id);
            self.free_ids.push(id);
            self.pulls.remove(&pos);
        }
    }

    /// Transfer against the current component only, using per-recipient
    /// accepted capacity and shared edge budgets. Receivers outside the
    /// component are excluded before computing the Java consumer share.
    pub fn distribute(&mut self, source: Pos, requested: i64, consumers: &mut [(Pos, i64)]) -> i64 {
        let Some(source) = self.nodes.get(&source).map(|n| n.id) else {
            return 0;
        };
        let component = self.graph.component(source);
        let mut indices = Vec::new();
        let mut capacities = Vec::new();
        for (index, (pos, capacity)) in consumers.iter().enumerate() {
            if let Some(node) = self.nodes.get(pos)
                && component.contains(&node.id)
            {
                indices.push(index);
                capacities.push((node.id, *capacity));
            }
        }
        let inserted = self.graph.distribute(source, requested, &mut capacities);
        for (index, (_, capacity)) in indices.into_iter().zip(capacities) {
            consumers[index].1 = capacity;
        }
        inserted
    }

    pub fn distribute_committed(
        &mut self,
        source: Pos,
        requested: i64,
        eligible: impl FnMut(Pos) -> bool,
        mut accept: impl FnMut(Pos, i64) -> i64,
    ) -> i64 {
        let Some((source, consumers)) = self.consumer_ids(source, eligible) else {
            return 0;
        };
        self.graph
            .distribute_with(source, requested, &consumers, |id, n| {
                accept(self.positions[&id], n)
            })
    }

    pub fn distribute_simulated(
        &self,
        source: Pos,
        requested: i64,
        eligible: impl FnMut(Pos) -> bool,
        mut accept: impl FnMut(Pos, i64) -> i64,
    ) -> i64 {
        let Some((source, consumers)) = self.consumer_ids(source, eligible) else {
            return 0;
        };
        self.graph
            .simulate_with(source, requested, &consumers, |id, n| {
                accept(self.positions[&id], n)
            })
    }

    /// Capture a deterministic component list, releasing the topology lock
    /// before asking other owners for capabilities.
    pub(crate) fn component_positions(&self, source: Pos) -> Vec<Pos> {
        let Some((_, ids)) = self.consumer_ids(source, |_| true) else {
            return Vec::new();
        };
        ids.into_iter().map(|id| self.positions[&id]).collect()
    }

    pub(crate) fn path_budget(&self, source: Pos, target: Pos) -> Option<PathBudget> {
        self.graph
            .path_budget(self.nodes.get(&source)?.id, self.nodes.get(&target)?.id)
    }

    pub(crate) fn reserve(&mut self, source: Pos, target: Pos, amount: i64) -> Option<Reservation> {
        self.graph.reserve(
            self.nodes.get(&source)?.id,
            self.nodes.get(&target)?.id,
            amount,
        )
    }

    pub(crate) fn settle(&mut self, reservation: Reservation, accepted: i64) {
        self.graph.settle(reservation, accepted);
    }

    fn consumer_ids(
        &self,
        source: Pos,
        mut eligible: impl FnMut(Pos) -> bool,
    ) -> Option<(u32, Vec<u32>)> {
        let source = self.nodes.get(&source)?.id;
        let mut consumers: Vec<_> = self
            .graph
            .component(source)
            .into_iter()
            .filter(|id| self.positions.get(id).is_some_and(|&p| eligible(p)))
            .collect();
        consumers.sort_unstable_by_key(|id| {
            let p = self.positions[id];
            (p.x, p.y, p.z)
        });
        Some((source, consumers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i32) -> Pos {
        Pos { x, y: 64, z: 0 }
    }

    #[test]
    fn pull_candidates_follow_link_mode_and_loaded_lifecycle() {
        let mut topology = Topology::new(24, 1.0);
        topology.sync(p(0), Some(HashMap::new()));
        topology.set_pull(p(0), true);
        assert_eq!(topology.pulls().count(), 0);
        let links = HashMap::from([(p(1), WireType::Copper)]);
        topology.sync(p(0), Some(links.clone()));
        topology.set_pull(p(0), true);
        assert_eq!(topology.pulls().collect::<Vec<_>>(), vec![p(0)]);
        topology.set_pull(p(0), false);
        assert_eq!(topology.pulls().count(), 0);
        topology.set_pull(p(0), true);
        topology.sync(p(0), None);
        assert_eq!(topology.pulls().count(), 0);
        topology.sync(p(0), Some(links));
        topology.set_pull(p(0), true);
        assert_eq!(topology.pulls().collect::<Vec<_>>(), vec![p(0)]);
    }

    #[test]
    fn reciprocal_links_merge_split_and_reload_without_spurious_conduction() {
        let mut topology = Topology::new(24, 1.0);
        topology.sync(p(0), Some(HashMap::from([(p(1), WireType::Copper)])));
        topology.sync(
            p(1),
            Some(HashMap::from([
                (p(0), WireType::Copper),
                (p(2), WireType::Gold),
            ])),
        );
        topology.sync(p(2), Some(HashMap::from([(p(1), WireType::Gold)])));
        let mut consumers = [(p(2), 4000), (p(3), 4000)];
        assert_eq!(topology.distribute(p(0), 2000, &mut consumers), 0);
        topology.tick();
        assert_eq!(topology.distribute(p(0), 2000, &mut consumers), 1024);
        assert_eq!(consumers, [(p(2), 2976), (p(3), 4000)]);
        topology.sync(p(1), None);
        topology.tick();
        assert_eq!(topology.distribute(p(0), 2000, &mut consumers), 0);
        topology.sync(
            p(1),
            Some(HashMap::from([
                (p(0), WireType::Copper),
                (p(2), WireType::Gold),
            ])),
        );
        topology.tick();
        assert_eq!(topology.distribute(p(0), 2000, &mut consumers), 1024);
        topology.sync(p(1), Some(HashMap::from([(p(0), WireType::Copper)])));
        topology.tick();
        assert_eq!(topology.distribute(p(0), 2000, &mut consumers), 0);
    }

    #[test]
    fn unchanged_edges_keep_their_consumed_budget_and_wrong_wire_does_not_conduct() {
        let mut topology = Topology::new(24, 1.0);
        let left = HashMap::from([(p(1), WireType::Copper)]);
        topology.sync(p(0), Some(left.clone()));
        topology.sync(p(1), Some(HashMap::from([(p(0), WireType::Iron)])));
        topology.tick();
        let mut consumers = [(p(1), 4000)];
        assert_eq!(topology.distribute(p(0), 1000, &mut consumers), 0);
        topology.sync(p(1), Some(HashMap::from([(p(0), WireType::Copper)])));
        topology.tick();
        assert_eq!(topology.distribute(p(0), 1000, &mut consumers), 1000);
        topology.sync(p(0), Some(left));
        assert_eq!(topology.distribute(p(0), 1000, &mut consumers), 24);
    }
}

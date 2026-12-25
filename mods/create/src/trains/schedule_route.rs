//! One navigation frontier for all stations matching the current instruction.
//! Create 6.0.10 spends a single diminishing occupied-signal budget during
//! exploration, not a fresh budget per station or a budget copied per branch.
use super::{
    graph::{TrackEdge, TrackGraph, TrackNodeLocation},
    travelling_point::{TravellingPoint, next_edges},
};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
};

use super::carriage::Train;
use moddedmc_api::content::Content;

type Edge<'a> = (&'a TrackNodeLocation, &'a TrackNodeLocation);
type Price<'a> = dyn Fn(&TrackEdge, f64, f64, &mut u16) -> f64 + 'a;
type Queue<'a> = BinaryHeap<Reverse<(u64, Edge<'a>)>>;

pub(super) struct Arrival {
    pub dest: usize,
    pub path: Vec<(TrackNodeLocation, TrackNodeLocation)>,
    pub cost: f64,
}

struct Choice<'g> {
    cost: f64,
    dest: usize,
    // Last edge and where its expansion came from; None means the first wheel edge.
    tail: Option<(Edge<'g>, Option<Edge<'g>>)>,
}

struct Frontier<'g> {
    goals: HashMap<Edge<'g>, Vec<(usize, f64)>>,
    queue: Queue<'g>,
    reached: HashMap<Edge<'g>, (f64, Option<Edge<'g>>)>,
    visited: HashSet<Edge<'g>>,
    best: Option<Choice<'g>>,
    remaining: u16,
    window: std::ops::RangeInclusive<f64>,
}

impl<'g> Frontier<'g> {
    // Quote each station on the actually traversed prefix without spending
    // its cost twice if the search also continues down the rest of this edge.
    fn traverse(
        &mut self,
        edge: &'g TrackEdge,
        start: f64,
        paid: f64,
        tail: Option<(Edge<'g>, Option<Edge<'g>>)>,
        price: &Price<'_>,
    ) -> f64 {
        let key = (&edge.from, &edge.to);
        if let Some(stops) = self.goals.get(&key) {
            for &(dest, at) in stops {
                if at < start {
                    continue;
                }
                let mut trial = self.remaining;
                let cost = paid + at - start + price(edge, start, at, &mut trial);
                if cost.is_finite()
                    && self.window.contains(&cost)
                    && self
                        .best
                        .as_ref()
                        .is_none_or(|old| cost < old.cost || (cost == old.cost && dest < old.dest))
                {
                    self.best = Some(Choice { cost, dest, tail });
                }
            }
        }
        paid + edge.length() - start + price(edge, start, edge.length(), &mut self.remaining)
    }

    fn expand(
        &mut self,
        graph: &'g TrackGraph,
        edge: &'g TrackEdge,
        paid: f64,
        parent: Option<Edge<'g>>,
        permitted: impl Fn(&&TrackEdge) -> bool,
        price: &Price<'_>,
    ) {
        if !paid.is_finite()
            || paid > *self.window.end()
            || self.best.as_ref().is_some_and(|goal| paid > goal.cost)
        {
            return;
        }
        for next in next_edges(graph, edge, true).filter(permitted) {
            let key = (&next.from, &next.to);
            if self.visited.contains(&key) {
                continue;
            }
            let cost = self.traverse(next, 0.0, paid, Some((key, parent)), price);
            if cost.is_finite() && self.reached.get(&key).is_none_or(|(old, _)| cost < *old) {
                self.reached.insert(key, (cost, parent));
                self.queue.push(Reverse((cost.to_bits(), key)));
            }
        }
    }

    fn finish(&self, initial: Edge<'g>) -> Option<Arrival> {
        let choice = self.best.as_ref()?;
        let mut path = Vec::new();
        if let Some((last, mut prior)) = choice.tail {
            path.push(last);
            while let Some(key) = prior {
                path.push(key);
                prior = self.reached.get(&key)?.1;
            }
        }
        path.push(initial);
        path.reverse();
        Some(Arrival {
            dest: choice.dest,
            cost: choice.cost,
            path: path
                .into_iter()
                .map(|(a, b)| (a.clone(), b.clone()))
                .collect(),
        })
    }
}

/// Ordinary scheduled searches require the corresponding actual conductor.
/// Explicitly portable vehicles retain their established forward admission.
fn admitted_directions([front, rear]: [bool; 2], portable: bool) -> [bool; 2] {
    [front || (portable && !rear), rear]
}

/// A scheduled service searches from the actual wheel in each admitted direction.
pub(super) fn for_train<'g>(
    occupied: [bool; 2],
    content: Content,
    train: &Train,
    graph: &'g TrackGraph,
    targets: &[(&'g TrackEdge, f64)],
    remaining: u16,
    price: &Price<'_>,
) -> Option<(Arrival, bool)> {
    let gauges = train.pathfinding_gauges();
    let search = |backwards: bool| {
        let start = train.end_wheel(!backwards)?.directed(graph, backwards)?;
        nearest_from(
            graph,
            start,
            targets,
            |edge| super::runtime::permits_pathfinding(content, &edge.material, gauges),
            remaining,
            price,
        )
    };
    let [front, rear] = admitted_directions(occupied, train.portable_definition().is_some());
    let forward = front.then(|| search(false)).flatten();
    let reverse = rear.then(|| search(true)).flatten();
    match (forward, reverse) {
        (Some(f), Some(r)) if f.cost < r.cost => Some((f, false)),
        (_, Some(r)) => Some((r, true)),
        (Some(f), None) => Some((f, false)),
        (None, None) => None,
    }
}

pub(super) fn nearest<'g>(
    graph: &'g TrackGraph,
    start: &TravellingPoint,
    candidates: &[(&'g TrackEdge, f64)],
    permitted: impl Fn(&&TrackEdge) -> bool + Copy,
    remaining: u16,
    price: &Price<'_>,
) -> Option<Arrival> {
    nearest_from(
        graph,
        start.directed(graph, false)?,
        candidates,
        permitted,
        remaining,
        price,
    )
}

/// Search in the orientation of the actual leading (or reversed trailing)
/// wheel. Signal boxes and turn costs see this same directed edge.
pub(super) fn nearest_from<'g>(
    graph: &'g TrackGraph,
    (edge, offset): (&'g TrackEdge, f64),
    candidates: &[(&'g TrackEdge, f64)],
    permitted: impl Fn(&&TrackEdge) -> bool + Copy,
    remaining: u16,
    price: &Price<'_>,
) -> Option<Arrival> {
    nearest_within(
        graph,
        (edge, offset),
        candidates,
        permitted,
        remaining,
        price,
        0.0..=f64::INFINITY,
    )
}

/// Bounded manual approach uses physical travel cost and its released braking window.
/// Existing scheduled searches retain their full weighted frontier.
pub(super) fn nearest_within<'g>(
    graph: &'g TrackGraph,
    (edge, offset): (&'g TrackEdge, f64),
    candidates: &[(&'g TrackEdge, f64)],
    permitted: impl Fn(&&TrackEdge) -> bool + Copy,
    remaining: u16,
    price: &Price<'_>,
    window: std::ops::RangeInclusive<f64>,
) -> Option<Arrival> {
    let mut goals: HashMap<_, Vec<_>> = HashMap::new();
    for (index, &(edge, offset)) in candidates.iter().enumerate() {
        if permitted(&edge) {
            goals
                .entry((&edge.from, &edge.to))
                .or_default()
                .push((index, offset));
        }
    }
    if goals.is_empty() {
        return None;
    }
    let mut frontier = Frontier {
        goals,
        window,
        remaining,
        best: None,
        visited: HashSet::new(),
        queue: BinaryHeap::new(),
        reached: HashMap::new(),
    };
    let initial = (&edge.from, &edge.to);
    let paid = frontier.traverse(edge, offset, 0.0, None, price);
    frontier.expand(graph, edge, paid, None, permitted, price);
    while let Some(Reverse((cost, key))) = frontier.queue.pop() {
        let cost = f64::from_bits(cost);
        if frontier.best.as_ref().is_some_and(|goal| cost > goal.cost) {
            break;
        }
        if !frontier.visited.insert(key) {
            continue;
        }
        let edge = graph.edge(key.0, key.1)?;
        frontier.expand(graph, edge, cost, Some(key), permitted, price);
    }
    frontier.finish(initial)
}

#[cfg(test)]
mod tests {
    use super::admitted_directions;

    #[test]
    fn ordinary_schedule_never_invents_a_directional_conductor() {
        for occupied in [[false, false], [true, false], [false, true], [true, true]] {
            assert_eq!(admitted_directions(occupied, false), occupied);
        }
    }

    #[test]
    fn explicit_portable_admission_keeps_the_existing_forward_fallback() {
        assert_eq!(admitted_directions([false, false], true), [true, false]);
        assert_eq!(admitted_directions([true, false], true), [true, false]);
        assert_eq!(admitted_directions([false, true], true), [false, true]);
        assert_eq!(admitted_directions([true, true], true), [true, true]);
    }
}

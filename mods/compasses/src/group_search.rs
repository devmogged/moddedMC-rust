//! Explorer's Compass group planning independent of the host ABI.
//! A group is a structure set, not a tag or a name prefix.
use super::structure_search;
use moddedmc_api::{Pos, worldgen_lookup::Lookup};
use std::collections::HashMap;

/// Registry order and member order are significant: the original mod resolves
/// a found structure's group to the first registered set containing it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub members: Vec<String>,
}

pub fn group_for<'a>(groups: &'a [Group], structure: &str) -> Option<&'a Group> {
    groups
        .iter()
        .find(|g| g.members.iter().any(|id| id == structure))
}

/// GroupSorting compares Minecraft Identifiers (path first, then namespace).
/// Missing membership is a real sort key, not a group callers can search.
pub fn sort_key<'a>(groups: &'a [Group], structure: &str) -> (&'a str, &'a str) {
    let id = group_for(groups, structure)
        .map(|group| group.id.as_str())
        .unwrap_or("explorerscompass:none");
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    (path, namespace)
}

/// Upstream's group button is attached to a selectable individual structure.
/// Only offer first-set groups reached through a selectable member; do not
/// filter the group's full membership, which can contain hidden members.
pub fn offered_groups(groups: &[Group], targets: &[String]) -> Vec<usize> {
    let mut first = HashMap::new();
    for (index, group) in groups.iter().enumerate() {
        for member in &group.members {
            first.entry(member.as_str()).or_insert(index);
        }
    }
    let mut result: Vec<_> = targets
        .iter()
        .filter_map(|member| first.get(member.as_str()).copied())
        .collect();
    result.sort_unstable();
    result.dedup();
    result.sort_by(|&a, &b| groups[a].id.cmp(&groups[b].id));
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub index: u32,
    pub spacing: i32,
    pub members: Vec<String>,
}

/// Reproduce SearchWorkerManager's insertion-ordered placement-to-structures
/// map. Each member's placements come from the active generator, not just the
/// group set: a structure can participate in multiple sets. Empty placement
/// lists mean that member cannot generate in this dimension.
pub fn plan(
    group: &Group,
    mut placements: impl FnMut(&str) -> Option<Vec<(u32, i32)>>,
) -> Option<Vec<Placement>> {
    let mut result: Vec<Placement> = Vec::new();
    for member in &group.members {
        for (index, spacing) in placements(member)? {
            if spacing < 0 {
                return None;
            }
            if let Some(entry) = result.iter_mut().find(|p| p.index == index) {
                if entry.spacing != spacing {
                    return None;
                }
                if !entry.members.contains(member) {
                    entry.members.push(member.clone());
                }
            } else {
                result.push(Placement {
                    index,
                    spacing,
                    members: vec![member.clone()],
                });
            }
        }
    }
    Some(result)
}

/// Returns the actual weighted structure selected for the chunk, never just
/// the requested set or an arbitrary member. A valid but unwanted winner is
/// a negative candidate; it must not cause another member to be generated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub position: Pos,
    pub structure: String,
}

pub trait Resolver {
    fn candidate(&mut self, placement: u32, x: i32, z: i32) -> Option<Pos>;
    fn rings(&mut self, placement: u32) -> Lookup<Vec<Pos>>;
    /// The host must test the actual weighted start for this placement, not
    /// independently try to generate the requested structure.
    fn start(&mut self, placement: u32, member: &str, x: i32, z: i32) -> Lookup<Pos>;
}

/// Reuses the single-target spiral/ring worker. In particular, placements
/// run sequentially and the first successful worker wins, rather than taking
/// the globally closest result across different placements.
pub struct Search {
    inner: structure_search::Search,
    plan: Vec<Placement>,
    probe: Option<Probe>,
    best_match: Option<Match>,
}

#[derive(Clone, Copy)]
struct Probe {
    placement: u32,
    x: i32,
    z: i32,
    member: usize,
}

impl Search {
    pub fn with_limits(
        origin: Pos,
        previous: Vec<Pos>,
        plan: Vec<Placement>,
        max_radius: i32,
        max_samples: u32,
    ) -> Self {
        let inner = structure_search::Search::with_limits(
            origin,
            previous,
            plan.iter().map(|p| (p.index, p.spacing)).collect(),
            max_radius,
            max_samples,
        );
        Self {
            inner,
            plan,
            probe: None,
            best_match: None,
        }
    }

    pub fn progress(&self) -> (u32, Option<i32>) {
        self.inner.progress()
    }

    pub fn failure_progress(&self) -> (u32, Option<i32>) {
        self.inner.failure_progress()
    }

    pub fn advance(&mut self, resolver: &mut impl Resolver) -> Lookup<Match> {
        let mut adapter = Adapter {
            resolver,
            plan: &self.plan,
            probe: &mut self.probe,
            best_match: &mut self.best_match,
            matched: None,
        };
        match self.inner.advance(&mut adapter) {
            Lookup::Found(pos) => adapter
                .best_match
                .as_ref()
                .filter(|m| m.position == pos)
                .cloned()
                .map_or(Lookup::Unavailable, Lookup::Found),
            Lookup::Pending => Lookup::Pending,
            Lookup::Absent => Lookup::Absent,
            Lookup::Unavailable => Lookup::Unavailable,
        }
    }
}

struct Adapter<'a, R> {
    resolver: &'a mut R,
    plan: &'a [Placement],
    probe: &'a mut Option<Probe>,
    best_match: &'a mut Option<Match>,
    matched: Option<Match>,
}

impl<R: Resolver> structure_search::Resolver for Adapter<'_, R> {
    fn candidate(&mut self, placement: u32, x: i32, z: i32) -> Option<Pos> {
        self.resolver.candidate(placement, x, z)
    }

    fn rings(&mut self, placement: u32) -> Lookup<Vec<Pos>> {
        self.resolver.rings(placement)
    }

    fn start(&mut self, placement: u32, x: i32, z: i32) -> Lookup<Pos> {
        let Some(entry) = self.plan.iter().find(|p| p.index == placement) else {
            return Lookup::Unavailable;
        };
        let mut probe = self
            .probe
            .take()
            .filter(|p| (p.placement, p.x, p.z) == (placement, x, z))
            .unwrap_or(Probe {
                placement,
                x,
                z,
                member: 0,
            });
        let Some(member) = entry.members.get(probe.member) else {
            return Lookup::Absent;
        };
        // Exactly one potentially expensive host lookup per advance.
        match self.resolver.start(placement, member, x, z) {
            Lookup::Found(pos) => {
                self.matched = Some(Match {
                    position: pos,
                    structure: member.clone(),
                });
                Lookup::Found(pos)
            }
            Lookup::Absent => {
                probe.member += 1;
                if probe.member < entry.members.len() {
                    *self.probe = Some(probe);
                    Lookup::Pending
                } else {
                    Lookup::Absent
                }
            }
            Lookup::Pending => {
                *self.probe = Some(probe);
                Lookup::Pending
            }
            Lookup::Unavailable => {
                *self.probe = Some(probe);
                Lookup::Unavailable
            }
        }
    }

    fn accept(&mut self, position: Pos) {
        *self.best_match = self.matched.take().filter(|m| m.position == position);
    }
}

#[cfg(test)]
mod tests {
    use super::{Group, sort_key};

    #[test]
    fn group_order_uses_first_membership_and_an_identifier_for_unplaced_structures() {
        let group = |id: &str, members: &[&str]| Group {
            id: id.to_owned(),
            members: members.iter().map(|s| (*s).to_owned()).collect(),
        };
        let groups = [
            group("zzz:alpha", &["one", "two"]),
            group("aaa:omega", &["one", "last"]),
            group("aaa:alpha", &["first"]),
        ];
        let mut targets = ["last", "two", "unplaced", "one", "first"];
        targets.sort_by_cached_key(|target| sort_key(&groups, target));
        assert_eq!(targets, ["first", "two", "one", "unplaced", "last"]);
        assert_eq!(sort_key(&groups, "unplaced"), ("none", "explorerscompass"));
    }
}

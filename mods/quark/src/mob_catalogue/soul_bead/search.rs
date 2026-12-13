//! ChunkGenerator.findNearestMapStructure, advanced one saved-start query at a time.
use std::collections::BTreeMap;

use moddedmc_api::{
    Pos,
    content::World,
    tags::Tags,
    worldgen_lookup::{Lookup, Structures},
};

const MAX_RADIUS: i32 = 100;
const TARGETS: &str = "quark:soul_bead_target";

#[derive(Default)]
struct Perimeter {
    x: i32,
    z: i32,
}

impl Perimeter {
    fn start(radius: i32) -> Self {
        Self {
            x: -radius,
            z: -radius,
        }
    }

    // The Java loop is X-major and skips the interior of each square.
    fn next(&mut self, radius: i32) -> bool {
        if self.z < radius {
            self.z = if self.x.abs() == radius {
                self.z + 1
            } else {
                radius
            };
        } else if self.x < radius {
            self.x += 1;
            self.z = -radius;
        } else {
            return false;
        }
        true
    }
}

struct Placement {
    id: u32,
    spacing: i32,
    targets: Vec<String>,
}

pub(super) struct Search {
    origin: Pos,
    placements: Vec<Placement>,
    placement: usize,
    member: usize,
    radius: i32,
    edge: Perimeter,
    rings: Option<std::vec::IntoIter<Pos>>,
    candidate: Option<Pos>,
    best: Option<Pos>,
    found_spread: bool,
}

impl Search {
    pub(super) fn new(api: Structures, tags: Tags, world: World<'_>, origin: Pos) -> Option<Self> {
        let mut groups = BTreeMap::<(i32, u32), Vec<String>>::new();
        for target in tags.values("worldgen/structure", TARGETS)? {
            // A tag can include structures from an optional mod absent from this world.
            for (id, spacing) in api.placements(world, &target).unwrap_or_default() {
                groups
                    .entry((spacing, id))
                    .or_default()
                    .push(target.clone());
            }
        }
        if groups.is_empty() {
            return None;
        }
        Some(Self {
            origin,
            placements: groups
                .into_iter()
                .map(|((spacing, id), targets)| Placement {
                    id,
                    spacing,
                    targets,
                })
                .collect(),
            placement: 0,
            member: 0,
            radius: 0,
            edge: Perimeter::default(),
            rings: None,
            candidate: None,
            best: None,
            found_spread: false,
        })
    }

    fn next_placement(&mut self) {
        self.member = 0;
        self.candidate = None;
        self.rings = None;
        self.placement += 1;
        self.edge = Perimeter::start(self.radius);
    }

    pub(super) fn advance(&mut self, api: Structures, world: World<'_>) -> Lookup<Pos> {
        if self.placement == self.placements.len() {
            let first_spread = self.placements.partition_point(|p| p.spacing == 0);
            if self.found_spread
                || self.radius >= MAX_RADIUS
                || first_spread == self.placements.len()
            {
                return self.best.map_or(Lookup::Absent, Lookup::Found);
            }
            self.placement = first_spread;
            self.radius += 1;
            self.edge = Perimeter::start(self.radius);
        }

        let scan = &self.placements[self.placement];
        let ring = scan.spacing == 0;
        let candidate = if let Some(candidate) = self.candidate {
            candidate
        } else if ring {
            if self.rings.is_none() {
                match api.ring_chunks(world, scan.id) {
                    Lookup::Found(chunks) => self.rings = Some(chunks.into_iter()),
                    Lookup::Pending => return Lookup::Pending,
                    Lookup::Unavailable => return Lookup::Unavailable,
                    Lookup::Absent => {
                        self.next_placement();
                        return Lookup::Pending;
                    }
                }
            }
            let Some(chunk) = self.rings.as_mut().and_then(Iterator::next) else {
                self.next_placement();
                return Lookup::Pending;
            };
            chunk
        } else {
            let x = self.origin.x.div_euclid(16) + self.edge.x * scan.spacing;
            let z = self.origin.z.div_euclid(16) + self.edge.z * scan.spacing;
            let Some(chunk) = api.spread_candidate(world, scan.id, x, z) else {
                return Lookup::Unavailable;
            };
            chunk
        };
        self.candidate = Some(candidate);
        match api.structure_start(
            world,
            scan.id,
            &scan.targets[self.member],
            candidate.x,
            candidate.z,
        ) {
            Lookup::Pending => return Lookup::Pending,
            Lookup::Unavailable => return Lookup::Unavailable,
            Lookup::Found(pos) => {
                let distance = |p: Pos| {
                    let x = i64::from(p.x) - i64::from(self.origin.x);
                    let y = i64::from(p.y) - i64::from(self.origin.y);
                    let z = i64::from(p.z) - i64::from(self.origin.z);
                    x * x + y * y + z * z
                };
                if self.best.is_none_or(|best| distance(pos) < distance(best)) {
                    self.best = Some(pos);
                }
                if !ring {
                    self.found_spread = true;
                    self.next_placement();
                    return Lookup::Pending;
                }
            }
            Lookup::Absent => {
                self.member += 1;
                if self.member < scan.targets.len() {
                    return Lookup::Pending;
                }
            }
        }
        self.candidate = None;
        self.member = 0;
        if !ring && !self.edge.next(self.radius) {
            self.next_placement();
        }
        Lookup::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_order_includes_corners_once_and_skips_inner_chunks() {
        let mut edge = Perimeter::start(0);
        assert!(!edge.next(0));
        let mut edge = Perimeter::start(2);
        let mut visited = vec![(edge.x, edge.z)];
        while edge.next(2) {
            visited.push((edge.x, edge.z));
        }
        assert_eq!(
            visited,
            [
                (-2, -2),
                (-2, -1),
                (-2, 0),
                (-2, 1),
                (-2, 2),
                (-1, -2),
                (-1, 2),
                (0, -2),
                (0, 2),
                (1, -2),
                (1, 2),
                (2, -2),
                (2, -1),
                (2, 0),
                (2, 1),
                (2, 2)
            ]
        );
    }
}

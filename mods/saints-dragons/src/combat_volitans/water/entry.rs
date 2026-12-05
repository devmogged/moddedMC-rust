//! DragonWaterEntryTargeting and the short ground-to-water handoff (0.9.88).
use super::{Point, anchor, clear_bounds};
use crate::{
    MOB_AI,
    flight::{add, cell, length_squared, offset},
};
use moddedmc_api::{
    Pos,
    content::World,
    entities::{Entity, EntityBody, EntityView},
};
use std::collections::HashSet;

const DIRECTIONS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

#[derive(Clone, Copy)]
struct Destination {
    land: Point,
    water: Point,
}

#[derive(Clone, Copy)]
struct Profile {
    radius: i32,
    detour: f64,
    transition_ticks: u64,
    all_rings: bool,
}

const COMBAT: Profile = Profile {
    radius: 32,
    detour: 4.0,
    transition_ticks: 30,
    all_rings: false,
};
const ROOST: Profile = Profile {
    radius: 28,
    detour: 2.0,
    transition_ticks: 40,
    all_rings: true,
};
const PREFERENCE: Profile = Profile {
    radius: 20,
    detour: 30.0,
    transition_ticks: 40,
    all_rings: true,
};

#[derive(Default)]
pub(crate) struct Entry {
    target: Option<i32>,
    destination: Option<Destination>,
    started: Option<u64>,
    path_requested: Option<u64>,
    path_start_distance: f64,
    retry: u64,
    rejected_until: u64,
    rejected: HashSet<(i32, i32, i32)>,
    search: Option<Search>,
    failures: u8,
    failed: bool,
}

struct Search {
    origin: Pos,
    target: Point,
    surface_y: i32,
    radius: i32,
    index: i32,
    best: Option<(Destination, f64)>,
}

impl Entry {
    pub(crate) fn tick_preference(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        now: u64,
    ) -> bool {
        if self.failed {
            return false;
        }
        let destination = self.search.as_ref().map_or(view.position, |s| s.target);
        self.tick_destination(world, mob, view, destination, now, PREFERENCE)
    }

    pub(crate) fn roost() -> Self {
        Self {
            failures: 1,
            ..Self::default()
        }
    }

    pub(crate) fn entering(&self) -> bool {
        self.started.is_some()
    }

    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        target: i32,
        visible: bool,
        now: u64,
    ) -> bool {
        if self.target != Some(target) {
            *self = Self {
                target: Some(target),
                ..Self::default()
            };
        }
        let Some(a) =
            anchor(world, target).filter(|a| a.wet && visible && !super::wet(world, view.position))
        else {
            *self = Self::default();
            return false;
        };
        self.tick_destination(world, mob, view, a.position, now, COMBAT)
    }

    /// ReturnToRoostBehaviour scans every ring and scores against the dry home
    /// destination, rather than the nearest ring around a submerged attack target.
    pub(crate) fn tick_roost(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        destination: Point,
        now: u64,
    ) -> bool {
        if super::wet(world, view.position) || self.failed {
            return false;
        }
        self.tick_destination(world, mob, view, destination, now, ROOST)
    }

    fn tick_destination(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        destination: Point,
        now: u64,
        profile: Profile,
    ) -> bool {
        let Some(ai) = MOB_AI.get() else { return false };
        let Some(body) = mob.body() else { return false };
        let width = body.max[0] - body.min[0];
        let height = body.max[1] - body.min[1];
        if !profile.all_rings && now >= self.rejected_until {
            self.rejected.clear();
        }
        if now < self.retry {
            ai.stop(mob);
            return true;
        }
        if let Some(d) = self.destination {
            let close = length_squared(offset(d.land, view.position))
                <= (width * 0.75 + 1.0).max(2.5).powi(2);
            if close || self.started.is_some() {
                let start = *self.started.get_or_insert(now);
                if now.saturating_sub(start) >= profile.transition_ticks {
                    self.reject(d, now, profile);
                    ai.stop(mob);
                    return !self.failed;
                }
                ai.stop(mob);
                let horizontal = [
                    d.water[0] - view.position[0],
                    0.0,
                    d.water[2] - view.position[2],
                ];
                if length_squared(horizontal) > 1e-4 {
                    let dir = super::unit(horizontal);
                    // shortcut: collision inferred from the next body step; native move control/malus is not exposed.
                    let shift = dir.map(|v| v * 0.34);
                    let blocked = !mob.can_move_by(shift);
                    let boost = if blocked { 0.45 } else { 0.34 };
                    super::motion(
                        mob,
                        [
                            view.motion[0] * 0.4 + dir[0] * boost,
                            if view.on_ground {
                                view.motion[1].max(0.20)
                            } else {
                                view.motion[1]
                            },
                            view.motion[2] * 0.4 + dir[2] * boost,
                        ],
                    );
                }
                return true;
            }
            if self
                .path_requested
                .is_some_and(|t| now.saturating_sub(t) >= 5)
                && mob
                    .navigation_state()
                    .is_some_and(|nav| nav.stuck || (nav.idle && (nav.done || !nav.path_found)))
            {
                let remaining = length_squared(offset(d.land, view.position)).sqrt();
                if profile.all_rings && self.path_start_distance - remaining >= 2.0 {
                    self.path_requested = None;
                } else {
                    self.reject(d, now, profile);
                    return !self.failed;
                }
            }
            if self.path_requested.is_none() {
                self.path_requested = Some(now);
                self.path_start_distance = length_squared(offset(d.land, view.position)).sqrt();
                if !ai.walk_to(mob, d.land, if profile.all_rings { 1.0 } else { 1.2 }) {
                    self.reject(d, now, profile);
                }
            }
            return !self.failed;
        }
        if self
            .search
            .as_ref()
            .is_none_or(|s| length_squared(offset(s.target, destination)) > 16.0)
        {
            let target_pos = cell(destination);
            let origin = cell(view.position);
            let top = origin.y.max(target_pos.y) + 8;
            let bottom = origin.y.min(target_pos.y) - 16;
            let surface_y = if profile.all_rings {
                Some(origin.y)
            } else {
                (bottom..=top).rev().find(|y| {
                    surface_water(
                        world,
                        Pos {
                            y: *y,
                            ..target_pos
                        },
                    )
                })
            };
            let Some(surface_y) = surface_y else {
                self.retry = now + 20;
                ai.stop(mob);
                return true;
            };
            self.search = Some(Search {
                origin,
                target: destination,
                surface_y,
                radius: 1,
                index: 0,
                best: None,
            });
        }
        let s = self.search.as_mut().expect("initialized search");
        // Spread the original 32-ring scan across ticks to bound synchronous ABI traffic.
        for _ in 0..64 {
            let (dx, dz) = ring_point(s.radius, s.index);
            let p = Pos {
                x: s.origin.x + dx,
                y: s.surface_y,
                z: s.origin.z + dz,
            };
            if let Some(d) = evaluate(
                world,
                mob,
                body,
                view.position,
                p,
                width,
                height,
                &self.rejected,
                profile.all_rings,
            ) {
                let entry_dist = length_squared(offset(d.water, s.target));
                if entry_dist.sqrt()
                    <= length_squared(offset(view.position, s.target)).sqrt() + profile.detour
                {
                    let score = entry_dist * 4.0 + length_squared(offset(d.land, view.position));
                    if s.best.is_none_or(|(_, old)| score < old) {
                        s.best = Some((d, score));
                    }
                }
            }
            s.index += 1;
            if s.index == s.radius * 8 {
                let last_ring = s.radius == profile.radius;
                if (!profile.all_rings || last_ring)
                    && let Some((d, _)) = s.best
                {
                    self.destination = Some(d);
                    self.search = None;
                    self.path_requested = None;
                    break;
                }
                s.index = 0;
                s.radius += 1;
                if s.radius > profile.radius {
                    self.search = None;
                    self.retry = now + 20;
                    self.failed = profile.all_rings;
                    break;
                }
            }
        }
        ai.stop(mob);
        !self.failed
    }

    fn reject(&mut self, d: Destination, now: u64, profile: Profile) {
        let p = cell(d.land);
        self.rejected.insert((p.x, p.y, p.z));
        self.rejected_until = now + 100;
        self.retry = now + if profile.all_rings { 0 } else { 20 };
        self.destination = None;
        self.started = None;
        self.path_requested = None;
        self.search = None;
        if profile.all_rings {
            self.failures += 1;
            self.failed = self.failures >= 5;
        }
    }
}

fn ring_point(r: i32, index: i32) -> (i32, i32) {
    let edge = 4 * r + 2;
    if index < edge {
        (index / 2 - r, if index % 2 == 0 { -r } else { r })
    } else {
        let i = index - edge;
        (if i % 2 == 0 { -r } else { r }, i / 2 - r + 1)
    }
}

fn surface_water(world: World<'_>, p: Pos) -> bool {
    let at = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
    super::wet(world, at)
        && !super::wet(world, add(at, [0.0, 1.0, 0.0]))
        && world.collision_shape(p).is_some_and(|s| s.is_empty())
}

fn surface(world: World<'_>, p: Pos, range: i32) -> Option<Pos> {
    (p.y - range..=p.y + range)
        .rev()
        .map(|y| Pos { y, ..p })
        .find(|p| surface_water(world, *p))
}

fn land(world: World<'_>, p: Pos, height: f64) -> Option<Pos> {
    [0, 1, -1, 2, -2]
        .into_iter()
        .map(|dy| Pos { y: p.y + dy, ..p })
        .find(|p| {
            world
                .collision_shape(Pos { y: p.y - 1, ..*p })
                .is_some_and(|s| !s.is_empty())
                && (0..(height.ceil() as i32).max(2)).all(|dy| {
                    let p = Pos { y: p.y + dy, ..*p };
                    world.fluid_id(p).as_deref() == Some("minecraft:empty")
                        && world.collision_shape(p).is_some_and(|s| s.is_empty())
                })
        })
}

#[allow(clippy::too_many_arguments)]
fn evaluate(
    world: World<'_>,
    mob: Entity<'_>,
    body: EntityBody,
    from: Point,
    p: Pos,
    width: f64,
    height: f64,
    rejected: &HashSet<(i32, i32, i32)>,
    roost: bool,
) -> Option<Destination> {
    let margin = (width * 0.5).ceil().max(1.0) as i32;
    for (dx, dz) in DIRECTIONS {
        let Some(adj) = surface(
            world,
            Pos {
                x: p.x + dx,
                z: p.z + dz,
                ..p
            },
            4,
        ) else {
            continue;
        };
        let Some(edge) = land(world, Pos { y: adj.y + 1, ..p }, height) else {
            continue;
        };
        let Some(water) = surface(
            world,
            Pos {
                x: edge.x + dx * (margin + 1),
                z: edge.z + dz * (margin + 1),
                y: adj.y,
            },
            if roost { 2 } else { 4 },
        ) else {
            continue;
        };
        if (water.y - adj.y).abs() > 2 {
            continue;
        }
        let Some(land) = land(
            world,
            Pos {
                x: edge.x - dx * margin,
                z: edge.z - dz * margin,
                ..edge
            },
            height,
        ) else {
            continue;
        };
        if rejected.contains(&(land.x, land.y, land.z)) {
            continue;
        }
        let water = [
            f64::from(water.x) + 0.5,
            f64::from(water.y) + 0.5,
            f64::from(water.z) + 0.5,
        ];
        let shift = offset(water, from);
        if !mob
            .collision_box_clear(water, add(body.min, shift), add(body.max, shift))
            .unwrap_or_else(|| clear_bounds(world, add(body.min, shift), add(body.max, shift)))
        {
            continue;
        }
        return Some(Destination {
            land: [
                f64::from(land.x) + 0.5,
                f64::from(land.y),
                f64::from(land.z) + 0.5,
            ],
            water,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roost_entry_rejects_four_alternatives_after_initial_ground_failure() {
        let mut entry = Entry::roost();
        for i in 0..4 {
            let d = Destination {
                land: [f64::from(i), 64.0, 0.0],
                water: [f64::from(i), 63.0, 1.0],
            };
            entry.reject(d, 100 + i as u64, ROOST);
            assert_eq!(entry.failed, i == 3);
        }
        assert_eq!(entry.rejected.len(), 4);
    }

    #[test]
    fn ring_visits_each_boundary_column_once() {
        for r in 1..=32 {
            let columns: HashSet<_> = (0..r * 8).map(|i| ring_point(r, i)).collect();
            assert_eq!(columns.len(), (r * 8) as usize);
            assert!(columns.iter().all(|(x, z)| x.abs().max(z.abs()) == r));
        }
    }
}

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

#[derive(Default)]
pub(crate) struct Entry {
    target: Option<i32>,
    destination: Option<Destination>,
    started: Option<u64>,
    path_requested: Option<u64>,
    retry: u64,
    rejected_until: u64,
    rejected: HashSet<(i32, i32, i32)>,
    search: Option<Search>,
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
        let Some(ai) = MOB_AI.get() else { return false };
        let Some(body) = mob.body() else { return false };
        let width = body.max[0] - body.min[0];
        let height = body.max[1] - body.min[1];
        if now >= self.rejected_until {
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
                if now.saturating_sub(start) >= 30 {
                    self.reject(d, now);
                    ai.stop(mob);
                    return true;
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
                && mob.navigation_state().is_some_and(|nav| {
                    nav.stuck || (nav.idle && (nav.done || !nav.path_found))
                })
            {
                self.reject(d, now);
                return true;
            }
            if self.path_requested.is_none() {
                self.path_requested = Some(now);
                ai.walk_to(mob, d.land, 1.2);
            }
            return true;
        }
        if self
            .search
            .as_ref()
            .is_none_or(|s| length_squared(offset(s.target, a.position)) > 16.0)
        {
            let target_pos = cell(a.position);
            let origin = cell(view.position);
            let top = origin.y.max(target_pos.y) + 8;
            let bottom = origin.y.min(target_pos.y) - 16;
            let Some(surface_y) = (bottom..=top).rev().find(|y| {
                surface_water(
                    world,
                    Pos {
                        y: *y,
                        ..target_pos
                    },
                )
            }) else {
                self.retry = now + 20;
                ai.stop(mob);
                return true;
            };
            self.search = Some(Search {
                origin,
                target: a.position,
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
            ) {
                let entry_dist = length_squared(offset(d.water, s.target));
                if entry_dist.sqrt() <= length_squared(offset(view.position, s.target)).sqrt() + 4.0
                {
                    let score = entry_dist * 4.0 + length_squared(offset(d.land, view.position));
                    if s.best.is_none_or(|(_, old)| score < old) {
                        s.best = Some((d, score));
                    }
                }
            }
            s.index += 1;
            if s.index == s.radius * 8 {
                if let Some((d, _)) = s.best {
                    self.destination = Some(d);
                    self.search = None;
                    self.path_requested = None;
                    break;
                }
                s.index = 0;
                s.radius += 1;
                if s.radius > 32 {
                    self.search = None;
                    self.retry = now + 20;
                    break;
                }
            }
        }
        ai.stop(mob);
        true
    }

    fn reject(&mut self, d: Destination, now: u64) {
        let p = cell(d.land);
        self.rejected.insert((p.x, p.y, p.z));
        self.rejected_until = now + 100;
        self.retry = now + 20;
        self.destination = None;
        self.started = None;
        self.path_requested = None;
        self.search = None;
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

fn surface(world: World<'_>, p: Pos) -> Option<Pos> {
    (p.y - 4..=p.y + 4)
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

fn evaluate(
    world: World<'_>,
    mob: Entity<'_>,
    body: EntityBody,
    from: Point,
    p: Pos,
    width: f64,
    height: f64,
    rejected: &HashSet<(i32, i32, i32)>,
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
    fn ring_visits_each_boundary_column_once() {
        for r in 1..=32 {
            let columns: HashSet<_> = (0..r * 8).map(|i| ring_point(r, i)).collect();
            assert_eq!(columns.len(), (r * 8) as usize);
            assert!(columns.iter().all(|(x, z)| x.abs().max(z.abs()) == r));
        }
    }
}

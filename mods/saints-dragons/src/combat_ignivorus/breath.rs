//! Traveling fire sections from Java ExpandingBreathSection/SweptBreathStream.
use super::{add, length, scale, unit};
use crate::{ENTITIES, MOB_AI, MOBS, abilities, combat_raevyx::learning};
use moddedmc_api::{
    abi::{CollisionBox, Pos},
    content::World,
    entities::Entity,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

type Vec3 = [f64; 3];
type Key = (usize, [u8; 16]);
#[derive(Default)]
struct Stream {
    sections: Vec<Section>,
    next_hits: HashMap<[u8; 16], i64>,
    last_emit: Option<i64>,
    last_tick: Option<i64>,
}
static STREAMS: LazyLock<Mutex<HashMap<Key, Stream>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct Section {
    origin: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    distance: f64,
    open: [bool; 25],
    token: u64,
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn half(distance: f64) -> f64 {
    (0.6 + 0.3 * distance).min(8.0)
}
fn key(world: World<'_>, mob: Entity<'_>) -> Option<Key> {
    Some((world.id(), MOBS.get()?.uuid(mob)?))
}
pub(super) fn emit(world: World<'_>, mob: Entity<'_>, origin: Vec3, direction: Vec3, token: u64) {
    if length(direction) < 0.0001 {
        return;
    }
    let Some(key) = key(world, mob) else {
        return;
    };
    let now = super::now();
    let mut streams = STREAMS.lock().unwrap_or_else(|e| e.into_inner());
    streams.retain(|_, s| s.last_emit.is_some_and(|t| now.saturating_sub(t) <= 50));
    let s = streams.entry(key).or_default();
    if s.last_emit == Some(now) {
        return;
    }
    s.last_emit = Some(now);
    let forward = unit(direction);
    let reference = if forward[1].abs() > 0.99 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let right = unit(cross(forward, reference));
    let up = unit(cross(right, forward));
    if s.sections.len() >= 40 {
        s.sections.remove(0);
    }
    s.sections.push(Section {
        origin,
        forward,
        right,
        up,
        distance: 0.,
        open: [true; 25],
        token,
    });
}

struct Sweep {
    start: Vec3,
    end: Vec3,
    from: Vec3,
    to: Vec3,
    stop: f64,
}
impl Sweep {
    // Intersect both linear inequalities per axis with the interval [0,1].
    // Unlike a ray through a static box, the lane expands during the tick.
    fn contact(&self, b: CollisionBox) -> f64 {
        let (mut low, mut high) = (0.0_f64, 1.0_f64);
        for i in 0..3 {
            let delta = self.end[i] - self.start[i];
            let growth = self.to[i] - self.from[i];
            for (value, slope) in [
                (self.start[i] + self.from[i] - b.min[i], delta + growth),
                (b.max[i] - self.start[i] + self.from[i], growth - delta),
            ] {
                if slope.abs() < 1e-10 {
                    if value < 0.0 {
                        return f64::INFINITY;
                    }
                } else if slope > 0.0 {
                    low = low.max(-value / slope);
                } else {
                    high = high.min(-value / slope);
                }
                if low > high {
                    return f64::INFINITY;
                }
            }
        }
        low
    }
}
impl Section {
    fn extent(&self, half: f64) -> Vec3 {
        std::array::from_fn(|i| {
            (self.right[i].abs() + self.up[i].abs()) * half + self.forward[i].abs() * 0.08
        })
    }
    fn finished(&self) -> bool {
        self.distance >= 96.0 || !self.open.iter().any(|v| *v)
    }
    fn advance(
        &mut self,
        world: World<'_>,
        cache: &mut HashMap<Pos, Option<Vec<CollisionBox>>>,
    ) -> Option<(CollisionBox, Vec<Sweep>)> {
        let next = (self.distance + 4.0).min(96.0);
        let start = add(self.origin, scale(self.forward, self.distance));
        let end = add(self.origin, scale(self.forward, next));
        let extent = self.extent(half(next));
        let bounds = CollisionBox {
            min: std::array::from_fn(|i| start[i].min(end[i]) - extent[i]),
            max: std::array::from_fn(|i| start[i].max(end[i]) + extent[i]),
        };
        let lo = crate::flight::cell(bounds.min);
        let hi = crate::flight::cell(bounds.max);
        let mut obstacles = Vec::new();
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    let pos = Pos { x, y, z };
                    let Some(shapes) = cache
                        .entry(pos)
                        .or_insert_with(|| world.collision_shape(pos))
                    else {
                        self.open.fill(false);
                        return None;
                    };
                    let offset = [f64::from(x), f64::from(y), f64::from(z)];
                    obstacles.extend(shapes.iter().map(|b| CollisionBox {
                        min: add(b.min, offset),
                        max: add(b.max, offset),
                    }));
                }
            }
        }
        let from = self.extent(half(self.distance) / 5.0);
        let to = self.extent(half(next) / 5.0);
        let mut sweeps = Vec::with_capacity(25);
        for lane in 0..25 {
            if !self.open[lane] {
                continue;
            }
            let u = (2.0 * (lane % 5) as f64 + 1.0) / 5.0 - 1.0;
            let v = (2.0 * (lane / 5) as f64 + 1.0) / 5.0 - 1.0;
            let offset = add(scale(self.right, u), scale(self.up, v));
            let mut sweep = Sweep {
                start: add(start, scale(offset, half(self.distance))),
                end: add(end, scale(offset, half(next))),
                from,
                to,
                stop: f64::INFINITY,
            };
            sweep.stop = obstacles
                .iter()
                .map(|b| sweep.contact(*b))
                .fold(f64::INFINITY, f64::min);
            if sweep.stop.is_finite() {
                self.open[lane] = false;
            }
            sweeps.push(sweep);
        }
        self.distance = next;
        Some((bounds, sweeps))
    }
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(key), Some(entities), Some(mobs), Some(ai)) =
        (key(world, mob), ENTITIES.get(), MOBS.get(), MOB_AI.get())
    else {
        return;
    };
    let now = super::now();
    let Some(mut stream) = STREAMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key)
    else {
        return;
    };
    if stream.last_tick != Some(now) {
        stream.last_tick = Some(now);
        stream.next_hits.retain(|_, until| *until > now);
        let mut attempted = HashSet::new();
        let mut cache = HashMap::new();
        let damage =
            (crate::dragon_config::damage("ignivorus", "fire_breath", 80.0) * 0.5).max(0.0);
        for section in &mut stream.sections {
            if section.finished() {
                continue;
            }
            let Some((bounds, sweeps)) = section.advance(world, &mut cache) else {
                continue;
            };
            for id in entities.entities_in(world, bounds.min, bounds.max, mob.id()) {
                entities.with_entity(world, id, |target| {
                    if !abilities::enemy(world, mob, target) {
                        return;
                    }
                    let (Some(uuid), Some(body)) = (mobs.uuid(target), target.body()) else {
                        return;
                    };
                    if attempted.contains(&uuid) || stream.next_hits.contains_key(&uuid) {
                        return;
                    }
                    if !sweeps.iter().any(|s| {
                        let t = s.contact(CollisionBox {
                            min: body.min,
                            max: body.max,
                        });
                        t <= 1.0 && t < s.stop
                    }) {
                        return;
                    }
                    attempted.insert(uuid);
                    let kind = mobs.kind(target).unwrap_or_else(|| target.type_id());
                    if kind == "saintsdragons:ignivorus" && crate::eggs::is_juvenile(target) {
                        return;
                    }
                    let immune = crate::TAGS.get().is_some_and(|tags| {
                        tags.contains("entity_type", "saintsdragons:immune_to/fire", kind)
                    });
                    let hit = !immune && damage > 0.0 && ai.attack(world, mob, id, damage);
                    learning::contact_token(mob, section.token, uuid, hit);
                    if hit {
                        mobs.set_on_fire(target, 60);
                        stream.next_hits.insert(uuid, now + 10);
                    }
                });
            }
        }
        stream.sections.retain(|s| !s.finished());
    }
    // Keep the hit cooldown and emission guard after the last section expires.
    if !stream.sections.is_empty()
        || stream
            .last_emit
            .is_some_and(|t| now.saturating_sub(t) <= 40)
    {
        STREAMS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, stream);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expanding_lane_contact_is_continuous() {
        let sweep = Sweep {
            start: [0., 0., 0.],
            end: [4., 0., 0.],
            from: [0.1, 0.1, 0.1],
            to: [0.1, 1.0, 1.0],
            stop: f64::INFINITY,
        };
        assert!(
            sweep
                .contact(CollisionBox {
                    min: [2., 0.4, 0.],
                    max: [3., 0.5, 0.1]
                })
                .is_finite()
        );
        assert!(
            sweep
                .contact(CollisionBox {
                    min: [2., 2., 0.],
                    max: [3., 3., 0.1]
                })
                .is_infinite()
        );
    }
}

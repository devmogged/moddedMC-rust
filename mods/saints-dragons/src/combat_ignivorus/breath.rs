//! Traveling fire sections from Java ExpandingBreathSection/SweptBreathStream.
use super::{add, length, scale, sub, unit};
use crate::{ENTITIES, MOB_AI, MOBS, abilities, combat_raevyx::learning};
use moddedmc_api::{
    abi::{CollisionBox, Pos},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

type Vec3 = [f64; 3];
type Key = (usize, [u8; 16]);
#[derive(Default)]
struct Stream {
    sections: std::collections::VecDeque<Section>,
    next_hits: HashMap<[u8; 16], i64>,
    recent_impacts: HashMap<Pos, i64>,
    last_emit: Option<i64>,
    last_tick: Option<i64>,
}
static STREAMS: LazyLock<Mutex<HashMap<Key, Stream>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
// DragonUtilities.lastDirectCookingTick is shared by every dragon, not by stream.
type CookingTicks = HashMap<(usize, Pos), i64>;
static COOKING_TICKS: LazyLock<Mutex<CookingTicks>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn claim_cooking_hit(hits: &mut CookingTicks, world: usize, pos: Pos, now: i64) -> bool {
    hits.retain(|_, tick| *tick == now);
    hits.insert((world, pos), now).is_none()
}

struct Section {
    origin: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    distance: f64,
    open: [bool; 25],
    token: u64,
    breaking: bool,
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
// ExpandingBreathSection.java:116-131 uses Minecraft's BlockCollisions,
// which also visits adjacent cells whose collision shapes can protrude into the sweep.
fn terrain_cells(bounds: CollisionBox) -> impl Iterator<Item = (Pos, bool)> {
    let lo = crate::flight::cell(bounds.min);
    let hi = crate::flight::cell(bounds.max);
    (lo.x - 1..=hi.x + 1).flat_map(move |x| {
        (lo.y - 1..=hi.y + 1).flat_map(move |y| {
            (lo.z - 1..=hi.z + 1).map(move |z| {
                let inside = (lo.x..=hi.x).contains(&x)
                    && (lo.y..=hi.y).contains(&y)
                    && (lo.z..=hi.z).contains(&z);
                (Pos { x, y, z }, inside)
            })
        })
    })
}
fn key(world: World<'_>, mob: Entity<'_>) -> Option<Key> {
    Some((world.id(), MOBS.get()?.uuid(mob)?))
}
pub(super) fn clear(world: World<'_>, mob: Entity<'_>) {
    if let Some(key) = key(world, mob) {
        STREAMS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
    }
}
pub(super) fn emit(
    world: World<'_>,
    mob: Entity<'_>,
    origin: Vec3,
    direction: Vec3,
    token: u64,
    breaking: bool,
) {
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
        s.sections.pop_front();
    }
    s.sections.push_back(Section {
        origin,
        forward,
        right,
        up,
        distance: 0.,
        open: [true; 25],
        token,
        breaking,
    });
    if breaking {
        for section in &mut s.sections {
            section.breaking = true;
        }
    }
}

struct Sweep {
    start: Vec3,
    end: Vec3,
    from: Vec3,
    to: Vec3,
    stop: f64,
    impact: Option<(Pos, Vec3)>,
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
        let mut obstacles = Vec::new();
        for (pos, inside) in terrain_cells(bounds) {
            let Some(shapes) = cache
                .entry(pos)
                .or_insert_with(|| world.collision_shape(pos))
            else {
                if inside {
                    self.open.fill(false);
                    return None;
                }
                continue;
            };
            let offset = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
            obstacles.extend(shapes.iter().filter_map(|b| {
                let shape = CollisionBox {
                    min: add(b.min, offset),
                    max: add(b.max, offset),
                };
                (0..3)
                    .all(|i| shape.min[i] <= bounds.max[i] && shape.max[i] >= bounds.min[i])
                    .then_some((pos, shape))
            }));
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
                impact: None,
            };
            for (pos, b) in &obstacles {
                let t = sweep.contact(*b);
                if t < sweep.stop {
                    sweep.stop = t;
                    let point = add(sweep.start, scale(sub(sweep.end, sweep.start), t));
                    sweep.impact = Some((
                        *pos,
                        std::array::from_fn(|i| point[i].clamp(b.min[i], b.max[i])),
                    ));
                }
            }
            if sweep.stop.is_finite() {
                self.open[lane] = false;
            }
            sweeps.push(sweep);
        }
        self.distance = next;
        Some((bounds, sweeps))
    }
}

fn target_kind_allowed(kind: &str, juvenile: bool) -> bool {
    !abilities::village_defender(kind) && !(kind == "saintsdragons:ignivorus" && juvenile)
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
    // Java clears traveling fire when its emitter dies; an interrupted but
    // living emitter still has independent sections in flight.
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    if stream.last_tick != Some(now) {
        stream.last_tick = Some(now);
        stream.next_hits.retain(|_, until| *until > now);
        stream.recent_impacts.retain(|_, until| *until > now);
        let mut attempted = HashSet::new();
        let mut cache = HashMap::new();
        let mut cooking = HashSet::new();
        let mut breaking = Vec::new();
        let mut break_seen = HashSet::new();
        let mut ignition = Vec::new();
        let damage =
            (crate::dragon_config::damage("ignivorus", "fire_breath", 80.0) * 0.5).max(0.0);
        for section in &mut stream.sections {
            if section.finished() {
                continue;
            }
            let Some((bounds, sweeps)) = section.advance(world, &mut cache) else {
                continue;
            };
            for (pos, point) in sweeps.iter().filter_map(|s| s.impact) {
                cooking.insert(pos);
                if section.breaking && break_seen.insert(pos) {
                    let mut state = [moddedmc_api::content::UNLOADED_STATE];
                    if world.read(&[pos], &mut state) {
                        breaking.push((pos, state[0]));
                    }
                }
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    stream.recent_impacts.entry(pos)
                {
                    entry.insert(now + 10);
                    ignition.push(point);
                }
            }
            for id in entities.entities_in(world, bounds.min, bounds.max, mob.id()) {
                entities.with_entity(world, id, |target| {
                    if !abilities::enemy(world, mob, target) {
                        return;
                    }
                    let kind = mobs.kind(target).unwrap_or_else(|| target.type_id());
                    if !target_kind_allowed(kind, crate::eggs::is_juvenile(target)) {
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
        apply_terrain(world, mob, breaking, cooking, ignition);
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

fn apply_terrain(
    world: World<'_>,
    mob: Entity<'_>,
    breaking: Vec<(Pos, u32)>,
    cooking: HashSet<Pos>,
    ignition: Vec<Vec3>,
) {
    let griefing = crate::config::gameplay("dragonGriefingEnabled")
        && MOBS
            .get()
            .is_some_and(|m| m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true));
    if griefing {
        break_impacts(breaking, |pos, expected| {
            let mut state = [moddedmc_api::content::UNLOADED_STATE];
            if !world.read(&[pos], &mut state)
                || state[0] != expected
                || !world.destroy_speed(pos).is_some_and(|h| h >= 0.0)
                || world.block_entity(pos).is_some()
            {
                return None;
            }
            let name = crate::CONTENT
                .get()
                .and_then(|c| c.describe_state(state[0]))?;
            let id = name.split('[').next().unwrap_or(&name);
            if matches!(
                id,
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            ) || crate::TAGS
                .get()
                .is_some_and(|tags| tags.contains("block", "minecraft:dragon_immune", id))
            {
                return None;
            }
            Some(world.break_block_as_entity(mob, pos, expected, true) == Some(true))
        });
    }
    if let Some(containers) = crate::CONTAINERS.get() {
        let mut completed = false;
        for pos in cooking {
            if let Some(state) = containers.furnace_heat(world, pos, 0, 0) {
                let boost = match state.kind {
                    1 => 10,
                    2 | 3 => 20,
                    _ => continue,
                };
                if state.total > 0
                    && claim_cooking_hit(
                        &mut COOKING_TICKS.lock().unwrap_or_else(|e| e.into_inner()),
                        world.id(),
                        pos,
                        super::now(),
                    )
                {
                    completed |= containers
                        .furnace_heat(world, pos, boost, 40)
                        .is_some_and(|result| result.reached_end);
                }
            }
        }
        if completed {
            let rider = MOBS.get().and_then(|m| m.passengers(mob).first().copied());
            let awarded = rider.is_some_and(|id| {
                ENTITIES.get().is_some_and(|entities| {
                    entities
                        .with_entity(world, id, |player| {
                            if player.as_player().is_none() {
                                return false;
                            }
                            crate::advancements::award(
                                player,
                                "cook_with_fire_dragon",
                                "cook_with_fire_dragon",
                            );
                            true
                        })
                        .unwrap_or(false)
                })
            });
            if !awarded && let Some(owner) = crate::taming::owner(mob) {
                crate::advancements::award_uuid(
                    world,
                    owner,
                    "cook_with_fire_dragon",
                    "cook_with_fire_dragon",
                );
            }
        }
    }
    if griefing && crate::config::gameplay("fireDragonBlockIgnitionEnabled") {
        for point in ignition {
            ignite_impact(world, point);
        }
    }
}

// None means ineligible; a veto or unavailable host consumes an attempt, but
// only a successful exact-state removal consumes the break budget.
fn break_impacts(
    impacts: impl IntoIterator<Item = (Pos, u32)>,
    mut attempt: impl FnMut(Pos, u32) -> Option<bool>,
) {
    let (mut broken, mut attempts) = (0, 0);
    for (pos, expected) in impacts {
        if broken >= 8 || attempts >= 16 {
            break;
        }
        if let Some(success) = attempt(pos, expected) {
            attempts += 1;
            broken += usize::from(success);
        }
    }
}

fn ignite_impact(world: World<'_>, point: Vec3) {
    use moddedmc_api::content::{BlockUpdate, UPDATE_ALL, UPDATE_KNOWN_SHAPE};
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let Some(fire) = content.state("minecraft:fire") else {
        return;
    };
    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    let center = crate::flight::cell(point);
    let is_air = |pos| {
        let mut state = [moddedmc_api::content::UNLOADED_STATE];
        world.read(&[pos], &mut state) && air.contains(&Some(state[0]))
    };
    for z in -2..=2 {
        for y in -2..=2 {
            for x in -2..=2 {
                if crate::ai::random(100) >= 60 {
                    continue;
                }
                let mut pos = Pos {
                    x: center.x + x,
                    y: center.y + y,
                    z: center.z + z,
                };
                let cell = [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5,
                    f64::from(pos.z) + 0.5,
                ];
                if length(sub(cell, point)) > 1.2 {
                    continue;
                }
                if !is_air(pos) {
                    if crate::ai::random(100) >= 35 {
                        continue;
                    }
                    pos.y += 1;
                }
                if is_air(pos) && world.can_survive(pos, fire) == Some(true) {
                    world.write(&[BlockUpdate {
                        position: pos,
                        state: fire,
                        flags: UPDATE_ALL | UPDATE_KNOWN_SHAPE,
                    }]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_cooking_is_shared_between_streams_but_not_worlds_or_ticks() {
        let mut hits = HashMap::new();
        let pos = Pos { x: 1, y: 2, z: 3 };
        assert!(claim_cooking_hit(&mut hits, 1, pos, 10));
        assert!(!claim_cooking_hit(&mut hits, 1, pos, 10));
        assert!(claim_cooking_hit(&mut hits, 2, pos, 10));
        assert!(claim_cooking_hit(&mut hits, 1, pos, 11));
        assert_eq!(hits.len(), 1);
    }
    #[test]
    fn breath_queries_protruding_terrain_from_adjacent_cells() {
        // ExpandingBreathSection.java:116-131, 242-245: the terrain query
        // includes protruding shapes, and terrain wins ties with entity hits.
        let bounds = CollisionBox {
            min: [0., 1.2, 0.],
            max: [4., 1.4, 0.9],
        };
        let fence = Pos { x: 2, y: 0, z: 0 };
        assert!(terrain_cells(bounds).any(|(pos, inside)| pos == fence && !inside));
        assert!(
            terrain_cells(bounds).any(|(pos, inside)| pos == Pos { x: 2, y: 1, z: 0 } && inside)
        );
        let sweep = Sweep {
            start: [0., 1.3, 0.5],
            end: [4., 1.3, 0.5],
            from: [0.1; 3],
            to: [0.1; 3],
            stop: f64::INFINITY,
            impact: None,
        };
        let stop = sweep.contact(CollisionBox {
            min: [2.375, 0., 0.375],
            max: [2.625, 1.5, 0.625],
        });
        let target = sweep.contact(CollisionBox {
            min: [3., 1.2, 0.4],
            max: [3.5, 1.4, 0.6],
        });
        assert!(stop.is_finite() && stop < target && target <= 1.0);
    }
    #[test]
    fn breath_excludes_village_defenders_and_only_ignivorus_hatchlings() {
        for kind in [
            "minecraft:villager",
            "minecraft:wandering_trader",
            "minecraft:iron_golem",
        ] {
            assert!(!target_kind_allowed(kind, false));
        }
        assert!(!target_kind_allowed("saintsdragons:ignivorus", true));
        assert!(target_kind_allowed("saintsdragons:ignivorus", false));
        assert!(target_kind_allowed("saintsdragons:raevyx", true));
        assert!(target_kind_allowed("minecraft:zombie_villager", false));
    }

    #[test]
    fn break_budget_counts_vetoes_as_attempts_and_preserves_expected_state() {
        let impacts = (0..32).map(|x| (Pos { x, y: 0, z: 0 }, 42));
        let mut seen = Vec::new();
        break_impacts(impacts.clone(), |pos, expected| {
            assert_eq!(expected, 42);
            seen.push(pos.x);
            (pos.x >= 2).then_some(false)
        });
        assert_eq!(seen, (0..18).collect::<Vec<_>>());
        seen.clear();
        break_impacts(impacts, |pos, _| {
            seen.push(pos.x);
            Some(pos.x % 2 == 1)
        });
        assert_eq!(seen, (0..16).collect::<Vec<_>>());
    }

    #[test]
    fn expanding_lane_contact_is_continuous() {
        let sweep = Sweep {
            start: [0., 0., 0.],
            end: [4., 0., 0.],
            from: [0.1, 0.1, 0.1],
            to: [0.1, 1.0, 1.0],
            stop: f64::INFINITY,
            impact: None,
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

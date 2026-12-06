//! Caiman from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, Block, BlockMaterial, World},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Mobs, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:caiman";
pub const EGG: &str = "alexsmobs:caiman_egg";
pub const MELEE: u64 = 659901;
pub const BELLOW: u64 = 659902;
pub const SIT: u64 = 659903;
pub const BREEDING: u64 = 659904;
pub const FOLLOW: u64 = 659905;
pub const TEMPT: u64 = 659906;
pub const WATER: u64 = 659907;
pub const SWIM: u64 = 659908;
const BREED: &str = "alexsmobs:caiman_breedables";

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct State {
    swim: i32,
    cooldown: u16,
    bellow: u8,
    grab: i16,
    held: bool,
    owner: Option<[u8; 16]>,
    command: u8,
    sitting: bool,
    egg: bool,
    courtship: u8,
    owner_attack: bool,
    owner_hurt: i64,
    owner_hit: i64,
    destinations: [Option<[f64; 3]>; 2],
}
impl Default for State {
    fn default() -> Self {
        Self {
            swim: -1000,
            cooldown: 100 + super::random(1000) as u16,
            bellow: 0,
            grab: 0,
            held: false,
            owner: None,
            command: 0,
            sitting: false,
            egg: false,
            courtship: 0,
            owner_attack: false,
            owner_hurt: -1,
            owner_hit: -1,
            destinations: [None; 2],
        }
    }
}
impl State {
    fn load(e: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(e))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, e: Entity<'_>) {
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(e, &b);
        }
    }
    fn leave(&self, land_target: bool) -> bool {
        land_target || (self.swim > 600 && self.bellow == 0)
    }
    fn enter(&self, land_target: bool) -> bool {
        (!self.leave(land_target) && self.swim <= -1000) || self.cooldown == 0
    }
    fn grab_tick(&mut self, close: bool) -> bool {
        if self.grab < 0 {
            self.grab += 1;
        }
        self.held = close && self.grab >= 0;
        if !self.held {
            return false;
        }
        let hit = self.grab % 25 == 0;
        self.grab += 1;
        if self.grab
            > if self.owner.is_some() && self.owner_attack {
                300
            } else {
                2
            }
        {
            self.grab = -10;
        }
        hit
    }
    fn stop_bellow(&mut self, roll: u64) {
        self.bellow = 0;
        self.cooldown = 1000 + (roll % 1000) as u16;
    }
}
fn pos(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt()
}
fn wet(e: Entity<'_>) -> bool {
    e.flags() & abi::ENTITY_IN_WATER != 0
}
fn water(w: World<'_>, p: Pos) -> bool {
    matches!(
        w.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}
fn block(w: World<'_>, p: Pos) -> Option<String> {
    let mut state = [0];
    w.read(&[p], &mut state)
        .then(|| content::require().ok()?.describe_state(state[0]))
        .flatten()
}
fn tagged(category: &str, tag: &str, id: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains(category, tag, id))
}
fn air(w: World<'_>, p: Pos) -> bool {
    block(w, p).is_some_and(|s| {
        matches!(
            s.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    })
}
fn offset(radius: u64) -> i32 {
    super::random(radius * 2 + 1) as i32 - radius as i32
}
fn water_destination(w: World<'_>, p: Pos, leaving: bool) -> Option<[f64; 3]> {
    if leaving {
        // The host supplies block checks, rather than Java's LandRandomPos sampler.
        return (0..8).find_map(|_| {
            let q = Pos {
                x: p.x + offset(23),
                y: p.y + offset(7),
                z: p.z + offset(23),
            };
            (air(w, q)
                && !air(w, Pos { y: q.y - 1, ..q })
                && !water(w, Pos { y: q.y - 1, ..q })
                && (-2..=2).all(|dx| {
                    (-2..=2).all(|dz| {
                        (-1..=0).all(|dy| {
                            !water(
                                w,
                                Pos {
                                    x: q.x + dx,
                                    y: q.y + dy,
                                    z: q.z + dz,
                                },
                            )
                        })
                    })
                }))
            .then_some(center(q))
        });
    }
    (0..15).fold(None, |last, _| {
        let mut q = Pos {
            x: p.x + super::random(12) as i32 - 6,
            y: p.y + 3,
            z: p.z + super::random(12) as i32 - 6,
        };
        while q.y > 1 && air(w, q) {
            q.y -= 1;
        }
        if water(w, q) { Some(center(q)) } else { last }
    })
}
fn swim_destination(w: World<'_>, p: Pos) -> Option<[f64; 3]> {
    if super::random(10) < 3 {
        let mut q = p;
        while q.y < 320 && water(w, q) {
            q.y += 1;
        }
        if q.y > p.y && air(w, q) && air(w, Pos { y: q.y + 1, ..q }) {
            return Some(center(Pos { y: q.y - 1, ..q }));
        }
    }
    (0..16).find_map(|i| {
        let (r, h) = if i == 0 { (7, 3) } else { (10, 7) };
        let q = Pos {
            x: p.x + offset(r),
            y: p.y + offset(h),
            z: p.z + offset(r),
        };
        water(w, q).then_some(center(q))
    })
}
fn habitat(w: World<'_>, p: Pos) -> bool {
    block(w, p).is_some_and(|s| s == "minecraft:air")
        && block(w, Pos { y: p.y - 1, ..p }).is_some_and(|s| {
            let id = s.split('[').next().unwrap_or(&s);
            tagged("block", "minecraft:sand", id)
                || tagged("block", "alexsmobs:crocodile_spawns", id)
        })
}
fn nearest(
    w: World<'_>,
    e: Entity<'_>,
    radius: f64,
    pred: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let es = entities::require().ok()?;
    let at = e.view()?.position;
    es.entities_in(w, at.map(|x| x - radius), at.map(|x| x + radius), e.id())
        .into_iter()
        .filter_map(|id| {
            es.with_entity(w, id, |other| {
                let p = other.view()?.position;
                (distance(at, p) <= radius && pred(other)).then_some((id, p))
            })
            .flatten()
        })
        .min_by(|a, b| distance(at, a.1).total_cmp(&distance(at, b.1)))
}
fn valid(m: mobs::Mobs, e: Entity<'_>, other: Entity<'_>, owner: Option<[u8; 16]>) -> bool {
    other.flags() & entities::ENTITY_ALIVE != 0
        && other.is_attackable() == Some(true)
        && !matches!(m.game_mode(other), Some(1 | 3))
        && !m.allied(e, other)
        && owner.is_none_or(|o| {
            m.uuid(other) != Some(o)
                && m.pet_owner(other) != Some(o)
                && (m.kind(other) != Some(KIND) || State::load(other).owner != Some(o))
        })
}
fn motion(e: Entity<'_>, at: [f64; 3]) {
    e.change(&abi::EntityChange {
        mask: abi::SET_MOTION,
        motion: at,
        ..Default::default()
    });
}
fn pull(from: [f64; 3], target: [f64; 3], yaw: f32, velocity: [f64; 3]) -> [f64; 3] {
    let yaw = f64::from(yaw).to_radians();
    let x = from[0] - yaw.sin() - target[0];
    let z = from[2] + yaw.cos() - target[2];
    let len = x.hypot(z);
    let mut v = velocity.map(|x| x * 0.6_f32 as f64);
    if len > 1e-8 {
        v[0] += x / len * 0.35_f32 as f64;
        v[2] += z / len * 0.35_f32 as f64;
    }
    v
}
fn bellow_motion(depth: f64) -> f64 {
    if depth > 0.3_f32 as f64 {
        ((depth - 0.3_f32 as f64).powi(2) * 0.08_f32 as f64).min(0.04_f32 as f64)
    } else {
        -0.02_f32 as f64
    }
}
// shortcut: water contact exposes immersion flags, not the native fractional fluid height.
// Approximate height using the current water block surface.
fn depth(w: World<'_>, at: [f64; 3]) -> f64 {
    let p = pos(at);
    if water(w, Pos { y: p.y + 1, ..p }) {
        f64::from(p.y + 2) - at[1]
    } else {
        f64::from(p.y + 1) - at[1]
    }
}
fn sound(w: World<'_>, at: [f64; 3], id: &str, volume: f32) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(w, at, id, 5, volume, 1.);
    }
}
pub fn tick(w: World<'_>, e: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        e.view(),
    ) else {
        return;
    };
    let mut s = State::load(e);
    if e.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(e, native_goal_kind::LOOK_AROUND, 11, 1., "");
        g.add(
            e,
            native_goal_kind::LOOK_AT_ENTITY,
            11,
            6.,
            "minecraft:player",
        );
        g.add(e, native_goal_kind::WANDER, 10, 1., "");
    }
    let in_water = wet(e);
    s.swim = if in_water {
        s.swim.saturating_add(1)
    } else {
        s.swim.saturating_sub(1)
    };
    s.cooldown = s.cooldown.saturating_sub(1);
    if !in_water && s.bellow > 0 {
        s.stop_bellow(super::random(1000));
    }
    let mut target = ai.target(e).filter(|&id| {
        es.with_entity(w, id, |o| valid(m, e, o, s.owner))
            .unwrap_or(false)
    });
    if target.is_none() {
        s.owner_attack = false;
    }
    if m.age(e).is_some_and(|a| a >= 0) {
        if let Some((id, t)) = ai.last_hurt_by(e)
            && e.age().is_some_and(|a| a.saturating_sub(t) < 100)
            && es
                .with_entity(w, id, |o| valid(m, e, o, s.owner))
                .unwrap_or(false)
        {
            target = Some(id);
        }
        if let Some(owner) = s.owner.and_then(|uuid| m.by_uuid(w, &uuid)) {
            es.with_entity(w, owner, |o| {
                for (event, seen) in [
                    (m.last_hurt_by_mob(o), &mut s.owner_hurt),
                    (m.last_hurt_mob(o), &mut s.owner_hit),
                ] {
                    if let Some((id, t)) = event
                        && t != *seen
                    {
                        *seen = t;
                        if es
                            .with_entity(w, id, |other| valid(m, e, other, s.owner))
                            .unwrap_or(false)
                        {
                            target = Some(id);
                            s.owner_attack = true;
                        }
                    }
                }
            });
        } else if s.owner.is_none() && target.is_none() && super::random(180) == 0 {
            target = nearest(w, e, 16., |o| {
                valid(m, e, o, None)
                    && tagged(
                        "entity_type",
                        "alexsmobs:caiman_targets",
                        m.kind(o).unwrap_or(o.registry_id()),
                    )
            })
            .map(|p| p.0);
        }
    }
    if s.sitting || m.age(e).is_some_and(|a| a < 0) {
        target = None;
    }
    if target != ai.target(e) {
        ai.set_target(w, e, target);
    }
    if s.owner.is_none()
        && let Some(id) = target
    {
        es.with_entity(w, id, |o| {
            // WaterAnimal's common fish carriers; custom fish use the same native carriers.
            if matches!(
                o.registry_id(),
                "minecraft:cod"
                    | "minecraft:salmon"
                    | "minecraft:tropical_fish"
                    | "minecraft:pufferfish"
            ) && let Ok(l) = mobs::require_loot()
            {
                l.suppress(o);
            }
        });
    }
    if in_water {
        e.set_air_supply(300);
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            w,
            e,
            if s.bellow > 0 {
                "bellow"
            } else if s.held {
                "hold"
            } else if s.sitting && !in_water {
                "sit"
            } else if in_water {
                "swim"
            } else {
                ""
            },
            "",
        );
    }
    s.save(e);
    let _ = v;
}
pub fn travel(e: Entity<'_>) -> Option<[f64; 3]> {
    State::load(e).sitting.then_some([0.; 3])
}
pub fn owns(key: u64) -> bool {
    matches!(
        key,
        MELEE | BELLOW | SIT | BREEDING | FOLLOW | TEMPT | WATER | SWIM
    )
}
pub fn goal(phase: u32, key: u64, w: World<'_>, e: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        e.view(),
    ) else {
        return false;
    };
    let mut s = State::load(e);
    let target = ai.target(e);
    let in_water = wet(e);
    if phase == goal_phase::STOP {
        if key == MELEE {
            s.grab = 0;
            s.held = false;
        }
        if key == BELLOW {
            s.stop_bellow(super::random(1000));
        }
        if key == BREEDING {
            s.courtship = 0;
        }
        if matches!(key, WATER | SWIM) {
            s.destinations[usize::from(key == SWIM)] = None;
        }
        ai.stop(e);
        s.save(e);
        return false;
    }
    if key == MELEE {
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return !s.sitting && target.is_some();
        }
        if phase == goal_phase::TICK
            && let Some(id) = target
        {
            es.with_entity(w, id, |o| {
                let Some(t) = o.view() else { return };
                let width = (e.body().map_or(1.3, |b| b.max[0] - b.min[0])
                    + o.body().map_or(0.6, |b| b.max[0] - b.min[0]))
                    / 2.;
                let d = distance(v.position, t.position);
                if s.grab_tick(d < width + 2.) {
                    let damage = e.attribute_value("minecraft:attack_damage").unwrap_or(3.) as f32;
                    if s.owner.is_some() {
                        o.hurt("minecraft:drown", damage);
                    } else {
                        ai.attack(w, e, id, damage);
                    }
                }
                if s.held {
                    motion(o, pull(v.position, t.position, v.head_yaw, t.motion));
                } else if d > width {
                    ai.look_at(e, t.position);
                    ai.walk_to(e, t.position, 1.2);
                }
            });
            s.save(e);
        }
        return false;
    }
    if key == BELLOW {
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return !s.sitting
                && target.is_none()
                && s.cooldown == 0
                && in_water
                && s.command != 1
                && s.bellow < 60;
        }
        if phase == goal_phase::TICK {
            ai.stop(e);
            let d = depth(w, v.position);
            motion(e, [v.motion[0], bellow_motion(d), v.motion[2]]);
            if d > 0.19_f32 as f64 && d < 0.5 {
                s.bellow += 1;
                sound(w, v.position, "alexsmobs:caiman_splash", 1.);
                if let Ok(fx) = effects::require() {
                    for i in 0..5 {
                        let a = f64::from(i) * std::f64::consts::TAU / 5.;
                        fx.particles(
                            w,
                            "minecraft:splash",
                            [
                                v.position[0] + a.sin(),
                                v.position[1] + d,
                                v.position[2] + a.cos(),
                            ],
                            [0., 0.3, 0.],
                            0.,
                            1,
                        );
                    }
                }
            }
            s.save(e);
        }
        return false;
    }
    let mate = m.is_in_love(e) == Some(true) && !s.egg;
    let follow = || {
        (s.command == 1 && target.is_none())
            .then_some(s.owner)
            .flatten()
            .and_then(|o| m.by_uuid(w, &o))
            .and_then(|id| {
                es.with_entity(w, id, |o| {
                    (m.game_mode(o) != Some(3))
                        .then(|| o.view())
                        .flatten()
                        .map(|t| t.position)
                })
                .flatten()
            })
    };
    let land_target = target.is_some_and(|id| es.with_entity(w, id, |o| !wet(o)).unwrap_or(false));
    let seek =
        (in_water && s.leave(land_target)) || (!in_water && v.on_ground && s.enter(land_target));
    let tempting = || {
        nearest(w, e, 10., |o| {
            o.registry_id() == "minecraft:player"
                && m.game_mode(o) != Some(3)
                && [o.player_selected_slot(), Some(40)]
                    .into_iter()
                    .flatten()
                    .any(|slot| {
                        o.player_inventory_item(slot)
                            .is_some_and(|id| tagged("item", BREED, &id))
                    })
        })
    };
    if matches!(key, WATER | SWIM) {
        let slot = usize::from(key == SWIM);
        let eligible = !s.sitting
            && if key == WATER {
                seek
            } else {
                target.is_none() && (in_water || s.enter(land_target))
            };
        if phase == goal_phase::CAN_START {
            if !eligible || (target.is_none() && super::random(30) != 0) {
                return false;
            }
            let p = pos(v.position);
            let candidate = if key == SWIM {
                swim_destination(w, p)
            } else {
                water_destination(w, p, in_water)
            };
            let home = hatch_home(w, e);
            let candidate = candidate.filter(|at| inside_home(home, pos(*at)));
            s.destinations[slot] = candidate;
            s.save(e);
            return candidate.is_some();
        }
        if phase == goal_phase::CONTINUE {
            return eligible && s.destinations[slot].is_some() && ai.navigating(e);
        }
        if matches!(phase, goal_phase::START | goal_phase::TICK)
            && let Some(at) = s.destinations[slot]
        {
            ai.walk_to(e, at, 1.);
        }
        return false;
    }
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return match key {
            SIT => s.sitting,
            BREEDING => {
                !s.sitting
                    && (s.egg
                        || mate
                            && nearest(w, e, 8., |o| {
                                m.kind(o) == Some(KIND)
                                    && m.is_in_love(o) == Some(true)
                                    && !State::load(o).egg
                            })
                            .is_some())
            }
            FOLLOW => {
                !s.sitting
                    && follow().is_some_and(|at| {
                        if phase == goal_phase::CONTINUE {
                            ai.navigating(e) && distance(v.position, at) > 2.
                        } else {
                            distance(v.position, at) >= 4.
                        }
                    })
            }
            TEMPT => !s.sitting && tempting().is_some(),
            _ => false,
        };
    }
    if phase != goal_phase::TICK {
        return false;
    }
    if key == SIT {
        ai.stop(e);
    } else if key == BREEDING && s.egg {
        s.swim = 1000;
        if e.age().is_some_and(|a| a % 20 == 0) {
            let p = pos(v.position);
            let home = hatch_home(w, e);
            let site = (0_i32..=16).find_map(|r| {
                (-r..=r).find_map(|x| {
                    (-r..=r).find_map(|z| {
                        if x.abs().max(z.abs()) != r {
                            return None;
                        }
                        [0, -1, 1, -2, 2]
                            .into_iter()
                            .map(|y| Pos {
                                x: p.x + x,
                                y: p.y + y,
                                z: p.z + z,
                            })
                            .find(|&q| inside_home(home, q) && habitat(w, q))
                    })
                })
            });
            if let Some(q) = site {
                if !in_water && distance(v.position, center(q)) < 1.8 {
                    if let Ok(c) = content::require()
                        && let (Some(air), Some(egg)) = (
                            c.state("minecraft:air"),
                            c.state("alexsmobs:caiman_egg[eggs=3,hatch=0]"),
                        )
                        && super::replace_block(w, q, air, egg)
                    {
                        s.egg = false;
                        m.set_love_ticks(e, 600);
                        sound(w, center(q), "minecraft:entity.turtle.lay_egg", 0.3);
                    }
                } else {
                    ai.walk_to(e, center(q), 1.);
                }
            }
        }
    } else if key == BREEDING && mate {
        if let Some((id, at)) = nearest(w, e, 8., |o| {
            m.kind(o) == Some(KIND) && m.is_in_love(o) == Some(true) && !State::load(o).egg
        }) {
            ai.look_at(e, at);
            ai.walk_to(e, at, 1.);
            s.courtship = s.courtship.saturating_add(1);
            if s.courtship >= 60 && distance(v.position, at) < 3. {
                es.with_entity(w, id, |o| {
                    if m.is_in_love(o) == Some(true) {
                        m.set_love_ticks(o, 0);
                        m.set_love_ticks(e, 0);
                        m.set_age(o, 6000);
                        m.set_age(e, 6000);
                        s.egg = true;
                        if m.boolean_gamerule(w, "minecraft:do_mob_loot") == Some(true) {
                            m.award_experience(w, v.position, 1 + super::random(7) as u32);
                        }
                    }
                });
                s.courtship = 0;
            }
        } else {
            s.courtship = 0;
        }
    } else if key == FOLLOW {
        if let Some(at) = follow() {
            ai.look_at(e, at);
            ai.walk_to(e, at, 1.1);
        }
    } else if key == TEMPT
        && let Some((_, at)) = tempting()
    {
        ai.look_at(e, at);
        if distance(v.position, at) < 2.5 {
            ai.stop(e);
        } else {
            ai.walk_to(e, at, 1.1);
        }
    }
    s.save(e);
    false
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(e), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let mut s = State::load(e);
    let item = click
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<super::MobNbt>(&b).ok())
        .and_then(|mut n| match n.remove("id") {
            Some(fastnbt::Value::String(id)) => Some(id),
            _ => None,
        })
        .unwrap_or_default();
    if tagged("item", BREED, &item) && !s.egg && m.feed_breeding(e, player, &mut click.stack) {
        return UseResult::Success;
    }
    if s.owner.is_some()
        && tagged("item", "alexsmobs:caiman_foodstuffs", &item)
        && m.health(e).is_some_and(|(h, max)| h < max)
        && m.heal(e, 5.)
    {
        if !click.creative {
            click.stack.shrink(1);
        }
        if let Some(v) = e.view() {
            sound(click.world, v.position, "minecraft:entity.cat.eat", 1.);
        }
        return UseResult::Success;
    }
    if s.owner.is_some() && m.uuid(player) == s.owner && !tagged("item", BREED, &item) {
        s.command = (s.command + 1) % 3;
        s.sitting = s.command == 2;
        s.save(e);
        m.message(
            player,
            ["Caiman: wander", "Caiman: follow", "Caiman: sit"][usize::from(s.command)],
            true,
        );
        return UseResult::Success;
    }
    UseResult::Consume
}
fn egg_props(id: &str, egg_block: &str) -> Option<(u32, u32)> {
    let props = id
        .strip_prefix(egg_block)?
        .strip_prefix('[')?
        .strip_suffix(']')?;
    let read = |key| {
        props.split(',').find_map(|p| {
            p.split_once('=')
                .filter(|(k, _)| *k == key)
                .and_then(|(_, v)| v.parse::<u32>().ok())
        })
    };
    let (eggs, hatch) = (read("eggs")?, read("hatch")?);
    ((1..=4).contains(&eggs) && hatch <= 2).then_some((eggs, hatch))
}
fn can_grow(ticks: i64, roll: u64) -> bool {
    let f = (ticks.rem_euclid(24000) as f64 / 24000. - 0.25).rem_euclid(1.);
    let angle = (2. * f + (1. - (f * std::f64::consts::PI).cos()) / 2.) / 3.;
    (angle > 0.65 && angle < 0.8) || roll == 0
}

pub(super) fn step_on_egg(w: World<'_>, p: Pos, state: u32, trampler: Entity<'_>, _: bool) {
    trample_egg(w, p, state, trampler, 100);
}

pub(super) fn land_on_egg(w: World<'_>, p: Pos, state: u32, trampler: Entity<'_>, _: f64) {
    if !matches!(
        trampler.registry_id(),
        "minecraft:zombie" | "minecraft:husk" | "minecraft:drowned" | "minecraft:zombie_villager"
    ) {
        trample_egg(w, p, state, trampler, 3);
    }
}

fn trample_egg(w: World<'_>, p: Pos, state: u32, trampler: Entity<'_>, chance: i32) {
    let (Ok(c), Ok(m), Ok(ai), Ok(es)) = (
        content::require(),
        mobs::require(),
        mob_ai::require(),
        entities::require(),
    ) else {
        return;
    };
    if m.health(trampler).is_none()
        || (m.game_mode(trampler).is_none()
            && m.boolean_gamerule(w, "minecraft:mob_griefing") != Some(true))
    {
        return;
    }
    let Some(name) = c.describe_state(state) else {
        return;
    };
    let Some((egg, _)) = name.split_once('[') else {
        return;
    };
    let species = match egg {
        EGG => KIND,
        super::pack2::EGG => super::pack2::CROCODILE,
        super::platypus::EGG => super::platypus::KIND,
        super::terrapin::EGG => super::terrapin::KIND,
        _ => return,
    };
    let kind = m.kind(trampler).unwrap_or_else(|| trampler.registry_id());
    let immune = if species == super::terrapin::KIND {
        kind == super::terrapin::KIND
    } else {
        matches!(kind, KIND | super::pack2::CROCODILE | super::platypus::KIND)
    };
    if immune || matches!(kind, "minecraft:bat" | "bat") || w.random_int(chance) != Some(0) {
        return;
    }
    let Some((eggs, hatch)) = egg_props(&name, egg) else {
        return;
    };
    let next = if eggs == 1 {
        "minecraft:air".to_owned()
    } else {
        format!("{egg}[eggs={},hatch={hatch}]", eggs - 1)
    };
    if !c
        .state(&next)
        .is_some_and(|next| super::replace_block(w, p, state, next))
    {
        return;
    }
    let at = center(p);
    if let Ok(fx) = effects::require() {
        let pitch = 0.9 + w.random_double().unwrap_or(0.5) as f32 * 0.2;
        fx.play_sound(
            w,
            at,
            "minecraft:block.turtle_egg.break",
            effects::SOUND_BLOCKS,
            0.7,
            pitch,
        );
        fx.emit_game_event(w, "minecraft:block_destroy", at, None);
    }
    egg_fragments(w, p, state, 1);
    if species == super::terrapin::KIND {
        return;
    }
    let trampler_uuid = m.uuid(trampler);
    for id in es.entities_matching(
        w,
        at.map(|x| x - 25.5),
        at.map(|x| x + 25.5),
        trampler.id(),
        0,
    ) {
        es.with_entity(w, id, |mob| {
            if m.kind(mob) != Some(species) || mob.flags() & entities::ENTITY_ALIVE == 0 {
                return;
            }
            let owner = match species {
                KIND => State::load(mob).owner,
                super::pack2::CROCODILE => super::crocodile::owner(mob, m),
                _ => None,
            };
            if owner.is_none() || owner != trampler_uuid {
                ai.set_target(w, mob, Some(trampler.id()));
            }
        });
    }
}

pub(super) fn egg_fragments(world: World<'_>, pos: Pos, state: u32, eggs: u32) {
    if let Ok(effects) = effects::require() {
        effects.particles_with_options(
            world,
            "minecraft:block",
            center(pos),
            [0.28, 0.2, 0.28],
            0.06,
            eggs * 12,
            effects::ParticleOption::Block(state),
            None,
        );
    }
}

const HATCH_HOME: &str = "alexsmobs:reptile_hatch_home";

pub(super) fn hatch_home(world: World<'_>, mob: Entity<'_>) -> Option<Pos> {
    let data = fastnbt::from_bytes::<super::MobNbt>(&mob.data(HATCH_HOME)?).ok()?;
    let (fastnbt::Value::String(dimension), fastnbt::Value::IntArray(position)) =
        (data.get("dimension")?, data.get("position")?)
    else {
        return None;
    };
    if Some(dimension.as_str()) != world.dimension_id() {
        return None;
    }
    let [x, y, z] = <[i32; 3]>::try_from(&**position).ok()?;
    Some(Pos { x, y, z })
}

pub(super) fn inside_home(home: Option<Pos>, point: Pos) -> bool {
    home.is_none_or(|home| {
        let dx = f64::from(home.x) - f64::from(point.x);
        let dy = f64::from(home.y) - f64::from(point.y);
        let dz = f64::from(home.z) - f64::from(point.z);
        dx * dx + dy * dy + dz * dz < 400.
    })
}

fn set_hatch_home(world: World<'_>, mob: Entity<'_>, home: Pos) {
    if let Some(dimension) = world.dimension_id() {
        let data = super::MobNbt::from([
            ("dimension".into(), fastnbt::Value::String(dimension.into())),
            (
                "position".into(),
                fastnbt::Value::IntArray(fastnbt::IntArray::new(vec![home.x, home.y, home.z])),
            ),
        ]);
        if let Ok(bytes) = fastnbt::to_bytes(&data) {
            mob.set_data(HATCH_HOME, &bytes);
        }
    }
}

pub(super) fn hatch_reptile(
    w: World<'_>,
    p: Pos,
    state: u32,
    egg_block: &str,
    kind: &str,
    initialize: impl Fn(Mobs, Entity<'_>, Option<[u8; 16]>),
) {
    let (Ok(c), Ok(m), Ok(es)) = (content::require(), mobs::require(), entities::require()) else {
        return;
    };
    let roll = super::random(15);
    if !w.day_time().map_or(roll == 0, |t| can_grow(t.ticks, roll)) {
        return;
    }
    if !block(w, Pos { y: p.y - 1, ..p }).is_some_and(|s| {
        let id = s.split('[').next().unwrap_or(&s);
        tagged("block", "minecraft:sand", id) || tagged("block", "alexsmobs:crocodile_spawns", id)
    }) {
        return;
    }
    let Some((eggs, hatch)) = c
        .describe_state(state)
        .as_deref()
        .and_then(|id| egg_props(id, egg_block))
    else {
        return;
    };
    let next = if hatch < 2 {
        format!("{egg_block}[eggs={eggs},hatch={}]", hatch + 1)
    } else {
        "minecraft:air".into()
    };
    if !c
        .state(&next)
        .is_some_and(|n| super::replace_block(w, p, state, n))
    {
        return;
    }
    w.emit_game_event("minecraft:block_destroy", center(p), None);
    if hatch < 2 {
        sound(w, center(p), "minecraft:block.turtle_egg.crack", 0.7);
        return;
    }
    sound(w, center(p), "minecraft:block.turtle_egg.hatch", 0.7);
    egg_fragments(w, p, state, eggs);
    let at = center(p);
    let owner = es
        .players(w)
        .into_iter()
        .filter_map(|id| {
            es.with_entity(w, id, |o| {
                let d = distance(at, o.view()?.position);
                (d <= 20. && m.game_mode(o) != Some(3)).then_some((m.uuid(o)?, d))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|p| p.0);
    for j in 0..eggs {
        if let Some(id) = m.spawn(
            w,
            kind,
            [
                f64::from(p.x) + 0.3 + f64::from(j) * 0.2,
                f64::from(p.y),
                f64::from(p.z) + 0.3,
            ],
        ) {
            es.with_entity(w, id, |e| {
                m.set_age(e, -24000);
                m.make_persistent(e);
                set_hatch_home(w, e, p);
                initialize(m, e, owner);
            });
        }
    }
}

pub fn hatch(w: World<'_>, p: Pos, state: u32) {
    hatch_reptile(w, p, state, EGG, KIND, |_, mob, owner| {
        State {
            owner,
            sitting: owner.is_some(),
            ..Default::default()
        }
        .save(mob);
    });
}
pub fn spawn_rule(w: World<'_>, check: &SpawnCheck<'_>) -> bool {
    block(
        w,
        Pos {
            y: check.position.y - 1,
            ..check.position
        },
    )
    .is_some_and(|s| {
        let id = s.split('[').next().unwrap_or(&s);
        matches!(id, "minecraft:mud" | "minecraft:muddy_mangrove_roots")
            || tagged("block", "alexsmobs:caiman_spawns", id)
    })
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(e);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    effects::require()?.require_mob_sounds()?;
    mob_ai::require_goal_control()?;
    tags::require()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:turtle",
            attributes: &[
                ("minecraft:max_health", 20.),
                ("minecraft:attack_damage", 3.),
                ("minecraft:armor", 8.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.3, 0.6, 0.51], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:mangrove_swamp|terralith:cave/underground_jungle",
            category: SpawnCategory::Creature,
            weight: 29,
            min_count: 2,
            max_count: 4,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [
        (SIT, 0),
        (BREEDING, 1),
        (MELEE, 2),
        (FOLLOW, 4),
        (TEMPT, 6),
        (WATER, 7),
        (BELLOW, 8),
        (SWIM, 9),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    m.on_death(reg, KIND, death)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:caiman_idle",
        "alexsmobs:caiman_hurt",
        "alexsmobs:caiman_hurt",
        "",
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    let c = content::require().map_err(missing)?;
    let props: Vec<_> = (1..=4)
        .flat_map(|eggs| (0..=2).map(move |hatch| format!("eggs={eggs},hatch={hatch}")))
        .collect();
    let physical: Vec<_> = props
        .iter()
        .map(|p| format!("minecraft:turtle_egg[{p}]"))
        .collect();
    let states: Vec<_> = props
        .iter()
        .zip(&physical)
        .map(|(properties, physical)| content::State {
            properties,
            physical,
            model: "minecraft:block/turtle_egg",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: EGG,
            display_name: "Caiman Egg",
            entity: "",
            item_model: "minecraft:item/turtle_egg",
            states: &states,
        },
        None,
    )?;
    c.set_block_material(
        reg,
        EGG,
        &BlockMaterial {
            template: "minecraft:turtle_egg",
            hardness: Some(0.5),
            map_color: Some("sand"),
        },
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grab_cadence_and_owner_defense() {
        let mut s = State::default();
        assert!(s.grab_tick(true));
        assert!(!s.grab_tick(true));
        assert!(!s.grab_tick(true));
        assert_eq!(s.grab, -10);
        for _ in 0..9 {
            assert!(!s.grab_tick(true));
            assert!(!s.held);
        }
        assert!(s.grab_tick(true));
        s.grab = 0;
        s.owner = Some([1; 16]);
        s.owner_attack = true;
        let hits = (0..301).filter(|_| s.grab_tick(true)).count();
        assert_eq!(hits, 13);
        assert_eq!(s.grab, -10);
    }
    #[test]
    fn water_and_bellow_thresholds() {
        let mut s = State {
            cooldown: 1,
            ..Default::default()
        };
        assert!(s.enter(false));
        s.swim = 600;
        assert!(!s.leave(false));
        s.swim = 601;
        assert!(s.leave(false));
        s.bellow = 1;
        assert!(!s.leave(false));
        assert!(s.leave(true));
        s.stop_bellow(999);
        assert_eq!(s.cooldown, 1999);
        assert!((bellow_motion(0.2) + 0.02).abs() < 1e-7);
        assert!((bellow_motion(2.) - 0.04).abs() < 1e-7);
    }
    #[test]
    fn pull_and_egg_state() {
        let v = pull([0.; 3], [0.; 3], 0., [1., 1., 1.]);
        assert!((v[0] - 0.6).abs() < 1e-6 && (v[2] - 0.95).abs() < 1e-6);
        assert_eq!(
            egg_props("alexsmobs:caiman_egg[eggs=3,hatch=2]", EGG),
            Some((3, 2))
        );
        assert_eq!(egg_props("alexsmobs:caiman_egg[eggs=5,hatch=2]", EGG), None);
        assert!(can_grow(0, 0));
        assert!(!can_grow(6000, 1));
    }
}

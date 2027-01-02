//! Sylvestria combat from Saint's Dragons 1.0.0c, 88e4539d52cf.
//! The short-lived action and engagement are separate from saved cooldowns.
use crate::codex::traits::bonuses;
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    abi::{
        ENTITY_ALIVE, ENTITY_NON_LIVING, ENTITY_PLAYER, EntityBody, EntityChange, EntityView,
        SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW,
    },
    content::World,
    entities::Entity,
    mob_ai::goal_phase,
    player_actions::{ACTION_PRESSED, MOUNTED_ATTACK},
    tick_count,
};
use serde::{Deserialize, Serialize};

use crate::{
    ENTITIES, MOB_AI, MOBS,
    combat::air::{dot, forward, scale, unit},
    flight::{add, length_squared, offset},
    taming::sylvestria::KIND,
};

pub(crate) const FIGHT: u64 = 0x5359_4c56_0001;
const DATA: &str = "saintsdragons:sylvestria_combat";
const PREY: &str = "saintsdragons:hunt_prey/sylvestria";
const THREATS: &str = "saintsdragons:threats/sylvestria";

type Point = [f64; 3];
type Uuid = [u8; 16];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Ability {
    Claw,
    Flare,
}

impl Ability {
    fn duration(self) -> u8 {
        match self {
            Self::Claw => 35 + 4,
            Self::Flare => 32 + 4,
        }
    }

    fn clip(self, air: bool) -> &'static str {
        match (self, air) {
            (Self::Claw, false) => "clawing",
            (Self::Claw, true) => "clawing_air",
            (Self::Flare, false) => "feather_flare",
            (Self::Flare, true) => "feather_flare_air",
        }
    }

    fn event(self, air: bool, age: u8) -> Option<Event> {
        match (self, air, age) {
            (Self::Claw, false, 15) | (Self::Claw, true, 11) => Some(Event::First),
            (Self::Claw, false, 20) | (Self::Claw, true, 15) => Some(Event::Second),
            (Self::Flare, _, 10) => Some(Event::Reveal),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    First,
    Second,
    Reveal,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Cooldowns {
    global: i32,
    claw: i32,
    flare: i32,
}

impl Cooldowns {
    fn ready(self, ability: Ability) -> bool {
        self.global <= 0
            && match ability {
                Ability::Claw => self.claw <= 0,
                Ability::Flare => self.flare <= 0,
            }
    }

    fn advance(&mut self) {
        self.global = (self.global - 1).max(0);
        self.claw = (self.claw - 1).max(0);
        self.flare = (self.flare - 1).max(0);
    }

    fn finish(&mut self, ability: Ability) {
        self.global = self.global.max(10);
        match ability {
            Ability::Claw => self.claw = 10,
            Ability::Flare => self.flare = 60,
        }
    }

    fn save(self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(&self) {
            mob.set_data(DATA, &bytes);
        }
    }

    fn load(mob: Entity<'_>) -> Self {
        let mut value: Self = mob
            .data(DATA)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default();
        value.global = value.global.clamp(0, 10);
        value.claw = value.claw.clamp(0, 10);
        value.flare = value.flare.clamp(0, 60);
        value
    }
}

// SylvestriaTargetingBehaviour uses lower numbers for stronger claims.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum TargetSource {
    OwnerHurt = 0,
    OwnerAttacked = 1,
    Retaliation = 2,
    Hunt = 7,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Target {
    id: i32,
    uuid: Uuid,
    source: TargetSource,
}

#[derive(Clone, Copy, Default)]
struct Brain {
    target: Option<Target>,
    opened: bool,
    rush: bool,
    stalk: Option<u64>,
    next_hunt: u64,
    next_route: u64,
    last_events: [Option<(i32, i64)>; 3],
    owner: Option<Uuid>,
    projectile: Option<u64>,
    retreat: Option<Retreat>,
}

#[derive(Clone, Copy)]
struct Retreat {
    at: Point,
    until: u64,
    used: bool,
    pending: bool,
}

impl Brain {
    fn poll_defense(
        &mut self,
        current: Option<Target>,
        busy: bool,
        now: i64,
        events: [Option<(i32, i64)>; 3],
        mut resolve: impl FnMut(i32, TargetSource) -> Option<Target>,
    ) -> Option<Target> {
        use TargetSource::{OwnerAttacked, OwnerHurt, Retaliation};

        let sources = [OwnerHurt, OwnerAttacked, Retaliation];
        for (slot, (event, source)) in events.into_iter().zip(sources).enumerate() {
            let Some((id, stamp)) = event else { continue };
            if self.last_events[slot] == event || !(0..=100).contains(&now.saturating_sub(stamp)) {
                continue;
            }
            // Retaliation stays fresh until the current action or stronger
            // engagement ends. Owner events are consumed when polled.
            if source == Retaliation && current.is_some_and(|t| busy || t.source < source) {
                return None;
            }
            if let Some(candidate) = resolve(id, source) {
                self.last_events[slot] = event;
                if current.is_some_and(|t| t.source < source) {
                    return None;
                }
                return Some(candidate);
            }
        }
        None
    }

    fn engage(&mut self, target: Option<Target>) {
        if self.target.map(|t| t.uuid) != target.map(|t| t.uuid) {
            self.opened = false;
            self.rush = false;
            self.stalk = None;
            self.next_route = 0;
        }
        self.target = target;
    }

    fn assess(&mut self, now: u64, tame: bool, air: bool, distance2: f64) {
        if tame {
            self.rush = true;
        } else if !self.rush {
            if air || self.stalk.is_none() {
                self.stalk = Some(now);
            }
            self.rush = self
                .stalk
                .is_some_and(|start| now.saturating_sub(start) >= 40 && distance2 <= 81.0);
        }
    }
}

struct Running {
    ability: Ability,
    air: bool,
    age: u8,
    prey: Option<Target>,
    first: HashSet<Uuid>,
}

#[derive(Default)]
struct State {
    brain: Brain,
    action: Option<Running>,
    cooldowns: Cooldowns,
    finished: Option<Ability>,
    seen: u64,
    last_tick: Option<u64>,
}

type Key = (i32, Uuid);
static STATES: LazyLock<Mutex<HashMap<Key, State>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(mob: Entity<'_>) -> Option<Key> {
    Some((mob.id(), MOBS.get()?.uuid(mob)?))
}

fn ensure(mob: Entity<'_>) -> Option<Key> {
    let k = key(mob)?;
    if !STATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(&k)
    {
        let cooldowns = Cooldowns::load(mob);
        STATES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(k)
            .or_insert_with(|| State {
                cooldowns,
                seen: tick_count(),
                ..State::default()
            });
    }
    Some(k)
}

fn state<T>(k: Key, f: impl FnOnce(&mut State) -> T) -> Option<T> {
    let mut all = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    all.get_mut(&k).map(f)
}

fn aerial(mob: Entity<'_>) -> bool {
    crate::rider_flight::airborne(mob.id(), tick_count()) || crate::flight::active(mob.id())
}

fn transitioning(mob: Entity<'_>) -> bool {
    matches!(
        crate::rider_flight::visual_clip(mob.id(), tick_count()),
        Some("takeoff" | "landing" | "landed")
    ) || crate::flight::autonomous_takeoff(mob.id())
        || crate::flight::landing(mob.id()) == Some(true)
}

pub(crate) fn can_bind(world: World<'_>, mob: Entity<'_>) -> bool {
    mob.flags() & ENTITY_ALIVE != 0
        && crate::roost::sleep_clip(mob.id()).is_none()
        && !transitioning(mob)
        && !crate::combat::sitting_transition(mob)
        && !stunned(world, mob)
        && clip(mob).is_none()
}

fn allowed(world: World<'_>, mob: Entity<'_>) -> bool {
    MOBS.get()
        .is_some_and(|m| m.kind(mob) == Some(KIND) && m.health(mob).is_some_and(|(hp, _)| hp > 0.0))
        && mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && crate::taming::order_name(mob) != "stay"
        && !crate::combat::sitting_transition(mob)
        && crate::roost::sleep_clip(mob.id()).is_none()
        && !transitioning(mob)
        && !stunned(world, mob)
}

fn input(action: &str, phase: u8) -> Option<Ability> {
    if phase != ACTION_PRESSED {
        return None;
    }
    match action {
        MOUNTED_ATTACK => Some(Ability::Claw),
        "saintsdragons:ability_secondary" => Some(Ability::Flare),
        _ => None,
    }
}

pub(crate) fn rider_action(
    world: World<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    action: &str,
    phase: u8,
) {
    let (Some(mobs), Some(ability)) = (MOBS.get(), input(action, phase)) else {
        return;
    };
    if mobs.kind(mob) != Some(KIND)
        || player.vehicle() != Some(mob.id())
        || mobs.passengers(mob).first() != Some(&player.id())
        || !crate::taming::is_owner(mob, player)
        || crate::taming::visual_equipment(mob) & 1 == 0
    {
        return;
    }
    begin(world, mob, ability, None);
}

fn begin(world: World<'_>, mob: Entity<'_>, ability: Ability, prey: Option<Target>) -> bool {
    if !allowed(world, mob) {
        return false;
    }
    let Some(k) = ensure(mob) else { return false };
    let air = aerial(mob);
    let accepted = state(k, |s| {
        if s.action.is_some() || s.finished.is_some() || !s.cooldowns.ready(ability) {
            return false;
        }
        s.action = Some(Running {
            ability,
            air,
            age: 0,
            prey,
            first: HashSet::new(),
        });
        true
    })
    .unwrap_or(false);
    if !accepted {
        return false;
    }
    if ability == Ability::Flare && !air {
        crate::rider_actions::clear_flight_movement(mob);
        hold(mob);
    }
    if cfg!(feature = "original-assets") {
        crate::audio::moving(
            world,
            mob,
            &format!("saintsdragons:sylvestria_{}", ability.clip(air)),
            if ability == Ability::Claw { 2.0 } else { 1.2 },
            1.0,
        );
    }
    true
}

pub(crate) fn clip(mob: Entity<'_>) -> Option<(&'static str, bool)> {
    state(key(mob)?, |s| {
        let a = s.action.as_ref()?;
        Some((a.ability.clip(a.air), a.air))
    })?
}

pub(crate) fn ground_locked(mob: Entity<'_>) -> bool {
    matches!(clip(mob), Some(("feather_flare", false)))
}

pub(crate) fn hold(mob: Entity<'_>) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(v) = mob.view()
        && (v.motion[0] != 0.0 || v.motion[2] != 0.0)
    {
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0, v.motion[1], 0.0],
            ..Default::default()
        });
    }
}

fn tagged(target: Entity<'_>, tag: &str) -> bool {
    let Some(tags) = crate::TAGS.get() else {
        return false;
    };
    let id = MOBS
        .get()
        .and_then(|m| m.kind(target))
        .unwrap_or_else(|| target.type_id());
    if id.contains(':') {
        tags.contains("entity_type", tag, id)
    } else {
        tags.contains("entity_type", tag, &format!("minecraft:{id}"))
    }
}

fn enemy(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let Some(mobs) = MOBS.get() else { return false };
    let Some(v) = target.view() else { return false };
    if target.id() == mob.id()
        || target.flags() & (ENTITY_ALIVE | ENTITY_NON_LIVING) != ENTITY_ALIVE
        || mob.has_indirect_passenger(target.id())
        || target.has_indirect_passenger(mob.id())
        || (mob.vehicle().is_some() && mob.vehicle() == target.vehicle())
        || (v.kind & ENTITY_PLAYER != 0 && !matches!(mobs.game_mode(target), Some(0 | 2)))
        || mobs.kind(target) == Some(crate::ivy::KIND)
        || crate::allies::is_ally(world, mob, target)
        || mobs.allied(mob, target)
    {
        return false;
    }
    !crate::abilities::village_defender(target.type_id())
        || mobs.active_raid(world, target) == Some(false)
}

fn valid_prey(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let Some(mobs) = MOBS.get() else { return false };
    tagged(target, PREY)
        && !tagged(target, THREATS)
        && target.is_animal() == Some(true)
        && mobs.age(target).is_some_and(|age| age >= 0)
        && mobs.pet_owner(target).is_none()
        && target.is_attackable() == Some(true)
        && enemy(world, mob, target)
}

fn reaches(
    origin: EntityView,
    body: EntityBody,
    target: EntityView,
    victim: EntityBody,
    air: bool,
) -> bool {
    let d = offset(target.position, origin.position);
    let radius = (victim.max[0] - victim.min[0]) * 0.5;
    let range = if air { 6.5 } else { 4.0 };
    d[0].hypot(d[2]) - radius <= range + 1.5
        && origin.position[1] - victim.max[1] <= 2.0
        && target.position[1] - body.max[1] <= 2.0
}

fn sweep(v: EntityView, b: EntityBody, air: bool) -> (Point, Point, Point) {
    let dir = forward(v.body_yaw);
    let mut from = add(v.position, scale(dir, (b.max[0] - b.min[0]) * 0.35 + 1.0));
    from[1] += (b.max[1] - b.min[1]) * 0.52;
    let to = add(from, scale(dir, if air { 6.5 } else { 4.0 }));
    let inflate = [1.5, 1.8, 1.5];
    (
        from,
        std::array::from_fn(|i| from[i].min(to[i]) - inflate[i]),
        std::array::from_fn(|i| from[i].max(to[i]) + inflate[i]),
    )
}

fn box_distance2(origin: Point, body: EntityBody) -> f64 {
    length_squared(std::array::from_fn(|i| {
        origin[i] - origin[i].clamp(body.min[i], body.max[i])
    }))
}

fn claw(world: World<'_>, mob: Entity<'_>, k: Key, second: bool) {
    let (Some(entities), Some(mobs), Some(view), Some(body)) =
        (ENTITIES.get(), MOBS.get(), mob.view(), mob.body())
    else {
        return;
    };
    let Some((air, prey)) = state(k, |s| s.action.as_ref().map(|a| (a.air, a.prey))).flatten()
    else {
        return;
    };

    let traits = bonuses(world, mob);
    let damage = traits.melee(
        crate::dragon_config::damage("sylvestria", "claw", 10.0),
        crate::hunger::melee_multiplier(mob),
    );
    if !damage.is_finite() || damage <= 0.0 {
        return;
    }

    let mut victims = Vec::new();
    if let Some(prey) = prey {
        // Do not convert lost prey into an unrestricted cleave.
        if MOB_AI.get().and_then(|ai| ai.target(mob)) != Some(prey.id) {
            return;
        }
        let valid = entities.with_entity(world, prey.id, |t| {
            mobs.uuid(t) == Some(prey.uuid)
                && valid_prey(world, mob, t)
                && t.view()
                    .zip(t.body())
                    .is_some_and(|(tv, tb)| reaches(view, body, tv, tb, air))
                && crate::senses::visible(world, mob, t)
        }) == Some(true);
        if valid {
            victims.push((0.0, prey.id, prey.uuid));
        }
    } else {
        let (from, min, max) = sweep(view, body, air);
        for id in entities.entities_matching(world, min, max, mob.id(), ENTITY_NON_LIVING) {
            if let Some(entry) = entities
                .with_entity(world, id, |t| {
                    if t.is_attackable() != Some(true) || !enemy(world, mob, t) {
                        return None;
                    }
                    Some((box_distance2(from, t.body()?), id, mobs.uuid(t)?))
                })
                .flatten()
            {
                victims.push(entry);
            }
        }
        victims.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    for (_, id, uuid) in victims {
        entities.with_entity(world, id, |t| {
            if mobs.uuid(t) != Some(uuid)
                || t.is_attackable() != Some(true)
                || !enemy(world, mob, t)
            {
                return;
            }
            let Some((active, hit_before)) = state(k, |s| {
                s.action
                    .as_ref()
                    .map(|a| (a.ability == Ability::Claw, a.first.contains(&uuid)))
            })
            .flatten() else {
                return;
            };
            if !active {
                return;
            }
            if second && hit_before && !mobs.reset_hurt_cooldown(t) {
                return;
            }
            let damage = traits.physical_hit(t, damage);
            if t.hurt_by(mob.id(), "minecraft:mob_attack", damage) == Some(true) && !second {
                state(k, |s| {
                    if let Some(a) = s.action.as_mut()
                        && a.ability == Ability::Claw
                    {
                        a.first.insert(uuid);
                    }
                });
            }
        });
    }
}

#[derive(Clone, Copy)]
struct Display {
    center: Point,
    front: Point,
    wings: [Point; 2],
}

impl Display {
    fn new(position: Point, yaw: f32, size: f64) -> Self {
        let front = forward(yaw);
        let mut center = add(position, scale(front, 0.5 * size));
        center[1] += 2.5 * size;
        let side = scale([front[2], 0.0, -front[0]], 2.5 * size);
        Self {
            center,
            front,
            wings: [add(center, side), offset(center, side)],
        }
    }

    fn visible(self, eye: Point, look: Point, clear: impl Fn(Point) -> bool) -> bool {
        let relative = offset(eye, self.center);
        if length_squared(relative) > 900.0
            || dot(unit(relative), self.front) < 70.0_f64.to_radians().cos()
        {
            return false;
        }
        self.wings.into_iter().any(|wing| {
            dot(look, unit(offset(wing, eye))) >= 80.0_f64.to_radians().cos() && clear(wing)
        })
    }
}

fn look(yaw: f32, pitch: f32) -> Point {
    let p = f64::from(pitch).to_radians();
    let mut dir = scale(forward(yaw), p.cos());
    dir[1] = -p.sin();
    dir
}

fn reveal(world: World<'_>, mob: Entity<'_>) {
    let (Some(entities), Some(mobs), Some(view)) = (ENTITIES.get(), MOBS.get(), mob.view()) else {
        return;
    };
    let configured = crate::dragon_config::extra("sylvestria", "feather_flare_stun_ticks", 120.0);
    if !configured.is_finite() {
        return;
    }
    let ticks = configured.clamp(0.0, 72000.0).round() as i32;
    if ticks == 0 {
        return;
    }
    let size = if crate::appearance::Appearance::is_female(mob) {
        1.0
    } else {
        0.78
    };
    let display = Display::new(view.position, view.body_yaw, size);
    for id in entities.entities_matching(
        world,
        display.center.map(|x| x - 30.0),
        display.center.map(|x| x + 30.0),
        mob.id(),
        ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |target| {
            let (Some(v), Some(height)) = (target.view(), target.eye_height()) else {
                return;
            };
            let player = v.kind & ENTITY_PLAYER != 0;
            if !enemy(world, mob, target)
                || crate::roost::sleep_clip(id).is_some()
                || (if player {
                    mobs.player_sleeping(target)
                } else {
                    mobs.mob_sleeping(target)
                }) != Some(false)
            {
                return;
            }
            let eye = add(v.position, [0.0, height, 0.0]);
            if !display.visible(eye, look(v.yaw, v.pitch), |sample| {
                world
                    .clip_colliders(eye, sample)
                    .is_some_and(|hit| !hit.hit)
            }) {
                return;
            }
            if player {
                target.add_effect("minecraft:blindness", ticks, 0, false, false);
            } else {
                stun(world, target, ticks);
            }
        });
    }
}

#[derive(Clone, Copy)]
struct Stun {
    dimension: &'static str,
    end: i64,
}

static STUNS: LazyLock<Mutex<HashMap<Key, Stun>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn stun(world: World<'_>, target: Entity<'_>, ticks: i32) {
    let (Some(k), Some(now), Some(dimension)) =
        (key(target), world.game_time(), world.dimension_id())
    else {
        return;
    };
    let end = now.saturating_add(i64::from(ticks));
    {
        let mut all = STUNS.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = all.entry(k).or_insert(Stun { dimension, end });
        if entry.dimension != dimension {
            *entry = Stun { dimension, end };
        } else {
            entry.end = entry.end.max(end);
        }
    }
    hold(target);
    if MOBS.get().and_then(|m| m.kind(target)) == Some(KIND)
        && let Some(cooldowns) = state(k, |s| {
            let a = s.action.take()?;
            s.cooldowns.finish(a.ability);
            Some(s.cooldowns)
        })
        .flatten()
    {
        cooldowns.save(target);
    }
}

pub(crate) fn stunned(world: World<'_>, mob: Entity<'_>) -> bool {
    // Avoid UUID/world queries on the normal empty path.
    if STUNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_empty()
    {
        return false;
    }
    let (Some(k), Some(now), Some(dimension)) = (key(mob), world.game_time(), world.dimension_id())
    else {
        return false;
    };
    STUNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&k)
        .is_some_and(|s| s.dimension == dimension && now < s.end)
}

pub(crate) fn world_tick(world: World<'_>, now: u64) {
    if now.is_multiple_of(200) {
        STATES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, s| now.saturating_sub(s.seen) < 400);
    }
    if STUNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_empty()
    {
        return;
    }
    let (Some(time), Some(dimension), Some(entities), Some(mobs)) = (
        world.game_time(),
        world.dimension_id(),
        ENTITIES.get(),
        MOBS.get(),
    ) else {
        return;
    };
    let active: Vec<_> = {
        let mut all = STUNS.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, s| time < s.end);
        all.iter()
            .filter(|(_, s)| s.dimension == dimension)
            .map(|(&k, _)| k)
            .collect()
    };
    for (id, uuid) in active {
        entities.with_entity(world, id, |t| {
            if mobs.uuid(t) == Some(uuid) && t.flags() & ENTITY_ALIVE != 0 {
                hold(t);
            }
        });
    }
}

fn target_at(world: World<'_>, mob: Entity<'_>, id: i32, source: TargetSource) -> Option<Target> {
    let (entities, mobs, origin) = (ENTITIES.get()?, MOBS.get()?, mob.view()?.position);
    let range = mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or(48.0)
        .max(16.0)
        * 1.5;
    entities.with_entity(world, id, |t| {
        if !enemy(world, mob, t)
            || tagged(t, THREATS)
            || t.is_attackable() != Some(true)
            || (source == TargetSource::Hunt && !valid_prey(world, mob, t))
            || length_squared(offset(t.view()?.position, origin)) > range * range
        {
            return None;
        }
        Some(Target {
            id,
            uuid: mobs.uuid(t)?,
            source,
        })
    })?
}

fn observations(world: World<'_>, mob: Entity<'_>) -> Vec<(Uuid, Point)> {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return Vec::new();
    };
    crate::senses::sylvestria_observations(mob.id())
        .into_iter()
        .filter(|(uuid, _)| {
            mobs.by_uuid(world, uuid).is_some_and(|id| {
                entities.with_entity(world, id, |t| {
                    mobs.uuid(t) == Some(*uuid) && t.flags() & ENTITY_ALIVE != 0 && tagged(t, PREY)
                }) == Some(true)
            })
        })
        .collect()
}

fn lone(observed: &[(Uuid, Point)], uuid: Uuid, position: Point) -> bool {
    observed
        .iter()
        .filter(|(other, at)| *other != uuid && length_squared(offset(*at, position)) <= 100.0)
        .take(2)
        .count()
        < 2
}

fn find_prey(world: World<'_>, mob: Entity<'_>, tame: bool) -> Option<Target> {
    let (mobs, entities, view) = (MOBS.get()?, ENTITIES.get()?, mob.view()?);
    let observed = observations(world, mob);
    observed
        .iter()
        .filter_map(|(uuid, _)| {
            let id = mobs.by_uuid(world, uuid)?;
            entities.with_entity(world, id, |t| {
                let at = t.view()?.position;
                if mobs.uuid(t) != Some(*uuid)
                    || !valid_prey(world, mob, t)
                    || !crate::senses::recognizes(mob, t)
                    || (!tame && !lone(&observed, *uuid, at))
                {
                    return None;
                }
                Some((
                    length_squared(offset(at, view.position)),
                    Target {
                        id,
                        uuid: *uuid,
                        source: TargetSource::Hunt,
                    },
                ))
            })?
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, target)| target)
}

fn defense(
    world: World<'_>,
    mob: Entity<'_>,
    b: &mut Brain,
    current: Option<Target>,
    busy: bool,
) -> Option<Target> {
    let (mobs, entities, now) = (MOBS.get()?, ENTITIES.get()?, world.game_time()?);
    let owner = crate::taming::owner(mob)?;
    if b.owner != Some(owner) {
        b.owner = Some(owner);
        b.last_events = [None; 3];
    }
    let mut events = [None, None, mobs.last_hurt_by_mob(mob)];
    if let Some(id) = mobs.by_uuid(world, &owner)
        && let Some((hurt, attack)) = entities.with_entity(world, id, |p| {
            let range = mob
                .attribute_value("minecraft:follow_range")
                .unwrap_or(48.0)
                .max(32.0);
            let near = mob.view().zip(p.view()).is_some_and(|(a, v)| {
                length_squared(offset(a.position, v.position)) <= range * range
            });
            if near {
                (mobs.last_hurt_by_mob(p), mobs.last_hurt_mob(p))
            } else {
                (None, None)
            }
        })
    {
        events[0] = hurt;
        events[1] = attack;
    }

    b.poll_defense(current, busy, now, events, |id, source| {
        target_at(world, mob, id, source)
    })
}

fn acquire(world: World<'_>, mob: Entity<'_>, k: Key, now: u64) {
    let (Some(ai), Some(mobs), Some(entities)) = (MOB_AI.get(), MOBS.get(), ENTITIES.get()) else {
        return;
    };
    let Some((mut b, busy)) = state(k, |s| (s.brain, s.action.is_some() || s.finished.is_some()))
    else {
        return;
    };
    let tame = crate::taming::is_tamed(mob);

    if !tame
        && let Some((stamp, at)) = crate::senses::sylvestria_projectile(mob.id())
        && b.projectile != Some(stamp)
        && now.saturating_sub(stamp) <= 200
    {
        b.projectile = Some(stamp);
        queue_retreat(&mut b, now, at, true);
    }
    if b.retreat.is_some_and(|r| now >= r.until) || tame {
        b.retreat = None;
    }
    let free = allowed(world, mob)
        && mobs.passengers(mob).is_empty()
        && mob.vehicle().is_none()
        && !crate::breed::in_love(mob)
        && b.retreat.is_none();

    if !free {
        if b.target.is_some_and(|t| ai.target(mob) == Some(t.id)) {
            crate::senses::set_combat_target(ai, world, mob, None);
        }
        b.engage(None);
        state(k, |s| s.brain = b);
        return;
    }
    let hungry = crate::config::gameplay("hungerDecayEnabled") && crate::hunger::level(mob) < 100;
    let mut selected = b.target.filter(|t| {
        ai.target(mob) == Some(t.id)
            && (t.source != TargetSource::Hunt || hungry)
            && (t.source == TargetSource::Hunt || tame)
            && target_at(world, mob, t.id, t.source) == Some(*t)
    });
    if let Some(target) = selected
        && target.source == TargetSource::Hunt
        && !tame
        && !b.rush
        && now.is_multiple_of(5)
    {
        let observed = observations(world, mob);
        let alone = entities.with_entity(world, target.id, |t| {
            t.view()
                .is_some_and(|v| lone(&observed, target.uuid, v.position))
        }) == Some(true);
        if !alone {
            selected = None;
        }
    }
    if tame && let Some(target) = defense(world, mob, &mut b, selected, busy) {
        selected = Some(target);
    }
    if selected.is_none() && now >= b.next_hunt {
        // Java's post-decrement poll timer skips ten calls after a poll.
        b.next_hunt = now + 11;
        if hungry && crate::hunger::level(mob) <= 60 && !(tame && aerial(mob)) {
            selected = find_prey(world, mob, tame);
        }
    }
    if selected != b.target {
        if let Some(target) = selected {
            if crate::senses::set_combat_target(ai, world, mob, Some(target.id)) {
                selected = ai
                    .target(mob)
                    .and_then(|id| target_at(world, mob, id, target.source));
            } else {
                selected = None;
            }
        } else if b.target.is_some_and(|t| ai.target(mob) == Some(t.id)) {
            crate::senses::set_combat_target(ai, world, mob, None);
        }
        b.engage(selected);
    }
    state(k, |s| s.brain = b);
}

fn queue_retreat(b: &mut Brain, now: u64, at: Point, pending: bool) {
    let former = b.retreat.filter(|r| now < r.until);
    b.retreat = Some(Retreat {
        at,
        until: now + 200,
        used: former.is_some_and(|r| r.used),
        pending: pending || former.is_some_and(|r| r.pending),
    });
}

/// Entry point for the integrated wild handler's retreat decision.
/// `pending` is true for hurt, projectile, failed taming and close warning.
pub(crate) fn retreat(mob: Entity<'_>, at: Point, pending: bool) {
    if crate::taming::is_tamed(mob) || crate::eggs::is_juvenile(mob) {
        return;
    }
    if let Some(k) = ensure(mob) {
        let now = tick_count();
        state(k, |s| {
            queue_retreat(&mut s.brain, now, at, pending);
            if s.action
                .as_ref()
                .is_some_and(|a| a.ability == Ability::Flare)
                && let Some(r) = s.brain.retreat.as_mut()
            {
                r.used = true;
            }
        });
    }
}

pub(crate) fn hurt(world: World<'_>, mob: Entity<'_>) {
    if crate::taming::is_tamed(mob) {
        return;
    }
    let (Some(ai), Some(entities), Some(v)) = (MOB_AI.get(), ENTITIES.get(), mob.view()) else {
        return;
    };
    let source = ai.damage_source().and_then(|(cause, _)| {
        entities
            .with_entity(world, cause, |t| {
                (t.flags() & ENTITY_NON_LIVING == 0)
                    .then(|| t.view().map(|view| view.position))
                    .flatten()
            })
            .flatten()
    });
    retreat(
        mob,
        source.unwrap_or_else(|| offset(v.position, look(v.yaw, v.pitch))),
        true,
    );
}

fn face(mob: Entity<'_>, v: EntityView, at: Point, rotate: bool) -> bool {
    let [dx, _, dz] = offset(at, v.position);
    if dx * dx + dz * dz <= 1.0e-6 {
        return true;
    }
    let desired = dz.atan2(dx).to_degrees() as f32 - 90.0;
    let delta = (desired - v.yaw + 180.0).rem_euclid(360.0) - 180.0;
    let step = if rotate {
        delta.clamp(-30.0, 30.0)
    } else {
        0.0
    };
    let yaw = v.yaw + step;
    if rotate {
        mob.change(&EntityChange {
            mask: SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
            yaw,
            head_yaw: yaw,
            body_yaw: yaw,
            ..Default::default()
        });
    }
    (delta - step).abs() <= 15.0
}

pub(crate) fn fight(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(k), Some(ai), Some(entities), Some(mobs), Some(v)) = (
        key(mob),
        MOB_AI.get(),
        ENTITIES.get(),
        MOBS.get(),
        mob.view(),
    ) else {
        return false;
    };
    let Some((mut b, busy)) = state(k, |s| (s.brain, s.action.is_some())) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    let retreat = b
        .retreat
        .filter(|r| !r.used && (r.pending || length_squared(offset(r.at, v.position)) <= 100.0));
    let eligible = (b.target.is_some() || retreat.is_some() || ground_locked(mob))
        && mob.vehicle().is_none()
        && mobs.passengers(mob).is_empty()
        && allowed(world, mob);
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) && eligible;
    }
    if !eligible || busy {
        return false;
    }

    let air = aerial(mob);
    if let Some(r) = retreat {
        if !air {
            ai.stop(mob);
        }
        if face(mob, v, r.at, !air) && begin(world, mob, Ability::Flare, None) {
            state(k, |s| {
                if let Some(r) = s.brain.retreat.as_mut() {
                    r.used = true;
                    r.pending = false;
                }
            });
        }
        return false;
    }

    let Some(target) = b.target else { return false };
    if ai.target(mob) != Some(target.id) {
        return false;
    }
    let Some((at, visible)) = entities
        .with_entity(world, target.id, |t| {
            if mobs.uuid(t) != Some(target.uuid) || !enemy(world, mob, t) {
                return None;
            }
            Some((t.view()?.position, crate::senses::visible(world, mob, t)))
        })
        .flatten()
    else {
        return false;
    };
    let now = tick_count();
    let distance2 = length_squared(offset(at, v.position));
    let tame = crate::taming::is_tamed(mob);
    b.assess(now, tame, air, distance2);
    let prey_only = target.source == TargetSource::Hunt
        && !mobs
            .last_hurt_by_mob(mob)
            .is_some_and(|(id, _)| id == target.id);
    let flare = !prey_only && !b.opened;
    let approach = if flare { 29.0 } else { 3.75 };

    if air && (!flare || distance2 > approach * approach) {
        // Keep the shared landing executor advancing until it reaches ground.
        crate::combat::air::land(world, mob, v, at, 2.2);
    } else if !air && distance2 > approach * approach {
        if now >= b.next_route || !ai.navigating(mob) {
            let walk = crate::dragon_config::extra("sylvestria", "ground_walk_speed", 0.11);
            let run = crate::dragon_config::extra("sylvestria", "ground_run_speed", 0.35);
            if walk > 0.0 && run > 0.0 {
                ai.walk_to(mob, at, run / walk * if b.rush { 1.0 } else { 0.6 });
            }
            b.next_route = now + 10;
        }
        ai.look_at(mob, at);
    } else {
        ai.stop(mob);
    }

    if visible
        && (air || b.rush)
        && (!air || flare)
        && distance2 <= if flare { 29.0 * 29.0 } else { 16.0 }
    {
        ai.stop(mob);
        if face(mob, v, at, true) {
            if flare {
                if begin(world, mob, Ability::Flare, None) {
                    b.opened = true;
                }
            } else {
                let prey = (!tame || prey_only).then_some(target);
                begin(world, mob, Ability::Claw, prey);
            }
        }
    }
    state(k, |s| s.brain = b);
    false
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(k) = ensure(mob) else { return };
    let now = tick_count();
    let permitted = allowed(world, mob);
    let air = aerial(mob);
    let Some((event, changed, lock_ground)) = state(k, |s| {
        if s.last_tick == Some(now) {
            return None;
        }
        s.last_tick = Some(now);
        s.seen = now;
        let before = s.cooldowns;
        s.cooldowns.advance();
        if let Some(done) = s.finished.take() {
            s.cooldowns.finish(done);
        }
        let mut event = None;
        let mut lock_ground = false;
        if let Some(a) = s.action.as_mut() {
            if !permitted || a.air != air {
                s.finished = Some(a.ability);
                s.action = None;
            } else {
                lock_ground = a.ability == Ability::Flare && !a.air;
                event = a.ability.event(a.air, a.age);
                a.age += 1;
                if a.age >= a.ability.duration() {
                    s.finished = Some(a.ability);
                    s.action = None;
                }
            }
        }
        Some((
            event,
            (before != s.cooldowns).then_some(s.cooldowns),
            lock_ground,
        ))
    })
    .flatten() else {
        return;
    };
    if let Some(cooldowns) = changed {
        cooldowns.save(mob);
    }
    if lock_ground {
        hold(mob);
    }
    match event {
        Some(Event::First) => claw(world, mob, k, false),
        Some(Event::Second) => claw(world, mob, k, true),
        Some(Event::Reveal) => reveal(world, mob),
        None => {}
    }
    if !lock_ground {
        acquire(world, mob, k, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::player_actions::{ACTION_HELD, ACTION_RELEASED, MOUNTED_USE};

    #[test]
    fn only_two_press_bindings() {
        assert_eq!(input(MOUNTED_ATTACK, ACTION_PRESSED), Some(Ability::Claw));
        assert_eq!(
            input("saintsdragons:ability_secondary", ACTION_PRESSED),
            Some(Ability::Flare)
        );
        for key in [
            MOUNTED_USE,
            "saintsdragons:ability_primary",
            "saintsdragons:ability_tertiary",
            "saintsdragons:ascend",
        ] {
            assert_eq!(input(key, ACTION_PRESSED), None);
        }
        for phase in [ACTION_HELD, ACTION_RELEASED] {
            assert_eq!(input(MOUNTED_ATTACK, phase), None);
            assert_eq!(input("saintsdragons:ability_secondary", phase), None);
        }
    }

    #[test]
    fn released_hit_windows_and_recovery() {
        for (air, first, second) in [(false, 15, 20), (true, 11, 15)] {
            let events: Vec<_> = (0..Ability::Claw.duration())
                .filter_map(|t| Ability::Claw.event(air, t).map(|e| (t, e)))
                .collect();
            assert_eq!(events, [(first, Event::First), (second, Event::Second)]);
            let reveals: Vec<_> = (0..Ability::Flare.duration())
                .filter(|&t| Ability::Flare.event(air, t) == Some(Event::Reveal))
                .collect();
            assert_eq!(reveals, [10]);
        }
        assert_eq!(Ability::Claw.duration(), 39);
        assert_eq!(Ability::Flare.duration(), 36);
        let mut c = Cooldowns::default();
        c.finish(Ability::Flare);
        for _ in 0..10 {
            assert!(!c.ready(Ability::Claw));
            c.advance();
        }
        assert!(c.ready(Ability::Claw));
        assert!(!c.ready(Ability::Flare));
        for _ in 0..50 {
            c.advance();
        }
        assert!(c.ready(Ability::Flare));
    }

    #[test]
    fn wing_visibility_requires_facing_clear_ray_and_range() {
        let d = Display::new([0.0; 3], 0.0, 1.0);
        let eye = [0.0, 2.5, 10.0];
        let toward = [0.0, 0.0, -1.0];
        assert!(d.visible(eye, toward, |p| p[0] < 0.0));
        assert!(d.visible(eye, toward, |p| p[0] > 0.0));
        assert!(!d.visible(eye, toward, |_| false));
        assert!(!d.visible(eye, forward(0.0), |_| true));
        assert!(!d.visible([0.0, 2.5, -5.0], forward(0.0), |_| true));
        assert!(d.visible([0.0, 2.5, 30.5], toward, |_| true));
        assert!(!d.visible([0.0, 2.5, 30.501], toward, |_| true));
        assert!(!d.visible([12.0, 2.5, 1.0], [-1.0, 0.0, 0.0], |_| true));
        let male = Display::new([0.0; 3], 0.0, 0.78);
        assert!((male.center[1] - 1.95).abs() < 1e-9);
    }

    #[test]
    fn body_sweep_and_passive_reach_are_distinct() {
        let origin = EntityView {
            body_yaw: 0.0,
            yaw: 90.0,
            ..Default::default()
        };
        let body = EntityBody {
            min: [-1.0, 0.0, -1.0],
            max: [1.0, 2.0, 1.0],
            ..Default::default()
        };
        let (from, min, max) = sweep(origin, body, false);
        assert!((from[2] - 1.7).abs() < 1e-9);
        assert!((from[1] - 1.04).abs() < 1e-9);
        assert_eq!(min[0], -1.5);
        assert!((max[2] - 7.2).abs() < 1e-9);
        let (_, _, air_max) = sweep(origin, body, true);
        assert!((air_max[2] - max[2] - 2.5).abs() < 1e-9);
        let prey = EntityView {
            position: [0.0, 0.0, 6.0],
            ..Default::default()
        };
        let victim = EntityBody {
            min: [-0.5, 0.0, 5.5],
            max: [0.5, 1.0, 6.5],
            ..Default::default()
        };
        assert!(reaches(origin, body, prey, victim, false));
        let far = EntityView {
            position: [0.0, 0.0, 6.01],
            ..prey
        };
        assert!(!reaches(origin, body, far, victim, false));
        assert!(reaches(origin, body, far, victim, true));
    }

    fn defense_target(id: i32, source: TargetSource) -> Target {
        Target {
            id,
            uuid: [id as u8; 16],
            source,
        }
    }

    #[test]
    fn owner_defense_retains_priority_across_successive_polls() {
        use TargetSource::{OwnerHurt, Retaliation};

        let mut b = Brain::default();
        let events = [Some((1, 50)), Some((2, 50)), Some((3, 50))];
        let resolve = |id, source| Some(defense_target(id, source));
        let first = b.poll_defense(None, false, 50, events, resolve);
        assert_eq!(first, Some(defense_target(1, OwnerHurt)));
        b.engage(first);
        b.opened = true;

        // The owner's attack is consumed but cannot replace their attacker.
        let next = b.poll_defense(first, false, 51, events, resolve);
        assert_eq!(next, None);
        assert_eq!(b.last_events[1], events[1]);
        b.engage(next.or(first));
        assert!(b.opened);

        // Retaliation remains pending while this target is valid.
        assert_eq!(b.poll_defense(first, false, 52, events, resolve), None);
        assert_eq!(b.last_events[2], None);
        assert_eq!(
            b.poll_defense(None, false, 53, events, resolve),
            Some(defense_target(3, Retaliation))
        );
    }

    #[test]
    fn retaliation_waits_for_committed_attack_and_respects_expiry() {
        use TargetSource::{Hunt, Retaliation};

        let mut b = Brain::default();
        let prey = Some(defense_target(4, Hunt));
        let events = [None, None, Some((5, 20))];
        let resolve = |id, source| Some(defense_target(id, source));
        assert_eq!(b.poll_defense(prey, true, 30, events, resolve), None);
        assert_eq!(b.last_events[2], None);
        assert_eq!(
            b.poll_defense(prey, false, 120, events, resolve),
            Some(defense_target(5, Retaliation))
        );
        assert_eq!(b.poll_defense(None, false, 120, events, resolve), None);

        let mut expired = Brain::default();
        assert_eq!(expired.poll_defense(prey, true, 120, events, resolve), None);
        assert_eq!(
            expired.poll_defense(prey, false, 121, events, resolve),
            None
        );

        let mut lost = Brain::default();
        assert_eq!(
            lost.poll_defense(None, true, 30, events, resolve),
            Some(defense_target(5, Retaliation))
        );
    }

    #[test]
    fn owner_defense_promotes_same_target_without_reopening_flare() {
        use TargetSource::{Hunt, OwnerAttacked, OwnerHurt};

        let mut b = Brain::default();
        let prey = Some(defense_target(6, Hunt));
        b.engage(prey);
        b.opened = true;
        let resolve = |id, source| Some(defense_target(id, source));
        let attack = [None, Some((6, 70)), None];
        let promoted = b.poll_defense(prey, true, 70, attack, resolve);
        assert_eq!(promoted, Some(defense_target(6, OwnerAttacked)));
        b.engage(promoted);
        assert!(b.opened);

        let hurt = [Some((7, 71)), None, None];
        let replacement = b.poll_defense(promoted, true, 71, hurt, resolve);
        assert_eq!(replacement, Some(defense_target(7, OwnerHurt)));
        b.engage(replacement);
        assert!(!b.opened);
    }

    #[test]
    fn wild_assessment_and_engagement_identity() {
        let mut b = Brain::default();
        let prey = Target {
            id: 8,
            uuid: [1; 16],
            source: TargetSource::Hunt,
        };
        b.engage(Some(prey));
        b.assess(100, false, false, 9.0);
        b.assess(139, false, false, 9.0);
        assert!(!b.rush);
        b.assess(140, false, false, 82.0);
        assert!(!b.rush);
        b.assess(141, false, false, 81.0);
        assert!(b.rush);
        b.opened = true;
        b.engage(Some(prey));
        assert!(b.opened);
        b.engage(Some(Target {
            uuid: [2; 16],
            ..prey
        }));
        assert!(!b.opened && !b.rush);
        b.assess(142, true, false, 999.0);
        assert!(b.rush);
    }

    #[test]
    fn lone_prey_allows_one_neighbour_but_not_two() {
        let a = ([1; 16], [0.0; 3]);
        let b = ([2; 16], [10.0, 0.0, 0.0]);
        let c = ([3; 16], [0.0, 0.0, 10.0]);
        assert!(lone(&[a, b], a.0, a.1));
        assert!(!lone(&[a, b, c], a.0, a.1));
        assert!(lone(&[a, b, ([3; 16], [0.0, 0.0, 10.01])], a.0, a.1));
    }

    #[test]
    fn recovery_round_trips_without_an_active_attack() {
        let mut c = Cooldowns::default();
        c.finish(Ability::Claw);
        let saved = fastnbt::to_bytes(&c).unwrap();
        let restored: Cooldowns = fastnbt::from_bytes(&saved).unwrap();
        assert_eq!(restored.claw, 10);
        assert_eq!(restored.global, 10);
        assert_eq!(restored.flare, 0);
    }
}

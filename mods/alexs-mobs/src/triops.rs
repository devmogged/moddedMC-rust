//! Alex's Mobs 1.22.9 triops.
use super::{pack2_items as food_items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, ContentEvent, World, WorldExtension},
    effects,
    entities::{self, Entity},
    equipment,
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const KIND: &str = "alexsmobs:triops";
const BUCKET: &str = "alexsmobs:triops_bucket";
const BUCKET_STATE: &str = "alexsmobs:triops";
pub const BREED: u64 = 0x5452_1001;
pub const FOOD: u64 = 0x5452_1004;
pub const LAY: u64 = 0x5452_1005;
const EGG: &str = "alexsmobs:triops_eggs";

pub(crate) fn travel(world: World<'_>, mob: Entity<'_>, input: [f64; 3]) -> bool {
    // The release also increments moveDistance. No other code in 1.22.9 reads it.
    super::wander::in_water_or_bubble(world, mob)
        && super::release_motion::swim_in_fluid(mob, input, false, [0.9, 0.8, 0.9], -0.005)
}

#[derive(Serialize, Deserialize)]
struct EggTimer {
    due: i64,
}

static HAS_EGGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static EGGS: LazyLock<Mutex<HashMap<usize, HashMap<Pos, i64>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn hatch_delay(roll: u64) -> i64 {
    3600 + (roll % 8400) as i64
}

fn hatch_count(roll: u64) -> u64 {
    2 + roll % 2
}

fn egg_survives(below: &str, here: &str) -> bool {
    below == "minecraft:water" && here == "minecraft:empty"
}

fn egg_site(world: World<'_>, pos: Pos) -> Option<bool> {
    let below = world.fluid_id(Pos {
        y: pos.y - 1,
        ..pos
    })?;
    let here = world.fluid_id(pos)?;
    Some(egg_survives(&below, &here))
}

/// Frogspawn inherits a 3600..12000 tick placement delay. The SDK has no
/// scheduled block callback, so persist the absolute due time in the egg.
static EGG_AIR_STATES: std::sync::OnceLock<(Option<u32>, Option<u32>)> = std::sync::OnceLock::new();

pub(super) fn tick_eggs(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_EGGS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut timers = {
        let mut map = EGGS.lock().unwrap_or_else(|e| e.into_inner());
        if events.is_empty() && !map.contains_key(&world.id()) {
            HAS_EGGS.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
            return;
        }
        let removed = map.remove(&world.id()).unwrap_or_default();
        HAS_EGGS.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
        removed
    };
    let (Ok(c), Ok(m), Ok(es), Some(now)) = (
        content::require(),
        mobs::require(),
        entities::require(),
        world.game_time(),
    ) else {
        if !timers.is_empty() {
            EGGS.lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(world.id(), timers);
            HAS_EGGS.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        return;
    };
    let &(Some(egg), Some(air)) =
        EGG_AIR_STATES.get_or_init(|| (c.state(EGG), c.state("minecraft:air")))
    else {
        return;
    };
    for event in events {
        let p = event.position;
        if event.reason == content::UNLOADED || event.state != egg {
            timers.remove(&p);
            continue;
        }
        let mut current = [content::UNLOADED_STATE];
        if !world.read(&[p], &mut current) || current[0] != egg {
            timers.remove(&p);
            continue;
        }
        if egg_site(world, p) == Some(false) {
            super::replace_block(world, p, egg, air);
            timers.remove(&p);
            continue;
        }
        if let std::collections::hash_map::Entry::Vacant(entry) = timers.entry(p) {
            let due = world
                .entity(p)
                .and_then(|bytes| fastnbt::from_bytes::<EggTimer>(&bytes).ok())
                .map_or_else(
                    || now.saturating_add(hatch_delay(random(8400))),
                    |timer| timer.due,
                );
            if fastnbt::to_bytes(&EggTimer { due }).is_ok_and(|bytes| world.set_entity(p, &bytes)) {
                entry.insert(due);
            }
        }
    }
    timers.retain(|&p, due| {
        if now < *due {
            return true;
        }
        let mut state = [content::UNLOADED_STATE];
        if !world.read(&[p], &mut state) || state[0] != egg {
            return false;
        }
        let Some(survives) = egg_site(world, p) else {
            return true;
        };
        if !super::replace_block(world, p, egg, air) {
            return true;
        }
        if !survives {
            return false;
        }
        for _ in 0..hatch_count(random(2)) {
            if let Some(id) = m.spawn(
                world,
                KIND,
                [f64::from(p.x), f64::from(p.y) - 0.5, f64::from(p.z)],
            ) {
                es.with_entity(world, id, |e| {
                    m.make_persistent(e);
                    let mut state = State::load(m, e);
                    state.baby_age = -12000;
                    state.save(m, e);
                    e.change(&entities::EntityChange {
                        mask: entities::SET_YAW,
                        yaw: (1 + random(360)) as f32,
                        ..Default::default()
                    });
                });
            }
        }
        false
    });
    if !timers.is_empty() {
        EGGS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(world.id())
            .or_default()
            .extend(timers);
        HAS_EGGS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

// EntityTriops.addAdditionalSaveData (1.22.9). Only these fields travel
// through the item; the carrier already handles FromBucket and health.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct TriopsTag {
    fed_carrot: bool,
    pregnant: bool,
    breed_cooldown: u32,
    triops_scale: f32,
    baby_age: i32,
}

impl TriopsTag {
    fn released(self) -> State {
        State {
            fed: self.fed_carrot,
            pregnant: self.pregnant,
            cooldown: self.breed_cooldown,
            scale: self.triops_scale,
            baby_age: self.baby_age,
            ..State::default()
        }
    }
}

fn bucket_released(e: Entity<'_>) {
    // Don't revive a partner UUID, food target, navigation or an air timer
    // from the previous world. EntityTriops.loadFromBucketTag resets air.
    if let (Ok(m), Some(tag)) = (
        mobs::require(),
        e.data(BUCKET_STATE)
            .and_then(|bytes| fastnbt::from_bytes::<TriopsTag>(&bytes).ok()),
    ) {
        tag.released().save(m, e);
    }
    e.set_air_supply(2000);
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct State {
    fed: bool,
    pregnant: bool,
    cooldown: u32,
    delay: u32,
    air: i32,
    scale: f32,
    baby_age: i32,
    partner: Option<[u8; 16]>,
    driver: bool,
    destination: Option<[f64; 3]>,
    item_target: Option<[u8; 16]>,
    item_walk_cooldown: u8,
    // Snapshot for this callback only. Older saves have no bucket compound.
    #[serde(skip)]
    published: Option<TriopsTag>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            fed: false,
            pregnant: false,
            cooldown: 0,
            delay: 50,
            air: 2000,
            scale: 0.9 + random(1 << 24) as f32 / (1 << 24) as f32 * 0.2,
            baby_age: 0,
            partner: None,
            driver: false,
            destination: None,
            item_target: None,
            item_walk_cooldown: 0,
            published: None,
        }
    }
}
impl State {
    fn load(m: mobs::Mobs, e: Entity<'_>) -> Self {
        let mut state: Self = m
            .state(e)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        state.published = e
            .data(BUCKET_STATE)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok());
        state
    }
    fn bucket_tag(&self) -> TriopsTag {
        TriopsTag {
            fed_carrot: self.fed,
            pregnant: self.pregnant,
            breed_cooldown: self.cooldown,
            triops_scale: self.scale,
            baby_age: self.baby_age,
        }
    }
    fn save(&self, m: mobs::Mobs, e: Entity<'_>) {
        let tag = self.bucket_tag();
        if self.published != Some(tag)
            && let Ok(bytes) = fastnbt::to_bytes(&tag)
        {
            e.set_data(BUCKET_STATE, &bytes);
        }
        if let Ok(b) = serde_json::to_vec(self) {
            m.set_state(e, &b);
        }
    }
    fn ready(&self, wet: bool) -> bool {
        wet && self.fed && self.cooldown == 0 && !self.pregnant
    }
    fn air_tick(&mut self, wet: bool) -> bool {
        if wet {
            self.air = 2000;
        } else {
            self.air -= 1;
        }
        if self.air <= -20 {
            self.air = 0;
            true
        } else {
            false
        }
    }
    fn finish(&mut self, roll: u64) {
        self.fed = false;
        self.cooldown = 1200 + roll as u32;
        self.partner = None;
        self.driver = false;
    }
    fn item_walk_due(&mut self, roll: impl FnOnce() -> u64) -> bool {
        if self.item_walk_cooldown > 0 {
            self.item_walk_cooldown -= 1;
            false
        } else {
            self.item_walk_cooldown = 30 + (roll() % 40) as u8;
            true
        }
    }
}
fn pos(p: [f64; 3]) -> Pos {
    Pos::from_coords(p)
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn water(w: World<'_>, p: Pos) -> bool {
    w.is_water(p)
}
fn wet(w: World<'_>, e: Entity<'_>) -> bool {
    e.water_contact().map_or_else(
        || e.view().is_some_and(|v| water(w, pos(v.position))),
        |c| c.0,
    )
}
fn air(w: World<'_>, p: Pos) -> bool {
    let mut raw = [content::UNLOADED_STATE];
    w.read(&[p], &mut raw)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(raw[0]))
            .is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
}
fn carrot(id: &str) -> bool {
    food_items::tagged("alexsmobs:triops_breedables", id)
}
fn food(id: &str) -> bool {
    carrot(id) || id == "alexsmobs:mosquito_larva"
}
fn item_bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (at.map(|x| x - 8.5), at.map(|x| x + 9.5))
}
fn item_ready(age: Option<i32>, is_food: bool) -> bool {
    age.is_some_and(|age| age > 10) && is_food
}
fn empty_main_hand(e: Entity<'_>) -> bool {
    equipment::require().is_ok_and(|eq| eq.living_held_item(e, true).is_none())
}
fn feed(w: World<'_>, m: mobs::Mobs, e: Entity<'_>, s: &mut State, breed: bool) {
    m.heal(e, 5.);
    if let (Ok(fx), Some(v)) = (effects::require(), e.view()) {
        fx.emit_game_event(w, "minecraft:eat", v.position, Some(e.id()));
        fx.play_sound(w, v.position, "minecraft:entity.cat.eat", 5, 1., 1.);
        if breed && s.cooldown == 0 {
            fx.particles(w, "minecraft:happy_villager", v.position, [0.3; 3], 0., 5);
        }
    }
    if breed {
        s.fed = true;
        m.make_persistent(e);
    }
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(e), Ok(m)) = (click.mob, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(id) = click.stack.read().as_deref().and_then(food_items::item) else {
        return UseResult::Pass;
    };
    let mut s = State::load(m, e);
    if s.fed || !food(&id) {
        return UseResult::Pass;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    feed(click.world, m, e, &mut s, carrot(&id));
    s.save(m, e);
    UseResult::Success
}
pub fn tick(w: World<'_>, e: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), e.view()) else {
        return;
    };
    let mut s = State::load(m, e);
    s.cooldown = s.cooldown.saturating_sub(1);
    if s.baby_age < 0 {
        s.baby_age += 1;
    }
    e.set_air_supply(s.air.max(1));
    let in_water = wet(w, e);
    if s.air_tick(in_water) && random(2) == 0 {
        e.hurt("minecraft:dry_out", 1.);
    }
    let scale = f64::from(s.scale) * if s.baby_age < 0 { 0.5 } else { 1. };
    if e.attribute_value("minecraft:scale")
        .is_some_and(|v| (v - scale).abs() > 1e-6)
        && let Ok(h) = mobs::require_health()
    {
        h.set_attribute(e, "minecraft:scale", scale);
    }
    e.set_pitch(-(v.motion[1] as f32 * 2.2).to_degrees());
    if let Ok(presentation) = mobs::require_presentation() {
        let land = !in_water && v.on_ground;
        presentation.set(w, e, if land { "land" } else { "" }, "");
    }
    s.save(m, e);
}
fn laying_column(
    mut q: Pos,
    floor: i32,
    mut is_air: impl FnMut(Pos) -> bool,
    mut is_water: impl FnMut(Pos) -> bool,
) -> Option<Pos> {
    while q.y > floor && is_air(Pos { y: q.y - 1, ..q }) {
        q.y -= 1;
    }
    (q.y > floor && is_air(q) && is_water(Pos { y: q.y - 1, ..q })).then_some(q)
}

fn laying_site(w: World<'_>, p: Pos) -> Option<[f64; 3]> {
    let floor = w.min_y()?;
    for _ in 0..10 {
        let q = Pos {
            x: p.x + random(10) as i32 - 5,
            y: p.y + 10,
            z: p.z + random(10) as i32 - 5,
        };
        if let Some(q) = laying_column(q, floor, |q| air(w, q), |q| water(w, q)) {
            return Some([q.x as f64 + 0.5, q.y as f64, q.z as f64 + 0.5]);
        }
    }
    None
}
pub fn owns(key: u64) -> bool {
    matches!(key, BREED | FOOD | LAY)
}
// A saved partner UUID is not proof of the currently resolved actor's
// logical species or identity. Admit the borrowed entity before touching
// its opaque state, movement, or the driver's pregnancy.
fn with_partner_identity<T>(
    kind: Option<&str>,
    actual_uuid: Option<[u8; 16]>,
    expected_uuid: [u8; 16],
    visit: impl FnOnce() -> T,
) -> Option<T> {
    (kind == Some(KIND) && actual_uuid == Some(expected_uuid)).then(visit)
}

fn with_breeding_partner<T>(
    world: World<'_>,
    mobs: mobs::Mobs,
    entities: entities::Entities,
    partner: Option<[u8; 16]>,
    visit: impl FnOnce(Entity<'_>) -> T,
) -> Option<T> {
    let uuid = partner?;
    entities
        .with_entity(world, mobs.by_uuid(world, &uuid)?, |other| {
            with_partner_identity(mobs.kind(other), mobs.uuid(other), uuid, || visit(other))
        })
        .flatten()
}

fn breeding_candidates(
    bounds: Option<([f64; 3], [f64; 3])>,
    triops: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    let Some((min, max)) = bounds else {
        return Vec::new();
    };
    if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i]) {
        return Vec::new();
    }
    let extent = [10.0, 8.0, 10.0];
    let min = std::array::from_fn(|i| min[i] - extent[i]);
    let max = std::array::from_fn(|i| max[i] + extent[i]);
    if min.iter().chain(&max).any(|v| !v.is_finite()) {
        return Vec::new();
    }
    query(min, max, triops, moddedmc_api::abi::ENTITY_NON_LIVING)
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
    let mut s = State::load(m, e);
    let result = match phase {
        goal_phase::CAN_START => match key {
            BREED if s.ready(wet(w, e)) && s.partner.is_none() => {
                if s.delay > 0 {
                    s.delay -= 1;
                    false
                } else {
                    s.delay = 50 + random(50) as u32;
                    let mut best = None;
                    let bounds = e.body().map(|body| (body.min, body.max));
                    let query = |min, max, except, exclude| {
                        es.entities_matching(w, min, max, except, exclude)
                    };
                    for id in breeding_candidates(bounds, e.id(), query) {
                        if let Some(Some((d, uuid))) = es.with_entity(w, id, |o| {
                            let t = o.view()?;
                            (m.kind(o) == Some(KIND)
                                && State::load(m, o).ready(wet(w, o))
                                && State::load(m, o).partner.is_none())
                            .then(|| (dist(v.position, t.position), m.uuid(o)))
                            .and_then(|(d, u)| Some((d, u?)))
                        }) && best.is_none_or(|(bd, _)| d < bd)
                        {
                            best = Some((d, uuid));
                        }
                    }
                    s.partner = best.map(|(_, u)| u);
                    s.driver = s.partner.is_some();
                    s.driver
                }
            }
            LAY if s.pregnant && random(30) == 0 => {
                s.destination = laying_site(w, pos(v.position));
                s.destination.is_some()
            }
            FOOD if !s.fed
                && e.vehicle().is_none()
                && empty_main_hand(e)
                && (w
                    .game_time()
                    .is_some_and(|t| t.unsigned_abs().is_multiple_of(10))
                    || random(10) == 0) =>
            {
                let mut best = None;
                if let Ok(st) = stacks::require() {
                    let (min, max) = item_bounds(v.position);
                    for id in es.entities_matching(
                        w,
                        min,
                        max,
                        e.id(),
                        entities::ENTITY_HANGING
                            | entities::ENTITY_PUSH_IGNORED
                            | entities::ENTITY_IS_PLAYER,
                    ) {
                        if let Some(Some((d, uuid))) = es.with_entity(w, id, |o| {
                            let b = st.entity_stack(o)?;
                            let id = food_items::item(&b)?;
                            let t = o.view()?;
                            let uuid = m.uuid(o)?;
                            item_ready(o.age(), food(&id))
                                .then_some((dist(v.position, t.position), uuid))
                        }) && best.is_none_or(|(bd, _)| d < bd)
                        {
                            best = Some((d, uuid));
                        }
                    }
                }
                s.item_target = best.map(|(_, uuid)| uuid);
                s.item_target.is_some()
            }
            _ => false,
        },
        goal_phase::CONTINUE => match key {
            BREED => {
                s.driver
                    && s.ready(wet(w, e))
                    && with_breeding_partner(w, m, es, s.partner, |o| {
                        State::load(m, o).ready(wet(w, o))
                    })
                    .unwrap_or(false)
            }
            FOOD => {
                ai.navigating(e)
                    && s.item_target
                        .and_then(|uuid| m.by_uuid(w, &uuid))
                        .is_some_and(|id| {
                            es.with_entity(w, id, |o| {
                                stacks::require().is_ok_and(|st| st.entity_stack(o).is_some())
                            })
                            .unwrap_or(false)
                        })
            }
            LAY => s.pregnant && s.destination.is_some_and(|p| air(w, pos(p))),
            _ => false,
        },
        goal_phase::START => {
            if key == FOOD
                && let Some(id) = s.item_target.and_then(|uuid| m.by_uuid(w, &uuid))
            {
                es.with_entity(w, id, |o| {
                    if let Some(t) = o.view()
                        && s.item_walk_due(|| random(40))
                    {
                        ai.walk_to(e, t.position, 1.);
                    }
                });
            }
            if key == BREED {
                with_breeding_partner(w, m, es, s.partner, |o| {
                    let mut other = State::load(m, o);
                    other.partner = m.uuid(e);
                    other.save(m, o);
                });
            }
            if let Some(p) = s.destination {
                ai.walk_to(e, p, 1.);
            }
            false
        }
        goal_phase::TICK => {
            if key == BREED {
                with_breeding_partner(w, m, es, s.partner, |o| {
                    if let Some(t) = o.view() {
                        ai.walk_to(e, t.position, 1.);
                        ai.walk_to(o, v.position, 1.);
                        if dist(v.position, t.position) < 1.2_f64.powi(2) {
                            s.pregnant = true;
                            if let Ok(fx) = effects::require() {
                                fx.particles(w, "minecraft:heart", v.position, [0.2; 3], 0., 1);
                            }
                        }
                    }
                });
            } else if key == FOOD {
                if let (Some(id), Ok(st)) = (
                    s.item_target.and_then(|uuid| m.by_uuid(w, &uuid)),
                    stacks::require(),
                ) {
                    let found = es
                        .with_entity(w, id, |o| {
                            let Some(t) = o.view() else { return false };
                            let Some(b) = st.entity_stack(o) else {
                                return false;
                            };
                            if s.item_walk_due(|| random(40)) {
                                ai.walk_to(e, t.position, 1.);
                            }
                            if dist(v.position, t.position) < 2. && empty_main_hand(e) {
                                // Dropped edible food sets fed only off cooldown.
                                if st.take_one(o, &b).is_some()
                                    && stacks::require_inspection()
                                        .ok()
                                        .and_then(|i| i.food(&b))
                                        .is_some()
                                {
                                    let breed = s.cooldown == 0;
                                    feed(w, m, e, &mut s, breed);
                                }
                                return false;
                            }
                            true
                        })
                        .unwrap_or(false);
                    if !found {
                        s.item_target = None;
                        ai.stop(e);
                    }
                }
            } else if let Some(p) = s.destination {
                ai.walk_to(e, p, 1.);
                if key == LAY
                    && dist(v.position, p) < 2.
                    && let Ok(c) = content::require()
                    && let Some(egg) = c.state(EGG)
                {
                    let q = pos(p);
                    let mut old = [content::UNLOADED_STATE];
                    if air(w, q)
                        && water(w, Pos { y: q.y - 1, ..q })
                        && w.read(&[q], &mut old)
                        && super::replace_block(w, q, old[0], egg)
                    {
                        s.pregnant = false;
                        s.destination = None;
                    }
                }
            }
            false
        }
        goal_phase::STOP => {
            if key == BREED {
                with_breeding_partner(w, m, es, s.partner, |o| {
                    let mut other = State::load(m, o);
                    if other.partner == m.uuid(e) {
                        other.partner = None;
                        other.save(m, o);
                    }
                });
                s.finish(random(3600));
            }
            if key == FOOD {
                s.item_target = None;
            }
            s.destination = None;
            ai.stop(e);
            false
        }
        _ => false,
    };
    s.save(m, e);
    result
}
pub fn spawn_rule(w: World<'_>, check: &SpawnCheck<'_>) -> bool {
    super::semi_aquatic::surface_spawn(w, check.position)
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(e);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_presentation()?;
    mobs::require_loot()?;
    mobs::require_lifecycle()?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_fish_buckets()?.require_preserved_data()?;
    entities::require()?.require_extension(entities::EntitiesExtension::Data)?;
    stacks::require()?.require_pickup()?;
    stacks::require_inspection()?;
    equipment::require()?.require_living_hands()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    content::require()?.require_extension(WorldExtension::FluidId)?;
    content::require()?.require_extension(WorldExtension::GameTime)?;
    content::require()?.require_extension(WorldExtension::MobWorldQueries)?;
    content::require()?.require_extension(WorldExtension::DimensionMinimumY)?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cod",
            attributes: &[
                ("minecraft:max_health", 4.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:scale", 1.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.7, 0.25, 0.2125],
        false,
        "",
    )?;
    for biome in super::jerboa::BIOMES {
        m.add_spawn(
            reg,
            &Spawn {
                kind: KIND,
                biomes: biome,
                category: SpawnCategory::WaterAmbient,
                weight: 8,
                min_count: 2,
                max_count: 6,
                location: SpawnLocation::InWater,
                carrier_rules: false,
            },
            super::spawn_rule,
        )?;
    }
    let ai = mob_ai::require().map_err(missing)?;
    for (key, priority, controls) in [
        (BREED, 0, goal_control::MOVE),
        (LAY, 1, goal_control::MOVE),
        (FOOD, 1, goal_control::TARGET),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls,
            },
        )?;
    }
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:triops_hurt",
        "alexsmobs:triops_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    super::fish_bucket::register_cod_carrier(reg, BUCKET, "Bucket of Triops")?;
    let buckets = mobs::require_fish_buckets().map_err(missing)?;
    buckets.bind(reg, BUCKET, KIND)?;
    buckets.preserve_data(reg, BUCKET, BUCKET_STATE, bucket_released)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    let c = content::require().map_err(missing)?;
    c.add_block(
        reg,
        &content::Block {
            id: EGG,
            display_name: "Triops Eggs",
            entity: EGG,
            item_model: "minecraft:item/frogspawn",
            states: &[content::State {
                properties: "",
                physical: "minecraft:frogspawn",
                model: "minecraft:block/frogspawn",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            }],
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breeding_partner_callbacks_require_exact_live_species_and_uuid() {
        let expected = [1; 16];
        for (kind, observed_uuid) in [
            (None, Some(expected)),
            (Some("minecraft:cod"), Some(expected)),
            (Some("alexsmobs:flying_fish"), Some(expected)),
            (Some("fixture:triops"), Some(expected)),
            (Some(KIND), None),
            (Some(KIND), Some([2; 16])),
        ] {
            let mut called = false;
            assert_eq!(
                with_partner_identity(kind, observed_uuid, expected, || {
                    called = true;
                    7
                }),
                None
            );
            assert!(!called, "{kind:?} {observed_uuid:?}");
        }

        let mut called = false;
        assert_eq!(
            with_partner_identity(Some(KIND), Some(expected), expected, || {
                called = true;
                7
            }),
            Some(7)
        );
        assert!(called);
    }

    #[test]
    fn bucket_carries_biology_but_not_ai_state() {
        let original = State {
            fed: true,
            pregnant: true,
            cooldown: 1240,
            scale: 0.9375,
            baby_age: -9300,
            air: 16,
            partner: Some([3; 16]),
            driver: true,
            item_target: Some([8; 16]),
            destination: Some([4., 100., -5.]),
            item_walk_cooldown: 6,
            ..State::default()
        };
        let bytes = fastnbt::to_bytes(&original.bucket_tag()).unwrap();
        let data: super::super::MobNbt = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(data.len(), 5);
        assert_eq!(data["FedCarrot"], fastnbt::Value::Byte(1));
        assert_eq!(data["Pregnant"], fastnbt::Value::Byte(1));
        assert_eq!(data["BreedCooldown"], fastnbt::Value::Int(1240));
        assert_eq!(data["TriopsScale"], fastnbt::Value::Float(0.9375));
        assert_eq!(data["BabyAge"], fastnbt::Value::Int(-9300));
        let released = fastnbt::from_bytes::<TriopsTag>(&bytes).unwrap().released();
        assert_eq!(released.bucket_tag(), original.bucket_tag());
        assert_eq!(released.air, 2000);
        assert_eq!(released.partner, None);
        assert!(!released.driver);
        assert_eq!(released.item_target, None);
        assert_eq!(released.destination, None);
        assert_eq!(released.item_walk_cooldown, 0);
    }

    #[test]
    fn pre_bucket_save_retains_scale_and_age_on_first_capture() {
        let prior: State =
            serde_json::from_str(r#"{"scale":1.0625,"baby_age":-4020,"fed":true,"cooldown":72}"#)
                .unwrap();
        assert_eq!(prior.published, None);
        let released = prior.bucket_tag().released();
        assert!(released.fed);
        assert_eq!(released.scale, 1.0625);
        assert_eq!(released.baby_age, -4020);
        assert_eq!(released.cooldown, 72);
    }

    #[test]
    fn egg_site_descent_reaches_water_below_the_old_overworld_floor() {
        let start = Pos {
            x: 1024,
            y: -52,
            z: 1032,
        };
        let water = |p: Pos| p.y == -88;
        let air = |p: Pos| p.y > -88;
        assert_eq!(laying_column(start, -64, air, water), None);
        assert_eq!(
            laying_column(start, -96, air, water),
            Some(Pos { y: -87, ..start })
        );
        assert_eq!(
            laying_column(start, -64, |p| p.y > -60, |p| p.y == -60),
            Some(Pos { y: -59, ..start })
        );
    }

    #[test]
    fn egg_site_descent_never_probes_below_the_build_floor() {
        let start = Pos {
            x: 1024,
            y: 12,
            z: 1032,
        };
        let mut air_reads = 0;
        assert_eq!(
            laying_column(
                start,
                0,
                |p| {
                    assert!(p.y >= 0);
                    air_reads += 1;
                    true
                },
                |_| panic!("an all-air column cannot supply water")
            ),
            None
        );
        assert_eq!(air_reads, 12);
        assert_eq!(
            laying_column(start, 0, |p| p.y > 0, |p| p.y == 0),
            Some(Pos { y: 1, ..start })
        );
        assert_eq!(laying_column(start, 0, |p| p.y > 4, |_| false), None);
        assert_eq!(
            laying_column(
                Pos { y: -1, ..start },
                0,
                |_| panic!("start below floor"),
                |_| panic!("start below floor")
            ),
            None
        );
    }
}

#[cfg(test)]
mod breeding_query_tests {
    use super::breeding_candidates;

    #[test]
    fn breeding_query_uses_anisotropic_body_bounds_and_keeps_candidate_order() {
        let ids = breeding_candidates(
            Some(([10.0, 20.0, 30.0], [14.0, 24.0, 34.0])),
            701,
            |min, max, except, exclude| {
                assert_eq!(min, [0.0, 12.0, 20.0]);
                assert_eq!(max, [24.0, 32.0, 44.0]);
                assert_eq!(except, 701);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                (1..=300).collect()
            },
        );
        assert_eq!(ids, (1..=300).collect::<Vec<_>>());
    }

    #[test]
    fn missing_or_malformed_breeding_bounds_never_query() {
        for bounds in [
            None,
            Some(([f64::NAN, 0.0, 0.0], [1.0; 3])),
            Some(([0.0; 3], [1.0, f64::INFINITY, 1.0])),
            Some(([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3])),
            Some(([0.0, 2.0, 0.0], [1.0; 3])),
        ] {
            assert!(
                breeding_candidates(bounds, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}

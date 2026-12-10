//! Alex's Mobs 1.22.9 triops.
use super::{pack2_items as food_items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, ContentEvent, World, WorldExtension},
    effects,
    entities::{self, Entity},
    equipment,
    interaction::{self, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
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
pub const BREED: u64 = 0x5452_1001;
pub const WATER: u64 = 0x5452_1002;
pub const BOTTOM: u64 = 0x5452_1003;
pub const FOOD: u64 = 0x5452_1004;
pub const LAY: u64 = 0x5452_1005;
const EGG: &str = "alexsmobs:triops_eggs";

#[derive(Serialize, Deserialize)]
struct EggTimer {
    due: i64,
}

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
    let mut timers = {
        let mut map = EGGS.lock().unwrap_or_else(|e| e.into_inner());
        if events.is_empty() && !map.contains_key(&world.id()) {
            return;
        }
        map.remove(&world.id()).unwrap_or_default()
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
    }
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
        }
    }
}
impl State {
    fn load(m: mobs::Mobs, e: Entity<'_>) -> Self {
        m.state(e)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, m: mobs::Mobs, e: Entity<'_>) {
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
    let [x, y, z] = p.map(|v| v.floor() as i32);
    Pos { x, y, z }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn water(w: World<'_>, p: Pos) -> bool {
    matches!(
        w.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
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
    if e.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(e, native_goal_kind::ESCAPE_DANGER, 3, 1., "");
    }
    s.cooldown = s.cooldown.saturating_sub(1);
    if s.baby_age < 0 {
        s.baby_age += 1;
    }
    e.set_air_supply(s.air.max(1));
    if s.air_tick(wet(w, e)) && random(2) == 0 {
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
    s.save(m, e);
}
fn site(w: World<'_>, p: Pos, key: u64) -> Option<[f64; 3]> {
    for _ in 0..10 {
        let mut q = Pos {
            x: p.x + random(21) as i32 - 10,
            y: p.y + random(15) as i32 - 7,
            z: p.z + random(21) as i32 - 10,
        };
        if key == LAY {
            q = Pos {
                x: p.x + random(10) as i32 - 5,
                y: p.y + 10,
                z: p.z + random(10) as i32 - 5,
            };
            while q.y > -64 && air(w, Pos { y: q.y - 1, ..q }) {
                q.y -= 1;
            }
            if air(w, q) && water(w, Pos { y: q.y - 1, ..q }) {
                return Some([q.x as f64 + 0.5, q.y as f64, q.z as f64 + 0.5]);
            }
        } else if water(w, q) {
            if key == BOTTOM {
                while q.y > 1 && water(w, Pos { y: q.y - 1, ..q }) {
                    q.y -= 1;
                }
                for _ in 0..1 + random(3) {
                    if water(w, Pos { y: q.y + 1, ..q }) {
                        q.y += 1;
                    }
                }
            }
            return Some(center(q));
        }
    }
    None
}
pub fn owns(key: u64) -> bool {
    matches!(key, BREED | WATER | BOTTOM | FOOD | LAY)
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
                    for id in es.entities_in(
                        w,
                        [v.position[0] - 10., v.position[1] - 8., v.position[2] - 10.],
                        [v.position[0] + 10., v.position[1] + 8., v.position[2] + 10.],
                        e.id(),
                    ) {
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
                s.destination = site(w, pos(v.position), key);
                s.destination.is_some()
            }
            WATER if !wet(w, e) => {
                s.destination = site(w, pos(v.position), key);
                s.destination.is_some()
            }
            BOTTOM if wet(w, e) && random(7) == 0 => {
                s.destination = site(w, pos(v.position), key);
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
                    for id in es.entities_in(w, min, max, e.id()) {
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
                    && s.partner.and_then(|u| m.by_uuid(w, &u)).is_some_and(|id| {
                        es.with_entity(w, id, |o| State::load(m, o).ready(wet(w, o)))
                            .unwrap_or(false)
                    })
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
            WATER => !wet(w, e) && s.destination.is_some(),
            BOTTOM => {
                wet(w, e)
                    && s.destination.is_some_and(|p| dist(p, v.position) > 0.5)
                    && ai.navigating(e)
            }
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
            if key == BREED
                && let Some(id) = s.partner.and_then(|u| m.by_uuid(w, &u))
            {
                es.with_entity(w, id, |o| {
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
                if let Some(id) = s.partner.and_then(|u| m.by_uuid(w, &u)) {
                    es.with_entity(w, id, |o| {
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
                }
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
                if let Some(id) = s.partner.and_then(|u| m.by_uuid(w, &u)) {
                    es.with_entity(w, id, |o| {
                        let mut other = State::load(m, o);
                        if other.partner == m.uuid(e) {
                            other.partner = None;
                            other.save(m, o);
                        }
                    });
                }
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
    // Surface-water rule; the host does not expose dimension sea level.
    (50..=63).contains(&check.position.y)
        && water(w, check.position)
        && water(
            w,
            Pos {
                y: check.position.y - 1,
                ..check.position
            },
        )
}
fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(e);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?;
    mobs::require_lifecycle()?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_fish_buckets()?;
    mob_ai::require_goal_control()?;
    stacks::require()?.require_pickup()?;
    stacks::require_inspection()?;
    equipment::require()?.require_living_hands()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    content::require()?.require_extension(WorldExtension::FluidId)?;
    content::require()?.require_extension(WorldExtension::GameTime)?;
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
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (BREED, 0, goal_control::MOVE),
        (LAY, 1, goal_control::MOVE),
        (WATER, 2, goal_control::MOVE),
        (FOOD, 1, goal_control::TARGET),
        (BOTTOM, 4, goal_control::MOVE),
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
    items::require().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Triops",
            carrier: "minecraft:cod_bucket",
            model: "minecraft:item/cod_bucket",
        },
    )?;
    mobs::require_fish_buckets()
        .map_err(missing)?
        .bind(reg, BUCKET, KIND)?;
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
    fn dropped_food_uses_source_search_box_age_and_path_interval() {
        let (min, max) = item_bounds([0.; 3]);
        assert!(min.iter().all(|x| (x + 8.5).abs() < f64::EPSILON));
        assert!(max.iter().all(|x| (x - 9.5).abs() < f64::EPSILON));
        assert!(!item_ready(Some(10), true));
        assert!(item_ready(Some(11), true));
        assert!(!item_ready(Some(11), false));
        let mut s = State::default();
        assert!(s.item_walk_due(|| 39));
        for _ in 0..69 {
            assert!(!s.item_walk_due(|| panic!("path refresh is not due")));
        }
        assert!(s.item_walk_due(|| 0));
        assert_eq!(s.item_walk_cooldown, 30);
    }
    #[test]
    fn egg_timer_and_clutch_match_frogspawn_and_triops() {
        assert_eq!(hatch_delay(0), 3600);
        assert_eq!(hatch_delay(8399), 11999);
        assert_eq!(hatch_count(0), 2);
        assert_eq!(hatch_count(1), 3);
        assert!(egg_survives("minecraft:water", "minecraft:empty"));
        assert!(!egg_survives("minecraft:flowing_water", "minecraft:empty"));
        assert!(!egg_survives("minecraft:water", "minecraft:water"));
        assert!(!egg_survives("minecraft:empty", "minecraft:empty"));
        let timer = EggTimer { due: 9000 };
        let saved = fastnbt::to_bytes(&timer).unwrap();
        assert_eq!(fastnbt::from_bytes::<EggTimer>(&saved).unwrap().due, 9000);
        let loot: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/loot_table/blocks/triops_eggs.json"
        ))
        .unwrap();
        assert_eq!(loot["pools"][0]["entries"][0]["name"], EGG);
    }
    #[test]
    fn air_reserve_and_damage_cadence() {
        let mut s = State::default();
        for _ in 0..2019 {
            assert!(!s.air_tick(false));
        }
        assert!(s.air_tick(false));
        assert_eq!(s.air, 0);
        for _ in 0..19 {
            assert!(!s.air_tick(false));
        }
        assert!(s.air_tick(false));
        assert!(!s.air_tick(true));
        assert_eq!(s.air, 2000);
    }
    #[test]
    fn mate_cooldown_and_scale() {
        let mut s = State {
            fed: true,
            ..Default::default()
        };
        assert!(s.ready(true));
        assert!(!s.ready(false));
        s.finish(3599);
        assert_eq!(s.cooldown, 4799);
        assert!(!s.ready(true));
        assert!((0.9..=1.1).contains(&s.scale));
    }
}

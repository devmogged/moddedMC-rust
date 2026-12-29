//! Alex's Mobs 1.22.9 cachalot whale.
use super::random;
use moddedmc_api::saved_data;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{
    LazyLock, Mutex, OnceLock, PoisonError,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

type BreakableCache = (u64, HashMap<(bool, u32), Option<bool>>);

static BREAKABLE_CACHE: LazyLock<Mutex<BreakableCache>> =
    LazyLock::new(|| Mutex::new((0, HashMap::new())));

thread_local! {
    static WHALE_BREAK_BUFS: RefCell<(Vec<Pos>, Vec<u32>)> = const { RefCell::new((Vec::new(), Vec::new())) };
}

pub const KIND: &str = "alexsmobs:cachalot_whale";
const BIOMES: &str = "minecraft:cold_ocean|minecraft:deep_cold_ocean|minecraft:frozen_ocean|minecraft:deep_frozen_ocean|minecraft:lukewarm_ocean|minecraft:deep_ocean|minecraft:deep_lukewarm_ocean|alexscaves:abyssal_chasm";
static BEACH_KEY: OnceLock<saved_data::Key> = OnceLock::new();
static BEACH_TIMER: LazyLock<Mutex<HashMap<usize, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_BEACH_WORLD: AtomicUsize = AtomicUsize::new(0);
static NEXT_BEACH_TICK: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct BeachSchedule {
    delay: u32,
    chance: u64,
}

impl Default for BeachSchedule {
    fn default() -> Self {
        Self {
            delay: super::config::beached_cachalot_schedule().1,
            chance: 25,
        }
    }
}

fn spawn_beached(world: World<'_>, m: mobs::Mobs) -> bool {
    let Ok(es) = entities::require() else {
        return false;
    };
    let players = es.players(world);
    if players.is_empty() {
        return true;
    }
    if random(5) != 0 {
        return false;
    }
    let Some(at) = es
        .with_entity(world, players[random(players.len() as u64) as usize], |e| {
            e.view().map(|v| v.position)
        })
        .flatten()
    else {
        return false;
    };
    let origin = pos(at);
    for _ in 0..10 {
        let x = origin.x + random(168) as i32 - 84;
        let z = origin.z + random(168) as i32 - 84;
        let Some(y) = world.surface_height(x, z, moddedmc_api::abi::heightmap::WORLD_SURFACE)
        else {
            continue;
        };
        let p = Pos { x, y, z };
        if distance(center(p), at) <= 225. {
            continue;
        }
        if !((world.in_biome(p, "#minecraft:is_overworld") == Some(true)
            && world.in_biome(p, "#minecraft:is_beach") == Some(true))
            || world.in_biome(
                p,
                "terralith:gravel_beach|biomesoplenty:dune_beach|minecraft:stony_shore",
            ) == Some(true))
        {
            continue;
        }
        if !world.face_sturdy(Pos { y: y - 1, ..p }, 1) {
            continue;
        }
        if !(0..2).all(|dx| {
            (0..3).all(|dy| {
                (0..2).all(|dz| {
                    let q = Pos {
                        x: x + dx,
                        y: y + dy,
                        z: z + dz,
                    };
                    world
                        .collision_shape(q)
                        .is_some_and(|boxes| boxes.is_empty())
                        && world.fluid_id(q).as_deref() == Some("minecraft:empty")
                })
            })
        }) {
            continue;
        }
        let Some(id) = m.spawn(
            world,
            KIND,
            [x as f64 + 0.5, y as f64 + 2.5, z as f64 + 0.5],
        ) else {
            continue;
        };
        return es
            .with_entity(world, id, |e| {
                initialize(e, m, random(100) == 0);
                let mut s = State::load(m, e);
                s.beached = true;
                s.despawn_beach = true;
                s.save(m, e);
                m.make_persistent(e);
                true
            })
            .unwrap_or(false);
    }
    false
}

pub(super) fn tick_beached_spawner(world: World<'_>, now: u64) {
    let world_id = world.id();
    if world_id != 0
        && NEXT_BEACH_WORLD.load(Ordering::Acquire) == world_id
        && now < NEXT_BEACH_TICK.load(Ordering::Acquire)
    {
        return;
    }
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let (enabled, delay, chance_step) = super::config::beached_cachalot_schedule();
    if !enabled {
        return;
    }
    let (Some(&key), Ok(data), Ok(m)) = (BEACH_KEY.get(), saved_data::require(), mobs::require())
    else {
        return;
    };
    {
        let mut timers = BEACH_TIMER.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = timers.entry(world_id).or_insert(now.saturating_add(1200));
        if now < *deadline {
            if world_id != 0 {
                NEXT_BEACH_TICK.store(*deadline, Ordering::Release);
                NEXT_BEACH_WORLD.store(world_id, Ordering::Release);
            }
            return;
        }
        if !world.is_thundering() {
            return;
        }
        *deadline = now.saturating_add(1200);
        if world_id != 0 {
            NEXT_BEACH_TICK.store(*deadline, Ordering::Release);
            NEXT_BEACH_WORLD.store(world_id, Ordering::Release);
        }
    }
    let mut schedule: BeachSchedule = data
        .read(&world, key)
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();
    schedule.delay = schedule.delay.saturating_sub(1200);
    if schedule.delay == 0 {
        schedule.delay = delay;
        if m.boolean_gamerule(world, "minecraft:spawn_mobs") == Some(true) {
            let chance = schedule.chance;
            schedule.chance = chance.saturating_add(chance_step).clamp(5, 100);
            if random(100) <= chance && spawn_beached(world, m) {
                schedule.chance = chance_step;
            }
        }
    }
    if let Ok(bytes) = serde_json::to_vec(&schedule) {
        data.write(&world, key, &bytes);
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    air: i32,
    albino: bool,
    sleeping: bool,
    beached: bool,
    eyes_wet: bool,
    spout: u8,
    swim_target: Option<[f64; 3]>,
    charge: u8,
    cooldown: u8,
    #[serde(default)]
    break_delay: u8,
    last_attacker: Option<(i32, i32)>,
    echo_target: Option<i32>,
    received_echo: bool,
    echo_timer: u32,
    reward_player: Option<[u8; 16]>,
    rewarded: bool,
    love: u16,
    breed_ticks: u8,
    mate: Option<i32>,
    despawn_beach: bool,
    despawn_delay: u32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            air: 4000,
            albino: false,
            sleeping: false,
            beached: false,
            eyes_wet: false,
            spout: 0,
            swim_target: None,
            charge: 0,
            cooldown: 0,
            break_delay: 0,
            last_attacker: None,
            echo_target: None,
            received_echo: false,
            echo_timer: 0,
            reward_player: None,
            rewarded: false,
            love: 0,
            breed_ticks: 0,
            mate: None,
            despawn_beach: false,
            despawn_delay: 47999,
        }
    }
}

impl State {
    fn track_target(&mut self, target: Option<i32>) {
        if self.echo_target != target {
            self.echo_target = target;
            self.received_echo = false;
        }
    }

    fn load(_m: mobs::Mobs, e: Entity<'_>) -> Self {
        super::load_mob_state_cached(e)
    }

    fn save(&self, _m: mobs::Mobs, e: Entity<'_>) {
        let _ = super::save_mob_state_cached(e, self);
    }

    fn update_air(&mut self, wet: bool) {
        if wet {
            self.air -= 1;
        } else {
            if self.eyes_wet && self.spout == 0 && self.air < 2000 {
                self.spout = 20 + random(10) as u8;
            }
            self.air = 4000;
        }
        self.eyes_wet = wet;
    }
}

pub(super) fn pos(at: [f64; 3]) -> Pos {
    Pos::from_coords(at)
}

fn center(p: Pos) -> [f64; 3] {
    p.center()
}

pub(super) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn surface(world: World<'_>, mut p: Pos) -> Pos {
    while p.y < 255 && water(world, p) {
        p.y += 1;
    }
    p
}

fn air_block(world: World<'_>, p: Pos) -> bool {
    let mut state = [0];
    world.read(&[p], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
}

fn swim_target(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    if random(10) < 3 {
        let top = surface(world, p);
        if air_block(world, top)
            && air_block(
                world,
                Pos {
                    y: top.y + 1,
                    ..top
                },
            )
        {
            return Some([top.x as f64 + 0.5, top.y as f64 - 1., top.z as f64 + 0.5]);
        }
    }
    for i in 0..16 {
        let r = if i == 0 { 24 } else { 10 };
        let offset = |n: i32| random((2 * n + 1) as u64) as i32 - n;
        let mut q = Pos {
            x: p.x + offset(r),
            y: p.y + offset(3),
            z: p.z + offset(r),
        };
        if !water(world, q) {
            continue;
        }
        if !water(world, Pos { y: q.y + 1, ..q }) {
            q.y -= 2;
        } else if !water(world, Pos { y: q.y + 2, ..q }) {
            q.y -= 3;
        }
        if water(world, q) {
            return Some(center(q));
        }
    }
    None
}

fn sleeping_time(ticks: i64) -> bool {
    let t = ticks.rem_euclid(24000);
    t > 18000 && t < 22812
}

fn nearest(
    world: World<'_>,
    e: Entity<'_>,
    radius: f64,
    predicate: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let es = entities::require().ok()?;
    let at = e.view()?.position;
    es.entities_matching(
        world,
        at.map(|x| x - radius),
        at.map(|x| x + radius),
        e.id(),
        entities::ENTITY_HANGING | entities::ENTITY_PUSH_IGNORED | entities::ENTITY_NON_LIVING,
    )
    .into_iter()
    .filter_map(|id| {
        es.with_entity(world, id, |other| {
            let p = other.view()?.position;
            (distance(at, p) <= radius * radius && predicate(other)).then_some((id, p))
        })
        .flatten()
    })
    .min_by(|a, b| distance(at, a.1).total_cmp(&distance(at, b.1)))
}

fn prey(kind: &str) -> bool {
    matches!(
        kind,
        "alexsmobs:mimic_octopus"
            | "alexsmobs:giant_squid"
            | "minecraft:squid"
            | "minecraft:glow_squid"
    )
}

pub(super) fn direction(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    let length = distance(from, to).sqrt().max(0.001);
    std::array::from_fn(|i| (to[i] - from[i]) / length)
}

fn charge_close(from: [f64; 3], to: [f64; 3]) -> bool {
    (to[0] - from[0]).powi(2) + (to[2] - from[2]).powi(2) < 4.
}

fn slow_close_charge(motion: [f64; 3]) -> [f64; 3] {
    [motion[0] * 0.8, motion[1], motion[2] * 0.8]
}

fn drop_item(world: World<'_>, at: [f64; 3], item: &str, count: i32) -> bool {
    use fastnbt::Value;
    let stack: super::MobNbt = [
        ("id".into(), Value::String(item.into())),
        ("count".into(), Value::Int(count)),
    ]
    .into_iter()
    .collect();
    if let (Ok(s), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&stack)) {
        return s.spawn(world, at, [0., 0.04, 0.], &bytes).is_some();
    }
    false
}

// shortcut: the host has a single body, not a multipart animated whale head.
pub(super) fn mouth(e: Entity<'_>) -> Option<[f64; 3]> {
    let v = e.view()?;
    let baby = mobs::require().ok()?.age(e).is_some_and(|a| a < 0);
    let scale = if baby { 0.5 } else { 1. };
    let yaw = f64::from(v.body_yaw).to_radians();
    Some([
        v.position[0] - yaw.sin() * 4.5 * scale,
        v.position[1] + 2. * scale,
        v.position[2] + yaw.cos() * 4.5 * scale,
    ])
}

pub(super) fn receive_echo(e: Entity<'_>) {
    if let Ok(m) = mobs::require()
        && m.kind(e) == Some(KIND)
    {
        let mut s = State::load(m, e);
        s.received_echo = true;
        s.save(m, e);
    }
}

fn attack_target(world: World<'_>, e: Entity<'_>, id: i32) -> Option<([f64; 3], bool)> {
    let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
        return None;
    };
    es.with_entity(world, id, |target| {
        let v = target.view()?;
        if !valid_target(m, target) || distance(e.view()?.position, v.position) > 32. * 32. {
            return None;
        }
        Some((v.position, target.registry_id() == "minecraft:player"))
    })
    .flatten()
}

fn valid_target(m: mobs::Mobs, target: Entity<'_>) -> bool {
    !m.game_mode(target)
        .is_some_and(|mode| matches!(mode, 1 | 3))
        && !m.health(target).is_some_and(|(health, _)| health <= 0.)
}

// Dolphin carriers are ageable but do not implement Animal on the host.
fn breed(world: World<'_>, e: Entity<'_>, s: &mut State, m: mobs::Mobs, ai: mob_ai::MobAi) -> bool {
    let Some((id, at)) = nearest(world, e, 8., |other| {
        m.kind(other) == Some(KIND) && m.age(other) == Some(0) && State::load(m, other).love > 0
    })
    .filter(|_| s.love > 0 && m.age(e) == Some(0)) else {
        s.breed_ticks = 0;
        s.mate = None;
        return false;
    };
    if s.mate != Some(id) {
        s.mate = Some(id);
        s.breed_ticks = 0;
    }
    s.breed_ticks = s.breed_ticks.saturating_add(1);
    ai.look_at(e, at);
    ai.walk_to(e, at, 1.);
    if s.breed_ticks >= 60
        && let Some(v) = e.view()
        && distance(v.position, at) < 9.
        && let Ok(es) = entities::require()
        && let Some(child) = m.spawn(world, KIND, v.position)
    {
        let initialized = es
            .with_entity(world, child, |baby| {
                if !m.set_age(baby, -24000) {
                    baby.discard();
                    return false;
                }
                initialize(baby, m, s.albino);
                true
            })
            .unwrap_or(false);
        if initialized {
            m.set_age(e, 6000);
            s.love = 0;
            s.breed_ticks = 0;
            s.mate = None;
            es.with_entity(world, id, |mate| {
                let mut state = State::load(m, mate);
                m.set_age(mate, 6000);
                state.love = 0;
                state.breed_ticks = 0;
                state.mate = None;
                state.save(m, mate);
            });
        }
    }
    true
}

pub fn hurt_allowed(damage: &str) -> bool {
    // The vanilla dolphin carrier dries out on land; the whale can beach indefinitely.
    damage != "minecraft:dry_out"
}

fn breakable_ice_status(
    content: content::Content,
    tags: tags::Tags,
    cachalot_tag: bool,
    state: u32,
) -> Option<bool> {
    let generation = super::resource_generation();
    let key = (cachalot_tag, state);
    if generation != 0 {
        let guard = BREAKABLE_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if guard.0 == generation
            && let Some(&cached) = guard.1.get(&key)
        {
            return cached;
        }
    }
    let tag = if cachalot_tag {
        "alexsmobs:cachalot_whale_breakables"
    } else {
        "alexsmobs:orca_breakables"
    };
    let result = content.describe_state(state).and_then(|name| {
        let id = name.split('[').next()?;
        tags.contains("block", tag, id)
            .then(|| tags.contains("block", "minecraft:ice", id))
    });
    if generation != 0 && super::resource_generation() == generation {
        let mut guard = BREAKABLE_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if guard.0 != generation {
            guard.0 = generation;
            guard.1.clear();
        }
        if guard.1.len() >= 4096 {
            guard.1.clear();
        }
        guard.1.insert(key, result);
    }
    result
}

fn break_contact_blocks(world: World<'_>, whale: Entity<'_>, charging: bool) -> usize {
    let (Some(body), Ok(content), Ok(tags)) = (whale.body(), content::require(), tags::require())
    else {
        return 0;
    };
    let cachalot_tag = charging && super::config::cachalot_destruction();
    let minimum = body.min.map(|v| v.round() as i32);
    let maximum = body.max.map(|v| v.round() as i32);
    let candidates: Vec<(Pos, u32, bool)> = WHALE_BREAK_BUFS.with(|bufs| {
        let mut bufs = bufs.borrow_mut();
        let (positions, states) = &mut *bufs;
        positions.clear();
        for x in minimum[0]..=maximum[0] {
            for y in minimum[1] - 1..=(maximum[1] + 1).min(127) {
                for z in minimum[2]..=maximum[2] {
                    positions.push(Pos { x, y, z });
                }
            }
        }
        states.resize(positions.len(), content::UNLOADED_STATE);
        if !world.read(positions, states) {
            return Vec::new();
        }
        positions
            .iter()
            .copied()
            .zip(states.iter().copied())
            .filter_map(|(position, state)| {
                if state == content::UNLOADED_STATE {
                    return None;
                }
                let ice = breakable_ice_status(content, tags, cachalot_tag, state)?;
                Some((position, state, ice))
            })
            .collect()
    });
    let mut broken = 0;
    for (position, state, ice) in candidates {
        if world.fluid_id(position).as_deref() != Some("minecraft:empty")
            || world
                .collision_shape(position)
                .is_none_or(|shape| shape.is_empty())
            || world.break_block_as_entity(whale, position, state, true) != Some(true)
        {
            continue;
        }
        broken += 1;
        if ice
            && let (Some(air), Some(water)) = (
                content.state("minecraft:air"),
                content.state("minecraft:water"),
            )
        {
            super::replace_block(world, position, air, water);
        }
    }
    broken
}

pub(super) fn tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), e.view()) else {
        return;
    };
    let fresh = !super::has_cached_mob_state::<State>(e) && m.state(e).is_none();
    let mut s = State::load(m, e);
    if fresh {
        s.albino = random(100) == 0;
        if s.albino
            && let Ok(h) = mobs::require_health()
        {
            h.set_attribute(e, "minecraft:max_health", 230.);
            h.set_attribute(e, "minecraft:attack_damage", 45.);
            h.set(e, 230.);
            m.make_persistent(e);
        }
    }
    let p = pos(v.position);
    let wet = water(world, p);
    let baby = m.age(e).is_some_and(|age| age < 0);
    let eyes_wet = water(
        world,
        pos([
            v.position[0],
            v.position[1] + if baby { 1.7 } else { 3.4 },
            v.position[2],
        ]),
    );
    s.update_air(eyes_wet);
    // The dolphin carrier has its own air rules. Keep the whale's 4000-tick
    // counter in mod state and suppress carrier drowning via its air supply.
    e.set_air_supply(4000);
    if s.air <= -20 {
        s.air = 0;
        e.hurt("minecraft:drown", 2.);
    }
    if e.age().is_some_and(|age| age % 200 == 0) {
        m.heal(e, 2.);
    }
    if v.on_ground && !wet {
        s.beached = true;
    } else if eyes_wet && s.beached {
        s.beached = false;
        s.despawn_delay = 47999;
        if !s.rewarded
            && let Some((id, _)) = nearest(world, e, 50., |other| {
                other.registry_id() == "minecraft:player"
                    && m.game_mode(other) != Some(3)
                    && !m.health(other).is_some_and(|(h, _)| h <= 0.)
            })
            && ai
                .last_hurt_by(e)
                .is_none_or(|(attacker, _)| attacker != id)
            && let Ok(es) = entities::require()
        {
            s.reward_player = es.with_entity(world, id, |p| m.uuid(p)).flatten();
        }
    }
    if s.despawn_beach {
        s.despawn_delay = s.despawn_delay.saturating_sub(1);
        if s.despawn_delay == 0 {
            e.discard();
            return;
        }
    }
    s.love = s.love.saturating_sub(1);
    let attacker = ai.last_hurt_by(e);
    if attacker.is_some() && attacker != s.last_attacker {
        s.last_attacker = attacker;
        if let Some((id, _)) = attacker
            && attack_target(world, e, id).is_some()
        {
            if !baby {
                ai.set_target(world, e, Some(id));
            }
            if let Ok(es) = entities::require() {
                for other in es.entities_matching(
                    world,
                    v.position.map(|x| x - 32.),
                    v.position.map(|x| x + 32.),
                    e.id(),
                    entities::ENTITY_HANGING
                        | entities::ENTITY_PUSH_IGNORED
                        | entities::ENTITY_NON_LIVING
                        | entities::ENTITY_IS_PLAYER,
                ) {
                    es.with_entity(world, other, |ally| {
                        if m.kind(ally) == Some(KIND)
                            && m.age(ally).is_none_or(|age| age >= 0)
                            && ai.target(ally).is_none()
                        {
                            ai.set_target(world, ally, Some(id));
                        }
                    });
                }
            }
        }
    }
    if let Some(id) = ai.target(e)
        && attack_target(world, e, id).is_none()
    {
        ai.set_target(world, e, None);
    }
    s.sleeping = wet
        && !s.beached
        && s.reward_player.is_none()
        && ai.target(e).is_none()
        && world.day_time().is_some_and(|t| sleeping_time(t.ticks));
    if !s.sleeping
        && !s.beached
        && s.reward_player.is_none()
        && ai.target(e).is_none()
        && random(30) == 0
        && let Some((id, _)) = nearest(world, e, 32., |other| {
            prey(m.kind(other).unwrap_or_else(|| other.registry_id())) && valid_target(m, other)
        })
    {
        ai.set_target(world, e, Some(id));
    }
    s.track_target(ai.target(e));
    let reward = s.reward_player.and_then(|uuid| {
        let id = m.by_uuid(world, &uuid)?;
        entities::require()
            .ok()?
            .with_entity(world, id, |p| {
                (p.registry_id() == "minecraft:player" && m.game_mode(p) != Some(3))
                    .then(|| p.view().map(|v| v.position))
                    .flatten()
            })
            .flatten()
    });
    if reward.is_none() {
        s.reward_player = None;
    }
    s.cooldown = s.cooldown.saturating_sub(1);
    m.set_no_gravity(e, wet);
    let mut motion = v.motion;
    if wet {
        motion = motion.map(|x| x * 0.9);
    }
    if s.beached {
        ai.stop(e);
        motion[0] *= 0.5;
        motion[2] *= 0.5;
    } else if s.spout > 0 {
        ai.stop(e);
        s.spout -= 1;
        motion = [0.; 3];
    } else if wet && s.air < 140 {
        let top = surface(world, p);
        ai.walk_to(e, [top.x as f64, (top.y - 1) as f64, top.z as f64], 0.7);
        if eyes_wet {
            motion[1] += 0.05;
        }
    } else if s.sleeping {
        ai.stop(e);
        if eyes_wet && s.air < 200 {
            motion[1] += 0.06;
        } else if (surface(world, p).y as f64 - v.position[1]) < if baby { 7. } else { 12. } {
            motion[1] -= 0.06;
        }
    } else if wet && let Some(at) = reward {
        ai.look_at(e, at);
        ai.walk_to(e, at, 0.5);
        if distance(v.position, at) < 100.
            && drop_item(
                world,
                mouth(e).unwrap_or(v.position),
                "alexsmobs:ambergris",
                2 + random(2) as i32,
            )
        {
            s.rewarded = true;
            s.reward_player = None;
        }
    } else if let Some(id) = ai.target(e)
        && let Some((at, player)) = attack_target(world, e, id)
    {
        ai.look_at(e, at);
        let wait = !player
            && water(world, pos(at))
            && attacker.is_none_or(|(source, _)| source != id)
            && !s.received_echo;
        if wait {
            s.charge = 0;
            ai.stop(e);
            motion = motion.map(|v| v * 0.25);
            if s.echo_timer.is_multiple_of(10) {
                let from = mouth(e).unwrap_or(v.position);
                super::cachalot_echo::whale_echo(world, e, from, at);
                if s.echo_timer.is_multiple_of(40)
                    && let Ok(fx) = effects::require()
                {
                    fx.play_sound(
                        world,
                        from,
                        "alexsmobs:cachalot_whale_click",
                        effects::SOUND_NEUTRAL,
                        super::config::cachalot_volume(),
                        1.,
                    );
                    fx.emit_game_event(world, "minecraft:entity_action", from, Some(e.id()));
                }
            }
            s.echo_timer = s.echo_timer.wrapping_add(1);
        } else if s.cooldown == 0 {
            // shortcut: the registered body substitutes for the multipart head hitbox.
            s.charge = s.charge.saturating_add(1).min(10);
            if charge_close(v.position, at) {
                motion = slow_close_charge(motion);
                ai.stop(e);
            } else {
                if wet && water(world, pos(at)) {
                    let dir = direction(v.position, at);
                    motion = std::array::from_fn(|i| v.motion[i] * 0.8 + dir[i] * 0.5);
                }
                ai.walk_to(e, at, 1.);
            }
            if s.charge > 4 && distance(v.position, at) < 81. {
                ai.attack(world, e, id, if s.albino { 45. } else { 30. });
                s.cooldown = if player { 30 } else { 100 };
                s.charge = 0;
                if random(10) == 0 {
                    drop_item(
                        world,
                        mouth(e).unwrap_or(v.position),
                        "alexsmobs:cachalot_whale_tooth",
                        1,
                    );
                }
            }
        } else {
            s.charge = 0;
        }
    } else if wet && ai.target(e).is_none() {
        s.charge = 0;
        if s.love > 0 && breed(world, e, &mut s, m, ai) {
            s.swim_target = None;
        } else if baby
            && let Some((_, at)) = nearest(world, e, 32., |other| {
                m.kind(other) == Some(KIND) && m.age(other).is_none_or(|age| age >= 0)
            })
            && distance(v.position, at) >= 100.
        {
            s.swim_target = None;
            if e.age().is_some_and(|age| age % 10 == 0) || !ai.navigating(e) {
                ai.walk_to(e, at, 1.1);
            }
        } else {
            if s.swim_target
                .is_some_and(|at| distance(at, v.position) < 1.)
            {
                s.swim_target = None;
            }
            if s.swim_target.is_none() && random(10) == 0 {
                s.swim_target = swim_target(world, p);
            }
            if let Some(at) = s.swim_target {
                // shortcut: use the carrier's water navigation rather than Forge's
                // AnimalSwimMoveControllerSink.
                if !ai.navigating(e) && !ai.walk_to(e, at, 0.6) {
                    s.swim_target = None;
                }
            }
        }
    }
    if wet && !eyes_wet && s.air > 140 && s.spout == 0 {
        motion[1] -= 0.06;
    }
    if s.break_delay > 0 {
        s.break_delay -= 1;
    } else if m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true) {
        let charging = s.charge > 0 && ai.target(e).is_some();
        let broken = break_contact_blocks(world, e, charging);
        if broken > 0 {
            let friction = 0.6_f64.powi(broken as i32);
            motion[0] *= friction;
            motion[2] *= friction;
            s.break_delay = if charging { 2 } else { 20 };
        }
    }
    e.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
    super::marine_rigs::whale(world, e, s.albino, s.sleeping, s.beached, s.charge > 0);
    if let Ok(bytes) = serde_json::to_vec(&s) {
        m.set_state(e, &bytes);
    }
}

pub(super) fn water(world: World<'_>, p: Pos) -> bool {
    world.is_water(p)
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let mut up = check.position;
    if !water(world, up) {
        return false;
    }
    let surface_limit = world.sea_level().unwrap_or(63) + 15;
    let build_limit =
        super::dimension_environment(world).map_or(surface_limit, |dimension| dimension.max_y);
    let limit = surface_limit.min(build_limit);
    while up.y < limit && water(world, up) {
        up.y += 1;
    }
    up.y < limit && world.can_see_sky(up)
}

fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(e, "alexsmobs:entities/cachalot_whale");
    }
}

pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(_), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(item) = click
        .stack
        .read()
        .as_deref()
        .and_then(super::pack2_items::item)
    else {
        return UseResult::Pass;
    };
    // EntityCachalotWhale inherits Animal's wheat food predicate.
    if item == "minecraft:wheat" {
        let mut s = State::load(m, mob);
        match m.age(mob) {
            Some(age) if age < 0 => {
                if !m.set_age(mob, age + (-age / 20 / 10) * 20) {
                    return UseResult::Fail;
                }
            }
            Some(0) if s.love == 0 => s.love = 600,
            _ => return UseResult::Fail,
        }
        s.save(m, mob);
        if !click.creative {
            click.stack.shrink(1);
        }
        UseResult::Success
    } else if matches!(item.as_str(), "minecraft:cod" | "minecraft:salmon") {
        UseResult::Fail
    } else {
        UseResult::Pass
    }
}

fn initialize(child: Entity<'_>, m: mobs::Mobs, albino: bool) {
    let s = State {
        albino,
        ..Default::default()
    };
    if s.albino
        && let Ok(h) = mobs::require_health()
    {
        h.set_attribute(child, "minecraft:max_health", 230.);
        h.set_attribute(child, "minecraft:attack_damage", 45.);
        h.set(child, 230.);
        m.make_persistent(child);
    }
    s.save(m, child);
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    super::cachalot_echo::require()?;
    saved_data::require()?;
    content::require()?.require_extension(WorldExtension::Weather)?;
    content::require()?.require_extension(WorldExtension::FaceSturdy)?;
    content::require()?.require_extension(WorldExtension::CollisionShape)?;
    content::require()?.require_extension(WorldExtension::EntityBlockBreak)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    content::require()?.require_extension(WorldExtension::Surface)?;
    content::require()?.require_extension(WorldExtension::Survival)?;
    mobs::require_health()?.require_attributes()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    super::cachalot_echo::register(reg)?;
    let missing = |_| RegistrationError::InvalidDefinition;
    let key = saved_data::require()
        .map_err(missing)?
        .register(reg, "cachalot_beached_spawn")?;
    BEACH_KEY
        .set(key)
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:dolphin",
            attributes: &[
                ("minecraft:max_health", 160.),
                ("minecraft:knockback_resistance", 1.),
                ("minecraft:follow_range", 32.),
                ("minecraft:movement_speed", 1.2_f32 as f64),
                ("minecraft:attack_damage", 30.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [9., 4., 3.4], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterCreature,
            weight: 2,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, KIND, super::hurt_veto)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:cachalot_whale_idle",
        "alexsmobs:cachalot_whale_hurt",
        "alexsmobs:cachalot_whale_hurt",
        "",
    )?;
    Ok(())
}

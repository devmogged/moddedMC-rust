//! Guster behaviour from Alex's Mobs 1.22.9.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{
        self, Mob, MobsExtension, ProjectileStep, Spawn, SpawnCategory, SpawnCheck, SpawnLocation,
    },
    tags,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const KIND: &str = "alexsmobs:guster";
pub const MELEE: u64 = 63051;
pub const WANDER: u64 = 63052;
const WIDTH: f64 = 1.42_f32 as f64;
const RED: &str = "#alexsmobs:spawns_red_gusters";
const SOUL: &str = "#alexsmobs:spawns_soul_gusters";

#[derive(Serialize, Deserialize)]
struct State {
    variant: u8,
    initialized: bool,
    lifted: Option<[u8; 16]>,
    lifting: i32,
    max_lift: i32,
    shooting: u32,
    destination: Option<[f64; 3]>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            variant: 0,
            initialized: false,
            lifted: None,
            lifting: 0,
            max_lift: 40,
            shooting: 0,
            destination: None,
        }
    }
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        mobs::require().is_ok_and(|m| serde_json::to_vec(self).is_ok_and(|b| m.set_state(mob, &b)))
    }
    fn lift(&mut self, uuid: [u8; 16]) {
        self.lifted = Some(uuid);
        self.max_lift = 30 + random(30) as i32;
    }
    fn advance_lift(&mut self) {
        if self.lifting > self.max_lift {
            self.lifted = None;
            self.lifting = -20;
            self.max_lift = 30 + random(30) as i32;
        }
    }
    fn shot_due(&mut self) -> bool {
        if self.shooting == 0 {
            self.shooting = 40 + random(40) as u32;
            true
        } else {
            self.shooting -= 1;
            false
        }
    }
}

fn pos([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}
fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn variant(world: World<'_>, at: Pos) -> u8 {
    if world.in_biome(at, SOUL) == Some(true) {
        2
    } else if world.in_biome(at, RED) == Some(true) {
        1
    } else {
        0
    }
}
fn loot_table(variant: u8) -> &'static str {
    match variant {
        1 => "alexsmobs:entities/guster_red",
        2 => "alexsmobs:entities/guster_soul",
        _ => "alexsmobs:entities/guster",
    }
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, loot_table(State::load(mob).variant));
    }
}
fn spawned(world: World<'_>, mob: Entity<'_>, _: u8, _: u64, _: bool) -> bool {
    let Some(view) = mob.view() else { return false };
    let s = State {
        variant: variant(world, pos(view.position)),
        initialized: true,
        ..Default::default()
    };
    mob.set_step_height(1.);
    s.save(mob)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let p = check.position;
    let mut state = [0];
    world.read(&[Pos { y: p.y - 1, ..p }], &mut state)
        && c.describe_state(state[0]).is_some_and(|s| {
            t.contains("block", "minecraft:sand", s.split('[').next().unwrap_or(&s))
        })
        && (!super::config::limit_guster_spawns_to_weather()
            || world
                .weather_state()
                .is_some_and(|w| w.raining || w.thundering)
            || variant(world, p) == 2)
}
pub fn hurt_allowed(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    if matches!(
        damage,
        "minecraft:fall"
            | "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
    ) {
        return false;
    }
    if let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require())
        && ai.damage_source().is_some_and(|(_, direct)| {
            es.with_entity(world, direct, |e| e.is_projectile() == Some(true))
                .unwrap_or(false)
        })
    {
        mob.set_incoming_damage((amount + 1.) / 3.);
    }
    true
}

fn lift_motion(at: [f64; 3], other: [f64; 3], time: i32, item: bool, resistance: f64) -> [f64; 3] {
    let resist = (1. - resistance).clamp(0., 1.);
    let radius = if item {
        0.2 + time as f64 * 0.025
    } else {
        1. + time as f64 * 0.05
    };
    let angle = time as f64 * -0.25;
    [
        (at[0] + radius * (std::f64::consts::PI + angle).sin() - other[0]) * resist,
        0.1 * resist,
        (at[2] + radius * angle.cos() - other[2]) * resist,
    ]
}

fn current_lift(world: World<'_>, s: &State) -> Option<i32> {
    mobs::require().ok()?.by_uuid(world, &s.lifted?)
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    if !s.initialized {
        s.variant = variant(world, pos(v.position));
        s.initialized = true;
        mob.set_step_height(1.);
    }
    let age = mob.age().unwrap_or(0);
    if age == 1
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native_goal_kind::REVENGE, 1, 1., "");
        g.add(
            mob,
            native_goal_kind::ACTIVE_TARGET,
            2,
            1.,
            "minecraft:player",
        );
        g.add(
            mob,
            native_goal_kind::ACTIVE_TARGET,
            3,
            1.,
            "minecraft:villager",
        );
        g.add(
            mob,
            native_goal_kind::ACTIVE_TARGET,
            3,
            1.,
            "minecraft:wandering_trader",
        );
        g.add(
            mob,
            native_goal_kind::LOOK_AT_ENTITY,
            2,
            8.,
            "minecraft:player",
        );
        g.add(mob, native_goal_kind::LOOK_AROUND, 2, 1., "");
    }
    let target = ai.target(mob);
    let mut lifted = current_lift(world, &s);
    if lifted.is_none() {
        s.lifted = None;
        if age % 15 == 0
            && let Some(body) = mob.body()
        {
            let closest = es
                .entities_matching(
                    world,
                    body.min.map(|x| x - 0.8),
                    body.max.map(|x| x + 0.8),
                    mob.id(),
                    0,
                )
                .into_iter()
                .filter_map(|id| {
                    es.with_entity(world, id, |e| {
                        let ev = e.view()?;
                        if ev.kind & abi::ENTITY_ITEM != 0 && ev.on_ground {
                            Some((id, dist2(v.position, ev.position), m.uuid(e)?))
                        } else {
                            None
                        }
                    })
                    .flatten()
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((id, _, uuid)) = closest {
                s.lift(uuid);
                lifted = Some(id);
            }
        }
        // shortcut: overlap polling substitutes for the Java doPush callback.
        if lifted.is_none()
            && s.lifting >= 0
            && let Some(body) = mob.body()
        {
            for id in es.entities_matching(
                world,
                body.min,
                body.max,
                mob.id(),
                entities::ENTITY_PUSH_IGNORED,
            ) {
                let uuid = es
                    .with_entity(world, id, |e| {
                        (m.kind(e) != Some(KIND)
                            && e.view().is_some_and(|v| v.kind & abi::ENTITY_LIVING != 0))
                        .then(|| m.uuid(e))
                        .flatten()
                    })
                    .flatten();
                if let Some(uuid) = uuid {
                    s.lift(uuid);
                    lifted = Some(id);
                    break;
                }
            }
        }
    }
    if let Some(id) = lifted.filter(|_| s.lifting >= 0) {
        s.lifting += 1;
        es.with_entity(world, id, |e| {
            if let Some(ev) = e.view() {
                let item = ev.kind & abi::ENTITY_ITEM != 0;
                let resist = if item {
                    0.
                } else {
                    e.attribute_value("minecraft:knockback_resistance")
                        .unwrap_or(0.)
                };
                e.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion: lift_motion(v.position, ev.position, s.lifting, item, resist),
                    ..Default::default()
                });
            }
        });
        s.advance_lift();
    } else if s.lifting < 0 {
        s.lifting += 1;
    } else if let Some(id) = target {
        let uuid = es
            .with_entity(world, id, |e| {
                (m.kind(e) != Some(KIND)
                    && e.view()
                        .is_some_and(|ev| dist2(v.position, ev.position) < (WIDTH + 1.).powi(2)))
                .then(|| m.uuid(e))
                .flatten()
            })
            .flatten();
        if let Some(uuid) = uuid {
            s.lift(uuid);
        }
    }
    if s.shot_due()
        && let Some(id) = target.filter(|id| Some(*id) != lifted)
    {
        fire(world, mob, id, s.variant);
    }
    if !v.on_ground && v.motion[1] < 0. {
        let mut motion = v.motion;
        motion[1] *= 0.6;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if age % 20 == 0
        && (mob.water_contact().is_some_and(|(water, _, _)| water)
            || (world.weather_state().is_some_and(|w| w.raining)
                && world.can_see_sky(pos(v.position))
                && world.in_biome(pos(v.position), "minecraft:desert|#minecraft:is_badlands")
                    != Some(true)))
    {
        mob.hurt("minecraft:drown", 1.);
    }
    if let Ok(fx) = effects::require() {
        // shortcut: vanilla particles stand in for the custom spinning sand particles.
        fx.particles(
            world,
            "minecraft:cloud",
            v.position,
            [WIDTH * 0.95, 0.1, WIDTH * 0.95],
            0.,
            4,
        );
        if age % 80 == 0 {
            fx.play_sound(world, v.position, "alexsmobs:guster_idle", 5, 1., 1.);
        }
    }
    s.save(mob);
}

pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | WANDER)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == WANDER {
            s.destination = None;
            s.save(mob);
        }
        return false;
    }
    let target = ai.target(mob);
    if key == MELEE {
        if phase == goal_phase::TICK
            && let Some(id) = target
        {
            if current_lift(world, &s) == Some(id) {
                ai.stop(mob);
            } else if let Some(at) = es
                .with_entity(world, id, |e| e.view().map(|v| v.position))
                .flatten()
            {
                ai.walk_to(mob, at, 1.25);
            }
        }
        return target.is_some();
    }
    if key != WANDER || target.is_some() {
        return false;
    }
    match phase {
        goal_phase::CAN_START => {
            if random(60) != 0 {
                return false;
            }
            s.destination = (0..10).find_map(|_| {
                let p = pos([
                    v.position[0] + random(21) as f64 - 10.,
                    v.position[1] + random(15) as f64 - 7.,
                    v.position[2] + random(21) as f64 - 10.,
                ]);
                (world.block_solid(Pos { y: p.y - 1, ..p }) == Some(true)
                    && world.block_solid(p) == Some(false)
                    && world.block_solid(Pos { y: p.y + 1, ..p }) == Some(false))
                .then_some([p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5])
            });
            s.save(mob) && s.destination.is_some()
        }
        goal_phase::START => s.destination.is_some_and(|p| ai.walk_to(mob, p, 1.)),
        goal_phase::CONTINUE => ai.navigating(mob),
        _ => true,
    }
}

struct Shot {
    id: i32,
    uuid: [u8; 16],
    shooter: [u8; 16],
    velocity: [f64; 3],
    variant: u8,
    left_owner: bool,
}
static SHOTS: LazyLock<Mutex<HashMap<usize, Vec<Shot>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
fn unit() -> f64 {
    (random(1 << 24) as f64 + 1.) / ((1 << 24) as f64 + 1.)
}
fn gaussian() -> f64 {
    (-2. * unit().ln()).sqrt() * (std::f64::consts::TAU * unit()).cos()
}
fn aim(from: [f64; 3], center: [f64; 3], target: [f64; 3]) -> [f64; 3] {
    let dx = target[0] - center[0];
    let dz = target[2] - center[2];
    let delta = [dx, target[1] - from[1] + dx.hypot(dz) * 0.35, dz];
    let length = delta.iter().map(|x| x * x).sum::<f64>().sqrt();
    if length > 0. {
        delta.map(|x| x / length)
    } else {
        [0.; 3]
    }
}
fn fire(world: World<'_>, mob: Entity<'_>, target: i32, variant: u8) {
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    let Some(shooter) = m.uuid(mob) else { return };
    let Some(at) = es
        .with_entity(world, target, |e| {
            let mut p = e.view()?.position;
            p[1] += e.body().map_or(1.8, |b| b.max[1] - b.min[1]) / 3.;
            Some(p)
        })
        .flatten()
    else {
        return;
    };
    let yaw = (v.body_yaw as f64).to_radians();
    let offset = (WIDTH + 1.) * 0.35;
    let from = [
        v.position[0] - offset * yaw.sin(),
        v.position[1] + 1. + f64::from(0.2_f32),
        v.position[2] + offset * yaw.cos(),
    ];
    let velocity = aim(from, v.position, at).map(|x| x + gaussian() * f64::from(0.0075_f32) * 10.);
    if !spawn_shot(world, mob, shooter, from, velocity, variant) {
        return;
    }
    if let Ok(fx) = effects::require() {
        fx.emit_game_event(
            world,
            "minecraft:projectile_shoot",
            v.position,
            Some(mob.id()),
        );
        fx.play_sound(
            world,
            v.position,
            "minecraft:block.sand.break",
            5,
            1.,
            (1. + (unit() - unit()) * 0.2) as f32,
        );
    }
}
pub(super) fn spawn_shot(
    world: World<'_>,
    owner: Entity<'_>,
    shooter: [u8; 16],
    from: [f64; 3],
    velocity: [f64; 3],
    variant: u8,
) -> bool {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return false;
    };
    // shortcut: custom projectile geometry, presentation and saved state need
    // native actor support; the controlled projectile uses a snowball carrier.
    let Some(id) =
        m.spawn_controlled_projectile(world, "minecraft:snowball", owner.id(), from, velocity)
    else {
        return false;
    };
    let Some(uuid) = es.with_entity(world, id, |e| m.uuid(e)).flatten() else {
        return false;
    };
    SHOTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(world.id())
        .or_default()
        .push(Shot {
            id,
            uuid,
            shooter,
            velocity,
            variant,
            left_owner: false,
        });
    true
}
fn drag(v: [f64; 3]) -> [f64; 3] {
    let mut v = v.map(|x| x * f64::from(0.99_f32));
    // EntitySandShot applies gravity twice for a normal shot. The carrier's
    // native gravity is disabled by the controlled projectile host.
    v[1] -= f64::from(0.03_f32);
    v[1] -= f64::from(0.03_f32);
    v
}

fn shot_bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let half = f64::from(0.95_f32) / 2.;
    (
        [at[0] - half, at[1], at[2] - half],
        [at[0] + half, at[1] + f64::from(0.65_f32), at[2] + half],
    )
}

fn shot_blocks(at: [f64; 3]) -> Vec<Pos> {
    let (min, max) = shot_bounds(at);
    let (min, max) = (pos(min), pos(max.map(|x| x - 1e-7)));
    let mut blocks = Vec::new();
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                blocks.push(Pos { x, y, z });
            }
        }
    }
    blocks
}

fn air(id: &str) -> bool {
    matches!(
        id,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

fn shot_can_continue(world: World<'_>, at: [f64; 3]) -> bool {
    let Ok(content) = content::require() else {
        return false;
    };
    let blocks = shot_blocks(at);
    let mut states = vec![0; blocks.len()];
    if !world.read(&blocks, &mut states) {
        return false;
    }
    let mut has_air = false;
    for (block, state) in blocks.into_iter().zip(states) {
        let Some(name) = content.describe_state(state) else {
            return false;
        };
        has_air |= air(name.split('[').next().unwrap_or(&name));
        // The full source box, rather than just the carrier's center, can
        // enter water (including waterlogged blocks and bubble columns).
        if world
            .fluid_id(block)
            .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
        {
            return false;
        }
    }
    has_air
}

fn shot_color(variant: u8, index: usize) -> [u8; 3] {
    let colors = match variant {
        1 => [0xd57136_u32, 0xc66127, 0xbc5a21, 0xb2541b],
        2 => [0x534238, 0x4e3d33, 0x3d2e25, 0x49372c],
        _ => [0xf3c389, 0xefb578, 0xf8d49a, 0xffe6ad],
    };
    let [_, r, g, b] = colors[index].to_be_bytes();
    [r, g, b]
}

fn shot_particles(world: World<'_>, at: [f64; 3], shot: &Shot) {
    if let Ok(fx) = effects::require() {
        // shortcut: colored vanilla dust approximates the custom client
        // sand sprites and their gravity/lifetime.
        let mut i = 0;
        while i < 3 + random(6) {
            let d = 0.1 + 0.3 * i as f64;
            let origin = at.map(|x| x + 0.25 * (unit() - 0.5));
            let [x, y, z] = shot.velocity;
            fx.particles_with_options(
                world,
                "minecraft:dust",
                origin,
                [x * d, y, z * d],
                1.,
                0,
                effects::ParticleOption::Dust {
                    rgb: shot_color(shot.variant, random(4) as usize),
                    scale: (0.6 + unit() * 1.4) as f32,
                },
                None,
            );
            i += 1;
        }
    }
}

fn root_vehicle(world: World<'_>, mut id: i32) -> i32 {
    let Ok(es) = entities::require() else {
        return id;
    };
    while let Some(parent) = es.with_entity(world, id, |e| e.vehicle()).flatten() {
        if parent == id {
            break;
        }
        id = parent;
    }
    id
}

fn shot_hit_policy(owner_kind: u8) -> (bool, bool) {
    (
        owner_kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) != 0,
        owner_kind & abi::ENTITY_PLAYER != 0,
    )
}
pub(super) fn tick_shots(world: World<'_>) {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return;
    };
    let mut shots = SHOTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&world.id())
        .unwrap_or_default();
    shots.retain_mut(|shot| {
        es.with_entity(world, shot.id, |actor| {
            if m.uuid(actor) != Some(shot.uuid) {
                return false;
            }
            let Some(v) = actor.view() else { return false };
            let shooter = m.by_uuid(world, &shot.shooter);
            let mut protected = Vec::new();
            if !shot.left_owner {
                if let Some(owner) = shooter {
                    let root = root_vehicle(world, owner);
                    let (min, max) = shot_bounds(v.position);
                    let min = std::array::from_fn(|i| min[i] + shot.velocity[i].min(0.) - 1.);
                    let max = std::array::from_fn(|i| max[i] + shot.velocity[i].max(0.) + 1.);
                    protected = es
                        .entities_matching(world, min, max, actor.id(), 0)
                        .into_iter()
                        .filter(|id| root_vehicle(world, *id) == root)
                        .collect();
                }
                shot.left_owner = protected.is_empty();
            }
            shot_particles(world, v.position, shot);
            let can_continue = shot_can_continue(world, v.position);
            let step = m.step_controlled_projectile_hit(actor, shot.velocity, |e| {
                !protected.contains(&e.id())
                    && e.flags() & entities::ENTITY_ALIVE != 0
                    && m.game_mode(e) != Some(3)
            });
            match step {
                Some((ProjectileStep::Miss(_), _)) => {}
                Some((ProjectileStep::Entity(at), Some((id, multiplier)))) => {
                    if let Some(shooter) = shooter {
                        es.with_entity(world, shooter, |source| {
                            es.with_entity(world, id, |target| {
                                let (damage, blindness) =
                                    shot_hit_policy(source.view().map_or(0, |v| v.kind));
                                if damage {
                                    m.hurt_from(
                                        target,
                                        actor,
                                        source,
                                        "minecraft:mob_projectile",
                                        2.5 * multiplier,
                                    );
                                }
                                if blindness {
                                    target.add_effect("minecraft:blindness", 100, 0, true, false);
                                }
                            });
                        });
                    }
                    // The Java shot survives entity hits. Advance to the end of the segment.
                    let end = std::array::from_fn(|i| v.position[i] + shot.velocity[i]);
                    if dist2(at, end) > 0. {
                        actor.set_position(end);
                    }
                }
                _ => {
                    actor.discard();
                    return false;
                }
            }
            // The release has no age cutoff: block contact, a fully occupied
            // box or water terminates the shot, even after an entity impact.
            if !can_continue {
                actor.discard();
                return false;
            }
            shot.velocity = drag(shot.velocity);
            true
        })
        .unwrap_or(false)
    });
    if !shots.is_empty() {
        SHOTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(world.id())
            .or_default()
            .extend(shots);
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(content::WorldExtension::WeatherState)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectiles)?;
    mobs::require()?.require_extension(MobsExtension::ControlledProjectileHit)?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    effects::require()?.require_particle_options()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:husk",
            attributes: &[
                ("minecraft:max_health", 16.),
                ("minecraft:follow_range", 32.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:movement_speed", 0.2),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [WIDTH as f32, 2.35, 1.],
        false,
        "",
    )?;
    m.add_spawn(reg, &Spawn { kind: KIND, biomes: "minecraft:desert|#minecraft:is_badlands|terralith:ancient_sands|terralith:desert_canyon|terralith:desert_spires|terralith:ashen_savanna|terralith:cave/desert_caves", category: SpawnCategory::Monster, weight:35,min_count:1,max_count:2,location:SpawnLocation::OnGround,carrier_rules:false }, super::spawn_rule)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(MELEE, 0), (WANDER, 1)] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::MOVE,
            },
        )?;
    }
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:guster_hurt",
        "alexsmobs:guster_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lift_respects_knockback_and_item_radius() {
        let living = lift_motion([0.; 3], [0.; 3], 20, false, 0.);
        let item = lift_motion([0.; 3], [0.; 3], 20, true, 0.);
        assert!((living[0].hypot(living[2]) - 2.).abs() < 1e-9);
        assert!((item[0].hypot(item[2]) - 0.7).abs() < 1e-9);
        assert_eq!(lift_motion([0.; 3], [1.; 3], 20, false, 1.), [0.; 3]);
        assert_eq!(lift_motion([0.; 3], [0.; 3], 20, false, 0.5)[1], 0.05);
    }
    #[test]
    fn release_and_shot_timers_match_source() {
        let mut s = State {
            lifted: Some([1; 16]),
            lifting: 30,
            max_lift: 30,
            ..Default::default()
        };
        s.advance_lift();
        assert!(s.lifted.is_some());
        s.lifting += 1;
        s.advance_lift();
        assert_eq!(s.lifting, -20);
        assert!(s.lifted.is_none());
        assert!((30..60).contains(&s.max_lift));
        assert!(s.shot_due());
        let ticks = s.shooting;
        assert!((40..80).contains(&ticks));
        for _ in 0..ticks {
            assert!(!s.shot_due());
        }
        assert!(s.shot_due());
    }
    #[test]
    fn projectile_arc_and_loot_variants() {
        let a = aim([0., 1.2, 0.], [0.; 3], [10., 1.2, 0.]);
        assert!((a[1] / a[0] - 0.35).abs() < 1e-9);
        let next = drag([1., 0., 0.]);
        assert!((next[0] - 0.99).abs() < 1e-7);
        assert!((next[1] + 0.06).abs() < 1e-7);
        assert_eq!(loot_table(2), "alexsmobs:entities/guster_soul");
        assert_eq!(loot_table(1), "alexsmobs:entities/guster_red");
    }
    #[test]
    fn sand_shot_box_and_owner_effects() {
        assert_eq!(shot_blocks([0.5, 0., 0.5]).len(), 1);
        assert_eq!(shot_blocks([0., 0.75, 0.]).len(), 8);
        assert!(air("minecraft:cave_air"));
        assert!(!air("minecraft:water"));
        assert_eq!(shot_hit_policy(abi::ENTITY_LIVING), (true, false));
        assert_eq!(shot_hit_policy(abi::ENTITY_PLAYER), (true, true));
        assert_eq!(shot_hit_policy(abi::ENTITY_ITEM), (false, false));
    }
    #[test]
    fn sand_shot_color_matches_source_variants() {
        assert_eq!(shot_color(0, 0), [0xf3, 0xc3, 0x89]);
        assert_eq!(shot_color(1, 3), [0xb2, 0x54, 0x1b]);
        assert_eq!(shot_color(2, 2), [0x3d, 0x2e, 0x25]);
    }
}

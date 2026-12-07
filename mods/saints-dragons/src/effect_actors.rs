//! Saved nonliving combat effects. The host owns chunk load/unload and entity NBT.
use crate::{EFFECTS, ENTITIES, MOBS, pillars};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityBody},
    mobs::ProjectileStep,
    native_entity::{self, ActorKind, Actors, Event, Phase, Spawn},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    hash::{BuildHasher, Hasher, RandomState},
    sync::{LazyLock, Mutex, OnceLock},
};

pub(crate) mod charged;
pub(crate) mod ground_chunk;
pub(crate) mod skyfall;

static ACTORS: OnceLock<Actors> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();

#[derive(Serialize, Deserialize)]
pub(crate) enum Effect {
    Fissure(Fissure),
    Pillar(pillars::Pillar),
    Fireball(Fireball),
    Charged(charged::Charged),
    IgnivorusFlame(IgnivorusFlame),
    Skyfall(skyfall::Nova),
    SkyfallRing(skyfall::Ring),
    GroundChunk(ground_chunk::GroundChunk),
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ACTORS.set(native_entity::require()?);
    ground_chunk::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actors = ACTORS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KIND.set(actors.register(reg, event)?);
    Ok(())
}

fn uuid() -> [u8; 16] {
    let mut bytes = [0; 16];
    for chunk in bytes.as_chunks_mut::<8>().0 {
        chunk.copy_from_slice(&RandomState::new().build_hasher().finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes
}

pub(crate) fn spawn(world: World<'_>, at: [f64; 3], width: f32, height: f32, effect: Effect) {
    spawn_with_uuid(world, uuid(), at, width, height, effect);
}

fn spawn_with_uuid(
    world: World<'_>,
    id: [u8; 16],
    at: [f64; 3],
    width: f32,
    height: f32,
    effect: Effect,
) -> bool {
    if let (Some(actors), Some(kind), Ok(data)) =
        (ACTORS.get(), KIND.get(), serde_json::to_vec(&effect))
    {
        return actors.spawn(
            &world,
            *kind,
            &Spawn {
                uuid: id,
                position: at,
                width,
                height,
                physics: matches!(&effect, Effect::Fireball(_)),
                data: &data,
            },
        );
    }
    false
}

fn event(event: Event<'_>) -> bool {
    let Some(mut effect) = event
        .actor
        .data()
        .and_then(|bytes| serde_json::from_slice::<Effect>(&bytes).ok())
    else {
        return false;
    };
    match &mut effect {
        Effect::Fissure(fissure) => {
            if event.phase == Phase::Tick && !fissure.tick(&event) {
                event.actor.entity.discard();
                return false;
            }
        }
        Effect::Pillar(pillar) => {
            if !pillar.event(&event) {
                return false;
            }
        }
        Effect::Fireball(shot) => {
            if !shot.event(&event) {
                return false;
            }
        }
        Effect::Charged(shot) => {
            if !shot.event(&event) {
                return false;
            }
        }
        Effect::IgnivorusFlame(flame) => {
            if event.phase == Phase::Tick && !flame.tick(&event) {
                event.actor.entity.discard();
                return false;
            }
        }
        Effect::Skyfall(nova) => {
            if !nova.event(&event) {
                return false;
            }
        }
        Effect::SkyfallRing(ring) => {
            if !ring.event(&event) {
                return false;
            }
        }
        Effect::GroundChunk(chunk) => {
            if !chunk.event(&event) {
                return false;
            }
        }
    }
    if (event.phase == Phase::Tick
        || (event.phase == Phase::Loaded
            && matches!(effect, Effect::Pillar(_) | Effect::GroundChunk(_))))
        && let Ok(data) = serde_json::to_vec(&effect)
    {
        event.actor.set_data(&data);
    }
    false
}

/// Legacy flames remain loadable but no longer spawn from the breath ability
/// in 0.9.88. They never damage entities; only the swept breath stream does.
#[derive(Serialize, Deserialize)]
pub(crate) struct IgnivorusFlame {
    origin: Option<[f64; 3]>,
    motion: [f64; 3],
    age: u32,
    lifetime: u32,
    hit_block: bool,
}

impl IgnivorusFlame {
    fn impact_radius(origin: [f64; 3], impact: [f64; 3]) -> f64 {
        let distance = crate::flight::length_squared(crate::flight::offset(impact, origin)).sqrt();
        (1.2 + distance * 0.16).clamp(1.2, 3.2)
    }

    fn tick(&mut self, event: &Event<'_>) -> bool {
        self.age += 1;
        if self.age >= self.lifetime {
            return false;
        }
        let (Some(mobs), Some(view)) = (MOBS.get(), event.actor.entity.view()) else {
            return false;
        };
        let origin = *self.origin.get_or_insert(view.position);
        if !self.hit_block {
            match mobs.step_effect_projectile(event.actor.entity, self.motion, 0.0, true, |_| false)
            {
                Some(ProjectileStep::Block(at)) => {
                    crate::abilities::terrain::legacy_flame_impact(
                        event.world,
                        at,
                        Self::impact_radius(origin, at),
                    );
                    self.hit_block = true;
                    self.motion = [0.0; 3];
                }
                Some(ProjectileStep::Miss(_)) => {}
                _ => return false,
            }
        }
        self.motion = self.motion.map(|v| v * 0.995);
        true
    }
}

#[test]
fn legacy_flame_radius_grows_with_travel_and_caps_at_three_point_two() {
    assert_eq!(IgnivorusFlame::impact_radius([0.0; 3], [0.0; 3]), 1.2);
    assert_eq!(
        IgnivorusFlame::impact_radius([0.0; 3], [3.0, 4.0, 0.0]),
        2.0
    );
    assert_eq!(
        IgnivorusFlame::impact_radius([0.0; 3], [20.0, 0.0, 0.0]),
        3.2
    );
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Fireball {
    owner: [u8; 16],
    motion: [f64; 3],
    age: u16,
    #[serde(default = "Fireball::default_damage")]
    damage: f32,
}

static FIREBALL_DISPLAYS: LazyLock<Mutex<HashMap<[u8; 16], i32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn fireball_trail_sample(
    position: [f64; 3],
    motion: [f64; 3],
    index: usize,
    random: [f64; 4],
) -> (&'static str, [f64; 3], [f64; 3]) {
    let along = (index as f64 + random[0]) / 7.0;
    let offset: [f64; 3] = std::array::from_fn(|i| (random[i + 1] - 0.5) * 1.2);
    let mut at = std::array::from_fn(|i| position[i] - motion[i] * along + offset[i]);
    at[1] += 0.49;
    let mut velocity = std::array::from_fn(|i| motion[i] * 0.12 + offset[i] * 0.10);
    velocity[1] += 0.025;
    // Fallback particles allow asset-free packs to show the same trail geometry.
    let particle = match index {
        0 => "minecraft:flame",
        1 => "minecraft:crit",
        5 => "minecraft:enchanted_hit",
        6 => "minecraft:smoke",
        _ => "minecraft:small_flame",
    };
    (particle, at, velocity)
}

fn fireball_sound_position(impact: [f64; 3]) -> [f64; 3] {
    impact.map(|coordinate| coordinate.floor() + 0.5)
}

pub fn fireball(world: World<'_>, mob: Entity<'_>, at: [f64; 3], motion: [f64; 3]) {
    let Some(owner) = MOBS.get().and_then(|m| m.uuid(mob)) else {
        return;
    };
    spawn(
        world,
        at,
        0.98,
        0.98,
        Effect::Fireball(Fireball {
            owner,
            motion,
            age: 0,
            damage: Fireball::default_damage(),
        }),
    );
}

impl Fireball {
    fn default_damage() -> f32 {
        crate::dragon_config::damage("cindervane", "magma_volley", 20.0)
    }

    fn after_move(&mut self, motion: [f64; 3], on_ground: bool) -> bool {
        self.motion = motion.map(|v| v * 0.98);
        self.age > 200 || on_ground
    }

    fn eligible(&self, world: World<'_>, target: Entity<'_>, owner: Option<i32>) -> bool {
        let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
            return false;
        };
        if !target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
            || target.flags() & ENTITY_ALIVE == 0
            || mobs.uuid(target) == Some(self.owner)
        {
            return false;
        }
        owner.is_none_or(|id| {
            entities
                .with_entity(world, id, |mob| {
                    !crate::abilities::impact_ally(world, mob, target)
                })
                .unwrap_or(true)
        })
    }

    fn event(&mut self, event: &Event<'_>) -> bool {
        let mut display = FIREBALL_DISPLAYS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&event.actor.uuid);
        if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
            if let Some(id) = display {
                crate::vfx::remove(event.world, id);
            }
            return false;
        }
        if event.phase == Phase::Used {
            if let Some(id) = display {
                FIREBALL_DISPLAYS
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(event.actor.uuid, id);
            }
            return false;
        }
        let world = event.world;
        let Some(mobs) = MOBS.get() else { return false };
        let Some(view) = event.actor.entity.view() else {
            return false;
        };
        let mut position = view.position;
        if event.phase == Phase::Tick {
            self.age += 1;
            self.motion[1] -= 0.04;
            let owner = mobs.by_uuid(world, &self.owner);
            let step =
                mobs.step_effect_projectile(event.actor.entity, self.motion, 0.3, true, |target| {
                    self.eligible(world, target, owner)
                });
            let impact = match step {
                Some(ProjectileStep::Miss(_)) => {
                    // The point sweep detects direct hits; vanilla also moves the
                    // entire 0.98-block body and explodes if it lands on an edge.
                    event.actor.entity.set_position(position);
                    event.actor.entity.move_by(self.motion);
                    let moved = event.actor.entity.view().unwrap_or(view);
                    position = moved.position;
                    self.after_move(moved.motion, moved.on_ground)
                        .then_some(position)
                }
                Some(ProjectileStep::Block(at) | ProjectileStep::Entity(at)) => Some(at),
                None => {
                    if let Some(id) = display {
                        crate::vfx::remove(world, id);
                    }
                    event.actor.entity.discard();
                    return false;
                }
            };
            if let Some(at) = impact {
                self.explode(event, at, owner);
                if let Some(id) = display {
                    crate::vfx::remove(world, id);
                }
                event.actor.entity.discard();
                return false;
            }
            if let Some(effects) = EFFECTS.get() {
                for index in 0..7 {
                    let random = std::array::from_fn(|_| {
                        crate::ai::random(1 << 24) as f64 / f64::from(1 << 24)
                    });
                    let (particle, at, velocity) =
                        fireball_trail_sample(position, self.motion, index, random);
                    let released = match index {
                        0 => "saintsdragons:cindervane_fire_trail",
                        1 => "saintsdragons:cindervane_spec_trail",
                        5 => "saintsdragons:cindervane_more_spec_trail",
                        6 => "saintsdragons:cindervane_dark_fire_trail",
                        _ => "saintsdragons:cindervane_better_fire_trail",
                    };
                    if !cfg!(feature = "original-assets")
                        || !effects.custom_particles(world, released, at, velocity, 1.0, 0, 32.0)
                    {
                        effects.particles(world, particle, at, velocity, 1.0, 0);
                    }
                }
            }
        }
        crate::vfx::projectile(
            world,
            &mut display,
            crate::vfx::FIREBALL,
            position,
            self.motion,
            1.0,
        );
        if let Some(id) = display {
            FIREBALL_DISPLAYS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(event.actor.uuid, id);
        }
        true
    }

    fn explode(&self, event: &Event<'_>, point: [f64; 3], owner: Option<i32>) {
        let world = event.world;
        let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
            return;
        };
        let direct = event.actor.entity;
        crate::vfx::cindervane_fireball_impact(world, point, direct.id());
        if let Some(effects) = EFFECTS.get() {
            effects.play_sound(
                world,
                fireball_sound_position(point),
                "minecraft:entity.generic.explode",
                moddedmc_api::effects::SOUND_NEUTRAL,
                0.7,
                1.1,
            );
        }
        for id in entities.entities_in(
            world,
            point.map(|x| x - 7.0),
            point.map(|x| x + 7.0),
            direct.id(),
        ) {
            entities.with_entity(world, id, |target| {
                if !self.eligible(world, target, owner) || crate::abilities::fire_immune(target) {
                    return;
                }
                let hurt = |source: moddedmc_api::entities::Entity<'_>| {
                    mobs.hurt_from(
                        target,
                        direct,
                        source,
                        "minecraft:player_explosion",
                        self.damage,
                    )
                };
                if owner
                    .and_then(|id| entities.with_entity(world, id, hurt))
                    .is_none()
                {
                    hurt(direct);
                }
                mobs.set_on_fire(target, 80);
            });
        }
        crate::abilities::terrain::volley(world, point);
    }
}

/// GroundEffectSurfaceSnap: inspect at most seven collision shapes below the effect.
pub(crate) fn snap(world: World<'_>, mut at: [f64; 3], offset: f64) -> [f64; 3] {
    let mut pos = crate::flight::cell([at[0], at[1] + 0.5, at[2]]);
    for _ in 0..7 {
        let Some(shape) = world.collision_shape(pos) else {
            break;
        };
        if let Some(top) = shape.iter().map(|b| b.max[1]).reduce(f64::max) {
            at[1] = f64::from(pos.y) + top - offset + 0.002;
            break;
        }
        pos.y -= 1;
    }
    at
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Fissure {
    age: u32,
    duration: u32,
    owner: [u8; 16],
    radius: f64,
    damage: f32,
    // Java saves each target's next successful damage tick.
    next: Vec<([u8; 16], u32)>,
}

pub fn fissure(world: World<'_>, player: Entity<'_>, position: [f64; 3]) {
    let Some(owner) = MOBS.get().and_then(|m| m.uuid(player)) else {
        return;
    };
    let Some((damage, radius, duration)) = crate::config::fissure_settings() else {
        return;
    };
    let at = snap(world, position, 0.0);
    if spawn_with_uuid(
        world,
        uuid(),
        at,
        1.0,
        0.1,
        Effect::Fissure(Fissure {
            age: 0,
            duration,
            owner,
            radius,
            damage,
            next: Vec::new(),
        }),
    ) {
        crate::vfx::fissure_decal(
            world,
            at,
            player.view().map_or(0.0, |v| v.yaw),
            radius as f32,
            duration,
        );
    }
}

fn contact(at: [f64; 3], bounds: EntityBody, radius: f64) -> bool {
    bounds.min[1] <= at[1] + 1.25
        && bounds.max[1] >= at[1] - 0.25
        && [0, 2]
            .into_iter()
            .map(|i| (at[i].clamp(bounds.min[i], bounds.max[i]) - at[i]).powi(2))
            .sum::<f64>()
            <= radius * radius
}

impl Fissure {
    fn damage_enabled(&self) -> bool {
        self.damage > 0.0 && self.radius > 0.0
    }

    fn tick(&mut self, event: &Event<'_>) -> bool {
        let world = event.world;
        let Some(view) = event.actor.entity.view() else {
            return false;
        };
        self.age += 1;
        let at = snap(world, view.position, 0.0);
        if at != view.position {
            event.actor.entity.set_position(at);
        }
        self.damage(world, at);
        self.particles(world, at);
        self.age < self.duration
    }

    fn damage(&mut self, world: World<'_>, at: [f64; 3]) {
        // GroundFissureEntity.java:157-164 skips damage entirely for either zero setting.
        if !self.damage_enabled() {
            return;
        }
        let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
            return;
        };
        let Some(owner) = mobs.by_uuid(world, &self.owner) else {
            return;
        };
        let [x, y, z] = at;
        let r = self.radius + 0.5;
        self.next.retain(|(_, next)| *next > self.age);
        let mut cooldowns: HashMap<_, _> = self.next.iter().copied().collect();
        for id in entities.entities_in(
            world,
            [x - r, y - 2.5, z - r],
            [x + r, y + 2.6, z + r],
            owner,
        ) {
            entities.with_entity(world, id, |target| {
                let (Some(uuid), Some(body)) = (mobs.uuid(target), target.body()) else {
                    return;
                };
                if cooldowns.contains_key(&uuid) || !contact(at, body, self.radius) {
                    return;
                }
                let allowed = entities
                    .with_entity(world, owner, |player| {
                        player
                            .view()
                            .is_some_and(|v| v.kind & moddedmc_api::entities::ENTITY_PLAYER != 0)
                            && crate::player_moves::sword_target(player, target)
                    })
                    .unwrap_or(false);
                if allowed
                    && target.hurt_by(owner, "minecraft:player_attack", self.damage) == Some(true)
                {
                    cooldowns.insert(uuid, self.age + 20);
                }
            });
        }
        self.next = cooldowns.into_iter().collect();
    }

    fn particles(&self, world: World<'_>, at: [f64; 3]) {
        let Some(effects) = EFFECTS.get() else { return };
        if self.radius <= 0.0 {
            return;
        }
        let random = || crate::ai::random(1 << 24) as f64 / f64::from(1 << 24);
        let point = || {
            let angle = crate::ai::random(12) as f64 * std::f64::consts::TAU / 12.0
                + (random() - 0.5) * 0.24;
            let radius = 0.45 + random() * (self.radius - 0.45).max(0.1);
            [
                at[0] + angle.cos() * radius,
                at[1] + 0.025,
                at[2] + angle.sin() * radius,
            ]
        };
        if self.age.is_multiple_of(2) {
            for _ in 0..3 {
                effects.particles(
                    world,
                    "minecraft:flame",
                    point(),
                    [
                        (random() - 0.5) * 0.035,
                        0.18 + random() * 0.3,
                        (random() - 0.5) * 0.035,
                    ],
                    1.0,
                    0,
                );
            }
        }
        if self.age.is_multiple_of(5) {
            effects.particles(
                world,
                "minecraft:lava",
                point(),
                [0.08, 0.03, 0.08],
                0.02,
                1,
            );
            if let Some(state) = crate::CONTENT
                .get()
                .and_then(|c| c.state("minecraft:magma_block"))
            {
                effects.particles_with_options(
                    world,
                    "minecraft:block",
                    point(),
                    [0.08, 0.12, 0.08],
                    0.08,
                    2,
                    moddedmc_api::effects::ParticleOption::Block(state),
                    None,
                );
            }
        }
        if self.age.is_multiple_of(10) {
            for _ in 0..2 {
                let mut at = point();
                at[1] += 0.08;
                effects.particles(
                    world,
                    "minecraft:campfire_cosy_smoke",
                    at,
                    [
                        (random() - 0.5) * 0.015,
                        0.045 + random() * 0.035,
                        (random() - 0.5) * 0.015,
                    ],
                    1.0,
                    0,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fireball_explosion_sound_uses_impact_block_center() {
        assert_eq!(
            fireball_sound_position([-0.1, 64.9, 3.0]),
            [-0.5, 64.5, 3.5]
        );
    }

    #[test]
    fn fireball_preserves_launch_damage_across_save_and_reload() {
        let shot = Fireball {
            owner: [1; 16],
            motion: [0.55, -0.15, 0.0],
            age: 19,
            damage: 37.5,
        };
        let restored: Fireball =
            serde_json::from_slice(&serde_json::to_vec(&shot).unwrap()).unwrap();
        assert!((restored.damage - 37.5).abs() < 1e-6);
        assert_eq!(restored.age, 19);
        let mut old = serde_json::to_value(&shot).unwrap();
        old.as_object_mut().unwrap().remove("damage");
        let restored: Fireball = serde_json::from_value(old).unwrap();
        assert!((restored.damage - Fireball::default_damage()).abs() < 1e-6);
    }

    #[test]
    fn fireball_detonates_on_body_landing_or_after_lifetime() {
        let mut shot = Fireball {
            owner: [1; 16],
            motion: [0.0; 3],
            age: 200,
            damage: 20.0,
        };
        assert!(!shot.after_move([0.5, -0.4, 0.0], false));
        assert!((shot.motion[0] - 0.49).abs() < 1e-9);
        assert!((shot.motion[1] + 0.392).abs() < 1e-9);
        assert!(shot.after_move([0.5, 0.0, 0.0], true));
        shot.age = 201;
        assert!(shot.after_move([0.5, -0.4, 0.0], false));
    }

    #[test]
    fn fireball_trail_follows_seven_velocity_segments_with_jitter() {
        let (kind, at, velocity) =
            fireball_trail_sample([2.0, 4.0, 6.0], [0.7, -0.7, 0.0], 5, [0.5, 0.75, 0.25, 0.5]);
        assert_eq!(kind, "minecraft:enchanted_hit");
        for (actual, expected) in at.into_iter().zip([1.75, 4.74, 6.0]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        for (actual, expected) in velocity.into_iter().zip([0.114, -0.089, 0.0]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        let kinds: Vec<_> = (0..7)
            .map(|i| fireball_trail_sample([0.0; 3], [0.0; 3], i, [0.5; 4]).0)
            .collect();
        assert_eq!(
            kinds,
            [
                "minecraft:flame",
                "minecraft:crit",
                "minecraft:small_flame",
                "minecraft:small_flame",
                "minecraft:small_flame",
                "minecraft:enchanted_hit",
                "minecraft:smoke"
            ]
        );
    }

    #[test]
    fn fissure_contacts_nearest_box_edge_not_entity_center() {
        let body = EntityBody {
            min: [8.5, 1.25, -0.5],
            max: [10.5, 3.0, 0.5],
            ..Default::default()
        };
        assert!(contact([0.0; 3], body, 9.0));
        assert!(!contact(
            [0.0; 3],
            EntityBody {
                min: [8.5, 1.26, -0.5],
                ..body
            },
            9.0
        ));
        assert!(!contact(
            [0.0; 3],
            EntityBody {
                min: [9.1, 0.0, -0.5],
                ..body
            },
            9.0
        ));
    }

    #[test]
    fn fissure_requires_positive_damage_and_radius() {
        // GroundFissureEntity.java:157-164; zero damage still permits particles.
        let mut fissure = Fissure {
            age: 0,
            duration: 140,
            owner: [1; 16],
            radius: 9.0,
            damage: 0.0,
            next: Vec::new(),
        };
        assert!(!fissure.damage_enabled());
        fissure.damage = 10.0;
        assert!(fissure.damage_enabled());
        fissure.radius = 0.0;
        assert!(!fissure.damage_enabled());
    }

    #[test]
    fn saved_fissure_preserves_age_and_cooldown() {
        let state = Fissure {
            age: 10,
            duration: 140,
            owner: [1; 16],
            radius: 9.0,
            damage: 10.0,
            next: vec![([2; 16], 25)],
        };
        let restored: Fissure =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert_eq!(restored.age, 10);
        assert_eq!(restored.next, vec![([2; 16], 25)]);
    }
}

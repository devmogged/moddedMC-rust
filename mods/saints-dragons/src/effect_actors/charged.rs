//! IgnivorusFireballEntity and VolitansPoisonOrbEntity: flight belongs to the saved actor.
use super::{Effect, spawn_with_uuid, uuid};
use crate::{
    EFFECTS, ENTITIES, MOBS, abilities,
    combat_raevyx::learning,
    flight::{add, length_squared, offset},
};
use moddedmc_api::{
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, Entity, EntityChange, SET_MOTION},
    mobs::ProjectileStep,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

type Uuid = [u8; 16];
type Vec3 = [f64; 3];

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Kind {
    Ignivorus,
    Volitans {
        owner: Uuid,
        poison_ticks: i32,
        poison_level: u8,
    },
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Charged {
    kind: Kind,
    velocity: Vec3,
    age: u32,
    travelled: f64,
    scale: f32,
    radius: f64,
    damage: f32,
    lifetime: u32,
}

// Ignivorus' Java entity deliberately does not save its owner or learning trial.
// Volitans, in contrast, saves Owner and resolves it on each tick.
type IgnivorusOwner = (Uuid, u64, f64);
static IGNIVORUS_OWNERS: LazyLock<Mutex<HashMap<Uuid, IgnivorusOwner>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static DISPLAYS: LazyLock<Mutex<HashMap<Uuid, i32>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn ignivorus(
    world: World<'_>,
    mob: Entity<'_>,
    origin: Vec3,
    velocity: Vec3,
    multiplier: f32,
    token: u64,
    expected_distance: f64,
) -> bool {
    let Some(owner) = MOBS.get().and_then(|m| m.uuid(mob)) else {
        return false;
    };
    let id = uuid();
    let shot = Charged {
        kind: Kind::Ignivorus,
        velocity,
        age: 0,
        travelled: 0.0,
        scale: 4.0 * multiplier,
        radius: 8.0 * f64::from(multiplier),
        damage: crate::dragon_config::damage("ignivorus", "fireball", 70.0) * multiplier,
        lifetime: 200,
    };
    let size = shot.size();
    IGNIVORUS_OWNERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, (owner, token, expected_distance));
    if spawn_with_uuid(world, id, origin, size, size, Effect::Charged(shot)) {
        true
    } else {
        IGNIVORUS_OWNERS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        false
    }
}

pub(crate) fn volitans(world: World<'_>, mob: Entity<'_>, origin: Vec3, velocity: Vec3) {
    let Some(owner) = MOBS.get().and_then(|m| m.uuid(mob)) else {
        return;
    };
    let (poison_ticks, poison_level) = volitans_poison(
        crate::dragon_config::extra("volitans", "poison_ball_poison_duration_ticks", 120.0),
        crate::dragon_config::extra("volitans", "poison_ball_poison_level", 1.0),
    );
    let shot = Charged {
        kind: Kind::Volitans {
            owner,
            poison_ticks,
            poison_level,
        },
        velocity,
        age: 0,
        travelled: 0.0,
        scale: 2.2,
        radius: 5.0,
        damage: crate::dragon_config::damage("volitans", "poison_ball", 12.0),
        lifetime: 200,
    };
    let size = shot.size();
    spawn_with_uuid(world, uuid(), origin, size, size, Effect::Charged(shot));
}

fn volitans_poison(duration: f64, level: f64) -> (i32, u8) {
    let level = level.floor().clamp(0.0, 4.0) as u8;
    // A disabled poison level has no representable amplifier in the SDK.
    (
        if level == 0 {
            0
        } else {
            duration.round().max(0.0) as i32
        },
        level.saturating_sub(1),
    )
}

#[test]
fn volitans_poison_configuration_matches_level_and_duration() {
    assert_eq!(volitans_poison(120.0, 1.0), (120, 0));
    assert_eq!(volitans_poison(42.7, 3.9), (43, 2));
    assert_eq!(volitans_poison(120.0, 0.0), (0, 0));
    assert_eq!(volitans_poison(-2.0, 9.0), (0, 3));
}

impl Charged {
    fn size(&self) -> f32 {
        0.98 * self.scale
    }

    fn owner(&self, id: Uuid) -> (Option<Uuid>, u64, f64) {
        match self.kind {
            Kind::Ignivorus => IGNIVORUS_OWNERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .map_or((None, 0, 0.0), |&(owner, token, distance)| {
                    (Some(owner), token, distance)
                }),
            Kind::Volitans { owner, .. } => (Some(owner), 0, 0.0),
        }
    }

    // VolitansPoisonOrbEntity.java:168-179,238-243,266-277 and
    // DragonEntity.java:2425-2435: both dragon projectiles exclude village
    // defenders and trusted targets when their owner resolves.
    fn target_eligible(&self, world: World<'_>, target: Entity<'_>, owner: Option<i32>) -> bool {
        target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
            && target.flags() & ENTITY_ALIVE != 0
            && projectile_target(owner, target.id(), target.type_id(), |id| {
                ENTITIES
                    .get()
                    .and_then(|entities| {
                        entities.with_entity(world, id, |mob| {
                            abilities::impact_ally(world, mob, target)
                        })
                    })
                    .unwrap_or(false)
            })
    }

    fn remove_display(world: World<'_>, display: Option<i32>) {
        if let Some(id) = display {
            crate::vfx::remove(world, id);
        }
    }

    pub(super) fn event(&mut self, event: &Event<'_>) -> bool {
        let id = event.actor.uuid;
        let world = event.world;
        if event.phase == Phase::Used {
            return false;
        }
        let mut display = DISPLAYS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        if matches!(event.phase, Phase::Unloaded | Phase::Removed) {
            Self::remove_display(world, display);
            IGNIVORUS_OWNERS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return false;
        }
        let Some(mobs) = MOBS.get() else { return false };
        let Some(view) = event.actor.entity.view() else {
            return false;
        };
        let mut position = view.position;
        if event.phase == Phase::Tick {
            self.age += 1;
            let (owner_uuid, token, expected_distance) = self.owner(id);
            let owner = owner_uuid.and_then(|uuid| mobs.by_uuid(world, &uuid));
            self.velocity = match self.kind {
                Kind::Ignivorus => crate::combat_ignivorus::shot_motion(
                    self.velocity,
                    self.travelled,
                    self.scale / 4.0,
                ),
                Kind::Volitans { .. } => {
                    crate::combat_volitans::orb_motion(self.velocity, self.age)
                }
            };
            // Both Java entities select the closest collision, with a 0.3 entity margin.
            let Some(hit) = mobs.step_effect_projectile(
                event.actor.entity,
                self.velocity,
                0.3,
                false,
                |target| self.target_eligible(world, target, owner),
            ) else {
                Self::remove_display(world, display);
                event.actor.entity.discard();
                return false;
            };
            let (at, impact) = match hit {
                ProjectileStep::Miss(at) => (at, self.age > self.lifetime),
                ProjectileStep::Block(at) | ProjectileStep::Entity(at) => (at, true),
            };
            let travel = offset(at, position);
            self.travelled += length_squared(travel).sqrt();
            if !impact && matches!(self.kind, Kind::Volitans { .. }) {
                orb_trail(world, position, travel, self.scale);
            }
            position = at;
            if impact {
                self.explode(
                    event,
                    at,
                    owner,
                    token,
                    self.travelled + self.radius < expected_distance,
                );
                Self::remove_display(world, display);
                event.actor.entity.discard();
                return false;
            }
            if matches!(self.kind, Kind::Volitans { .. }) {
                self.velocity = self.velocity.map(|v| v * 0.99);
            }
            if !cfg!(feature = "original-assets")
                && matches!(self.kind, Kind::Ignivorus)
                && let Some(effects) = EFFECTS.get()
            {
                effects.particles(world, "minecraft:flame", at, [0.2; 3], 0.03, 4);
            }
        }
        let (model, scale, lift) = match self.kind {
            Kind::Ignivorus if cfg!(feature = "original-assets") => {
                let (model, scale) = ignivorus_visual(self.scale);
                (model, scale, f64::from(self.size()) * 0.5)
            }
            Kind::Ignivorus => (crate::vfx::FIREBALL, self.scale / 4.0, 0.0),
            Kind::Volitans { .. } => (crate::vfx::POISON_ORB, 0.9, 0.0),
        };
        crate::vfx::projectile(
            world,
            &mut display,
            model,
            add(position, [0.0, lift, 0.0]),
            self.velocity,
            scale,
        );
        if let Some(display) = display {
            DISPLAYS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, display);
        }
        true
    }

    fn explode(
        &self,
        event: &Event<'_>,
        point: Vec3,
        owner: Option<i32>,
        token: u64,
        blocked: bool,
    ) {
        let world = event.world;
        let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
            return;
        };
        let direct = event.actor.entity;
        let radius = self.radius;
        let poison_active = owner
            .and_then(|id| {
                entities.with_entity(world, id, |mob| {
                    !crate::combat_volitans::venom_neutralized(mob)
                })
            })
            .unwrap_or(true);
        if matches!(self.kind, Kind::Ignivorus) {
            if self.scale >= 8.0 || self.scale <= 4.01 {
                crate::vfx::ignivorus_impact(world, point, self.scale, direct.id());
            }
            abilities::terrain::ignivorus_destroy(world, point, self.scale);
            if self.scale > 4.01 && self.scale < 8.0 {
                crate::vfx::ignivorus_impact(world, point, self.scale, direct.id());
            }
        }
        if matches!(self.kind, Kind::Ignivorus)
            && let Some(effects) = EFFECTS.get()
        {
            effects.play_sound(
                world,
                point.map(|v| v.floor() + 0.5),
                "minecraft:entity.generic.explode",
                SOUND_NEUTRAL,
                1.0 + self.scale * 0.2,
                (0.9 / self.scale).max(0.4),
            );
        }
        if matches!(self.kind, Kind::Volitans { .. })
            && let Some(effects) = EFFECTS.get()
        {
            effects.play_sound(
                world,
                orb_impact_sound_position(point),
                "minecraft:block.slime_block.break",
                SOUND_NEUTRAL,
                1.0 + self.scale * 0.08,
                0.8,
            );
        }
        let min = point.map(|x| x - radius);
        let max = point.map(|x| x + radius);
        let ids = if matches!(self.kind, Kind::Ignivorus) {
            entities.entities_matching(world, min, max, direct.id(), 0)
        } else {
            entities.entities_in(world, min, max, direct.id())
        };
        for id in ids {
            entities.with_entity(world, id, |target| {
                if !self.target_eligible(world, target, owner) {
                    return;
                }
                match self.kind {
                    Kind::Ignivorus => {
                        let damage = self.damage;
                        let hurt = |source: Entity<'_>| {
                            let immune = abilities::fire_immune(target);
                            let damaged = !immune
                                && mobs
                                    .hurt_from(
                                        target,
                                        direct,
                                        source,
                                        "minecraft:player_explosion",
                                        damage,
                                    )
                                    .unwrap_or(false);
                            if token != 0
                                && let Some(uuid) = mobs.uuid(target)
                            {
                                learning::contact_token(source, token, uuid, damaged);
                            }
                        };
                        if owner
                            .and_then(|id| entities.with_entity(world, id, hurt))
                            .is_none()
                            && !abilities::fire_immune(target)
                        {
                            mobs.hurt_from(target, direct, direct, "minecraft:explosion", damage);
                        }
                        if abilities::fire_immune(target) {
                            return;
                        }
                        mobs.set_on_fire(target, fire_ticks(self.scale));
                        if self.scale >= 6.0 {
                            let (strength, lift) = if self.scale >= 8.0 {
                                (0.25, 0.5)
                            } else {
                                (0.15, 0.3)
                            };
                            push(target, point, f64::from(self.scale) * strength, lift, true);
                        }
                    }
                    Kind::Volitans {
                        poison_ticks,
                        poison_level,
                        ..
                    } => {
                        if poison_active && crate::combat_volitans::poison_immune(target) {
                            return;
                        }
                        if let Some(owner) = owner {
                            target.hurt_by(owner, "minecraft:mob_attack", self.damage);
                        } else {
                            target.hurt("minecraft:magic", self.damage);
                        }
                        if poison_active && poison_ticks > 0 {
                            target.add_effect(
                                "minecraft:poison",
                                poison_ticks,
                                poison_level,
                                false,
                                true,
                            );
                        }
                        push(target, point, 0.18 * f64::from(self.scale), 0.05, false);
                    }
                }
            });
        }
        match self.kind {
            Kind::Ignivorus => {
                abilities::terrain::ignivorus_ignite(world, point, self.scale);
                if let Some(id) = owner {
                    entities.with_entity(world, id, |mob| {
                        learning::settle(
                            mob,
                            token,
                            if blocked {
                                learning::Outcome::Blocked
                            } else {
                                learning::Outcome::Completed
                            },
                        )
                    });
                }
            }
            Kind::Volitans { .. } => {
                let visual = add(point, [0.0, 0.35 * f64::from(self.scale), 0.0]);
                crate::vfx::burst(
                    world,
                    visual,
                    self.scale,
                    "volitans/poison/poison_explosion/poison_explosion",
                    17,
                    false,
                );
                crate::vfx::burst(
                    world,
                    visual,
                    self.scale,
                    "volitans/poison/poison_cloud/poison_cloud",
                    15,
                    false,
                );
                let start = add(point, [0.0, 0.5, 0.0]);
                let delta = [0.0, -6.5, 0.0];
                if let Some(t) = crate::combat_volitans::collider_entry(world, start, delta)
                    && t > 0.0
                {
                    crate::vfx::burst(
                        world,
                        add(start, [0.0, -6.5 * t + 0.04, 0.0]),
                        self.scale,
                        "volitans/poison/second_poison_explosion/second_poison_explosion",
                        12,
                        true,
                    );
                }
            }
        }
    }
}

fn orb_impact_sound_position(point: Vec3) -> Vec3 {
    // VolitansPoisonOrbEntity.java:229 plays the sound at blockPosition().
    point.map(|v| v.floor() + 0.5)
}

// IgnivorusFireballRenderer.applyRotations and IgnivorusFireballModel.
fn ignivorus_visual(scale: f32) -> (&'static str, f32) {
    if scale >= 8.0 {
        (crate::vfx::IGNIVORUS_FIREBALL_3, 3.0)
    } else if scale >= 6.0 {
        (crate::vfx::IGNIVORUS_FIREBALL_2, 2.4)
    } else {
        (crate::vfx::IGNIVORUS_FIREBALL_1, scale * 0.35)
    }
}

#[test]
fn ignivorus_visual_selects_released_charge_model_and_scale() {
    assert_eq!(
        ignivorus_visual(4.0),
        (crate::vfx::IGNIVORUS_FIREBALL_1, 1.4)
    );
    assert_eq!(
        ignivorus_visual(6.0),
        (crate::vfx::IGNIVORUS_FIREBALL_2, 2.4)
    );
    assert_eq!(
        ignivorus_visual(8.0),
        (crate::vfx::IGNIVORUS_FIREBALL_3, 3.0)
    );
}

#[test]
fn orb_impact_sound_uses_containing_block_center() {
    let position = orb_impact_sound_position([3.9, 64.0, -0.1]);
    for (actual, expected) in position.into_iter().zip([3.5, 64.5, -0.5]) {
        assert!((actual - expected).abs() < 1e-9);
    }
}

fn orb_trail_samples(travel: Vec3) -> u32 {
    2 * (length_squared(travel).sqrt() / 0.25)
        .ceil()
        .clamp(3.0, 24.0) as u32
}

fn orb_trail(world: World<'_>, previous: Vec3, travel: Vec3, scale: f32) {
    let Some(effects) = EFFECTS.get() else { return };
    let samples = orb_trail_samples(travel);
    let random = || crate::ai::random(1 << 24) as f64 / f64::from(1 << 24);
    let spread = 0.18 * f64::from(scale);
    let emit = |particle, fallback, at, motion| {
        if !cfg!(feature = "original-assets")
            || !effects.custom_particles(world, particle, at, motion, 1.0, 0, 32.0)
        {
            effects.particles(world, fallback, at, motion, 1.0, 0);
        }
    };
    for i in 0..samples {
        let along = (f64::from(i) + random()) / f64::from(samples);
        let point = add(previous, travel.map(|v| v * along));
        let jittered = || add(point, std::array::from_fn(|_| (random() - 0.5) * spread));
        if i % 2 == 0 {
            emit(
                "saintsdragons:volitans_poison_orb_emitter",
                "minecraft:witch",
                jittered(),
                [
                    (random() - 0.5) * 0.15,
                    random() * 0.1,
                    (random() - 0.5) * 0.15,
                ],
            );
        }
        emit(
            "saintsdragons:volitans_poison_orb_trail",
            "minecraft:spore_blossom_air",
            jittered(),
            [(random() - 0.5) * 0.04, 0.025, (random() - 0.5) * 0.04],
        );
    }
}

#[test]
fn orb_trail_samples_follow_release_distance_and_caps() {
    assert_eq!(orb_trail_samples([0.0; 3]), 6);
    assert_eq!(orb_trail_samples([3.5, 0.0, 0.0]), 28);
    assert_eq!(orb_trail_samples([20.0, 0.0, 0.0]), 48);
}

fn projectile_target(
    owner: Option<i32>,
    target: i32,
    kind: &str,
    is_ally: impl FnOnce(i32) -> bool,
) -> bool {
    owner.is_none_or(|id| id != target && !abilities::village_defender(kind) && !is_ally(id))
}

#[test]
fn charged_projectiles_protect_village_defenders_only_with_resolved_owner() {
    // VolitansPoisonOrbEntity.java:168-179,238-243,266-277;
    // DragonEntity.java:2425-2435.
    for kind in [
        "minecraft:iron_golem",
        "minecraft:villager",
        "minecraft:wandering_trader",
    ] {
        assert!(!projectile_target(Some(1), 2, kind, |_| false));
        assert!(projectile_target(None, 2, kind, |_| panic!("no owner")));
    }
    assert!(!projectile_target(Some(1), 1, "minecraft:player", |_| {
        false
    }));
    assert!(!projectile_target(Some(1), 2, "minecraft:player", |id| id == 1));
    assert!(projectile_target(Some(1), 2, "minecraft:pillager", |_| {
        false
    }));
}

fn push(target: Entity<'_>, point: Vec3, strength: f64, lift: f64, vertical: bool) {
    let Some(view) = target.view() else { return };
    let delta = offset(view.position, point);
    let norm = length_squared(delta).sqrt();
    if !vertical && norm <= 0.001 {
        return;
    }
    let mut impulse = if vertical && norm < 0.0001 {
        [0.0; 3]
    } else {
        delta.map(|v| v * strength / norm)
    };
    impulse[1] = if vertical { impulse[1] + lift } else { lift };
    target.change(&EntityChange {
        mask: SET_MOTION,
        motion: add(view.motion, impulse),
        ..Default::default()
    });
}

fn fire_ticks(scale: f32) -> u32 {
    (4.0 * scale) as u32 * 20
}

#[test]
fn fireball_burn_duration_truncates_seconds_before_converting_to_ticks() {
    assert_eq!(fire_ticks(4.0), 320);
    assert_eq!(fire_ticks(6.0), 480);
    assert_eq!(fire_ticks(8.0), 640);
    assert_eq!(fire_ticks(4.2), 320);
}

#[test]
fn saved_projectile_keeps_flight_parameters() {
    let shot = Charged {
        kind: Kind::Volitans {
            owner: [4; 16],
            poison_ticks: 120,
            poison_level: 0,
        },
        velocity: [3.5, -0.1, 0.0],
        age: 17,
        travelled: 55.0,
        scale: 2.2,
        radius: 5.0,
        damage: 12.0,
        lifetime: 200,
    };
    let restored: Charged = serde_json::from_slice(&serde_json::to_vec(&shot).unwrap()).unwrap();
    assert_eq!(restored.velocity, shot.velocity);
    assert_eq!(restored.age, shot.age);
    assert_eq!(restored.owner([0; 16]), (Some([4; 16]), 0, 0.0));
    assert!((restored.size() - 2.156).abs() < 0.0001);
}

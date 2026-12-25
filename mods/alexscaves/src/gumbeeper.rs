//! The released Gumbeeper's ordinary and powered volleys, body fuse and bounces.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityChange, SET_YAW},
    content::{Content, Difficulty, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, MobAi, MobAiExtension, NearestTarget, StatefulGoal, goal_control},
    mobs::{self, EffectProjectileContact, MobsExtension},
    native_entity::{Event, Phase},
    projectile_world::{self, ProjectileFactory},
    stacks::{self, Displays, ItemBillboards, ItemDisplay},
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "alexscaves:gumbeeper";
pub(crate) const BALL: &str = "alexscaves:gumball";
const DAMAGE: &str = "alexscaves:gumball";
const AMMO: u8 = 6;
const WINDUP: f32 = 450.;
const DISPERSION: f64 = 0.017_227_5;
const FUSE: u8 = 20;
const BALL_MAGIC: &[u8] = b"ACGB\x01";
const MAGAZINE: &str = "alexscaves:gumbeeper_ammo";
const CHARGED: &str = "alexscaves:gumbeeper_charged";
const COLORS: usize = 11;
static PRESENTATION: OnceLock<Presentation> = OnceLock::new();

type MobKey = (&'static str, i32);

struct Fuse {
    before: i64,
    began: i64,
}

type LiveFuses = Mutex<HashMap<MobKey, Fuse>>;
static FUSES: OnceLock<LiveFuses> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::ClipColliders,
        WorldExtension::Random,
        WorldExtension::GameTime,
    ] {
        content.require_extension(extension)?;
    }
    for extension in [
        EntitiesExtension::Damage,
        EntitiesExtension::Data,
        EntitiesExtension::Movement,
        EntitiesExtension::DamageAccepted,
        EntitiesExtension::DamageRejected,
    ] {
        entities::require()?.require_extension(extension)?;
    }
    for extension in [
        MobsExtension::ControlledProjectiles,
        MobsExtension::EffectProjectiles,
        MobsExtension::Taming,
    ] {
        mobs::require()?.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    ai.require_extension(MobAiExtension::DamageSource)?;
    ai.require_native_panic_state()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    mobs::require_lifecycle()?;
    effects::require()?.require_projectile_owner()?;
    stacks::require_displays()?;
    stacks::require_item_billboards()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(unavailable)?;
    ai.replace_goals(reg, ID)?;
    let targets = mob_ai::require_timed_goals().map_err(unavailable)?;
    for target in ["minecraft:player", "minecraft:husk"] {
        targets.add_target(
            reg,
            ID,
            2,
            NearestTarget {
                target,
                check_interval: 10,
                check_visibility: true,
                check_can_navigate: false,
            },
        )?;
    }
    targets.add_stroll(reg, ID, 3, 1., 45)?;
    let goals = mob_ai::require_stateful_goals().map_err(unavailable)?;
    goals.add::<CatAvoid>(
        reg,
        &Goal {
            kind: ID,
            key: 0xbd1f_82c0_9a76_3ef3,
            priority: 1,
            controls: goal_control::MOVE,
        },
    )?;
    goals.add::<Duel>(
        reg,
        &Goal {
            kind: ID,
            key: 0xae8b_891b_41d7_20b2,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    mobs::require_lifecycle().map_err(unavailable)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    interaction::require().map_err(unavailable)?.on_use_mob(
        reg,
        ID,
        crate::mob_catalog::interact,
    )?;
    let entities = entities::require().map_err(unavailable)?;
    entities.on_damage_accepted(reg, ID, crate::mob_catalog::accepted_hurt)?;
    entities.on_damage_rejected(reg, ID, rejected_lightning)
}

pub(crate) fn register_actor(
    reg: &mut Registry<'_>,
    width: f32,
    height: f32,
) -> Result<(), RegistrationError> {
    let mut sprites = Vec::with_capacity(COLORS);
    for color in 0..COLORS {
        let model = format!("alexscaves:moddedmc/parts/gumball_{color}");
        sprites.push(
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:paper", "count": 1i32,
                "components": {"minecraft:item_model": model},
            }))
            .map_err(|_| RegistrationError::InvalidDefinition)?,
        );
    }
    PRESENTATION
        .set(Presentation {
            displays: stacks::require_displays()
                .map_err(|_| RegistrationError::InvalidDefinition)?,
            billboards: stacks::require_item_billboards()
                .map_err(|_| RegistrationError::InvalidDefinition)?,
            sprites,
            active: Mutex::default(),
        })
        .map_err(|_| RegistrationError::DuplicateId)?;
    projectile_world::require_named_actors()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_physical::<BallFactory>(reg, BALL, width, height)
}

fn ammo(mob: Entity<'_>) -> Option<u8> {
    match mob.opaque_data(MAGAZINE) {
        None => Some(AMMO),
        Some(bytes) if bytes.len() == 1 && bytes[0] <= AMMO => Some(bytes[0]),
        _ => None,
    }
}

fn store_ammo(mob: Entity<'_>, left: u8) -> bool {
    mob.set_opaque_data(MAGAZINE, &[left])
}

fn charged(mob: Entity<'_>) -> bool {
    mob.opaque_data(CHARGED).as_deref() == Some(&[1])
}

pub(crate) fn accepted_lightning(mob: Entity<'_>, source: &str) {
    if source == "minecraft:lightning_bolt" && !charged(mob) {
        mob.set_opaque_data(CHARGED, &[1]);
    }
}

/// The released `thunderHit` charges even if inherited damage is rejected.
/// Require a live direct `LightningBolt`, not just a damage-type key.
fn rejected_lightning(world: World<'_>, mob: Entity<'_>, source: &str, _: f32) {
    if source != "minecraft:lightning_bolt" || charged(mob) || mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let (Ok(ai), Ok(entities)) = (mob_ai::require(), entities::require()) else {
        return;
    };
    let Some((_, direct)) = ai.damage_source() else {
        return;
    };
    if direct >= 0
        && entities.with_entity(world, direct, |bolt| {
            bolt.registry_id() == "minecraft:lightning_bolt" && bolt.flags() & ENTITY_ALIVE != 0
        }) == Some(true)
    {
        mob.set_opaque_data(CHARGED, &[1]);
    }
}

pub(crate) fn ignite(event: &mut UseMob<'_>) -> UseResult {
    crate::nucleeper::use_tagged_igniter(event, arm)
}

fn key(world: World<'_>, mob: Entity<'_>) -> Option<MobKey> {
    Some((world.dimension_id()?, mob.id()))
}

fn arm(world: World<'_>, mob: Entity<'_>) {
    let (Some(key), Some(began)) = (key(world, mob), world.game_time()) else {
        return;
    };
    FUSES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(key)
        .or_insert(Fuse {
            before: began,
            began,
        });
}

fn armed(world: World<'_>, mob: Entity<'_>) -> bool {
    FUSES
        .get()
        .zip(key(world, mob))
        .is_some_and(|(fuses, key)| {
            fuses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&key)
        })
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    if mob.age().is_some_and(|age| age > 0 && age % 150 == 0)
        && charged(mob)
        && let Ok(mobs) = mobs::require()
    {
        mobs.heal(mob, 1.);
    }
    let (Some(fuses), Some(key), Some(now)) = (FUSES.get(), key(world, mob), world.game_time())
    else {
        return;
    };
    let elapsed = {
        let mut fuses = fuses.lock().unwrap_or_else(PoisonError::into_inner);
        if now % 80 == 0 {
            // Only an active body progresses its original twenty ticks.
            fuses.retain(|&(dimension, _), fuse| {
                dimension != key.0 || now.saturating_sub(fuse.before) <= 2
            });
        }
        let Some(fuse) = fuses.get_mut(&key) else {
            return;
        };
        if now.saturating_sub(fuse.before) > 2 {
            fuses.remove(&key);
            return;
        }
        fuse.before = now;
        let elapsed = now.saturating_sub(fuse.began);
        if elapsed >= i64::from(FUSE) {
            fuses.remove(&key);
        }
        elapsed
    };
    if let Ok(ai) = mob_ai::require() {
        ai.stop(mob);
        ai.strafe(mob, 0., 0.);
    }
    let Some(view) = mob.view() else { return };
    if elapsed == 18 {
        play(world, view.position, "minecraft:entity.creeper.primed");
    }
    if elapsed >= i64::from(FUSE) {
        scatter(world, mob, view.position, charged(mob));
        play(world, view.position, "alexscaves:gumbeeper_explode");
        mob.discard();
    }
}

#[derive(Default)]
struct CatAvoid {
    cat: Option<i32>,
    destination: Option<[f64; 3]>,
}

impl StatefulGoal for CatAvoid {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(view), Ok(ai), Ok(entities)) =
            (mob.view(), mob_ai::require(), entities::require())
        else {
            return false;
        };
        let origin = view.position;
        let range = [10., 3., 10.];
        let nearest = entities
            .entities_in(
                world,
                std::array::from_fn(|i| origin[i] - range[i]),
                std::array::from_fn(|i| origin[i] + range[i]),
                mob.id(),
            )
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |cat| {
                        if cat.registry_id() != "minecraft:cat"
                            || crate::mob_catalog::logical_entity_id(cat) != "minecraft:cat"
                            || cat.flags() & ENTITY_ALIVE == 0
                            || !ai.can_see(mob, cat)
                        {
                            return None;
                        }
                        let at = cat.view()?.position;
                        let distance = squared_distance(at, origin);
                        (distance < 100.).then_some((id, at, distance))
                    })
                    .flatten()
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((id, cat, initial)) = nearest else {
            return false;
        };
        let Some(destination) = ai.sample_land_pos(mob, 16, 7, Some(cat)) else {
            return false;
        };
        if squared_distance(destination, cat) < initial {
            return false;
        }
        self.cat = Some(id);
        self.destination = Some(destination);
        true
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        self.cat.is_some() && mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let (Ok(ai), Some(destination)) = (mob_ai::require(), self.destination) {
            ai.walk_to(mob, destination, 1.);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        *self = Self::default();
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(cat), Some(destination), Some(view), Ok(ai), Ok(entities)) = (
            self.cat,
            self.destination,
            mob.view(),
            mob_ai::require(),
            entities::require(),
        ) else {
            return;
        };
        let close = entities.with_entity(world, cat, |cat| {
            cat.view()
                .is_some_and(|cat| squared_distance(view.position, cat.position) < 49.)
        }) == Some(true);
        ai.walk_to(mob, destination, if close { 1.2 } else { 1. });
    }
}

#[derive(Default)]
struct Duel {
    charge: f32,
    dial: f32,
    post_shot: u8,
    strafe: u8,
    clockwise: bool,
    backwards: bool,
}

impl Duel {
    fn active_target(world: World<'_>, mob: Entity<'_>, ai: MobAi) -> Option<Aim> {
        let target = ai.target(mob)?;
        entities::require()
            .ok()?
            .with_entity(world, target, |entity| {
                if entity.flags() & ENTITY_ALIVE == 0 {
                    return None;
                }
                let view = entity.view()?;
                let body = entity.body()?;
                Some(Aim {
                    feet: view.position,
                    eye: [
                        view.position[0],
                        view.position[1] + entity.eye_height()?,
                        view.position[2],
                    ],
                    point: [
                        view.position[0],
                        body.min[1] + (body.max[1] - body.min[1]) * 0.6,
                        view.position[2],
                    ],
                    width: body.max[0] - body.min[0],
                })
            })?
    }

    fn advance_dial(&mut self) {
        let desired = self.charge * WINDUP;
        if self.charge == 0. {
            self.dial = (self.dial - 30.).max(0.);
        } else {
            self.dial += (desired - self.dial).clamp(-10., 10.);
        }
    }
}

struct Aim {
    feet: [f64; 3],
    eye: [f64; 3],
    point: [f64; 3],
    width: f64,
}

impl StatefulGoal for Duel {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        mob_ai::require()
            .ok()
            .and_then(|ai| Self::active_target(world, mob, ai))
            .is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
            ai.strafe(mob, 0., 0.);
        }
        *self = Self::default();
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Some(view), Some(left)) = (mob_ai::require(), mob.view(), ammo(mob)) else {
            return;
        };
        if armed(world, mob) {
            return;
        }
        let Some(target) = Self::active_target(world, mob, ai) else {
            return;
        };
        let separation = delta(target.feet, view.position);
        let distance_sq = separation.into_iter().map(|n| n * n).sum::<f64>();
        ai.look_at(mob, target.eye);
        if left == 0 {
            if distance_sq < (target.width + 1.5).powi(2) {
                arm(world, mob);
                ai.stop(mob);
            } else {
                ai.walk_to(mob, target.feet, 1.5);
            }
            return;
        }
        let yaw = f64::from(view.body_yaw).to_radians();
        let muzzle = [
            view.position[0] - yaw.sin() * 0.4,
            view.position[1] + 0.3,
            view.position[2] + yaw.cos() * 0.4,
        ];
        let hole = [
            view.position[0],
            view.position[1] + f64::from(0.3_f32),
            view.position[2],
        ];
        let visible = delta(hole, target.eye)
            .into_iter()
            .map(|n| n * n)
            .sum::<f64>()
            <= 128.0_f64.powi(2)
            && world
                .clip_colliders(hole, target.eye)
                .is_some_and(|hit| !hit.hit);
        if visible && distance_sq < 16.0_f64.powi(2) {
            ai.stop(mob);
            self.strafe += 1;
            if self.strafe >= 20 {
                self.strafe = 0;
                if world.random_double().is_some_and(|n| n < 0.3) {
                    self.clockwise = !self.clockwise;
                }
                if world.random_double().is_some_and(|n| n < 0.3) {
                    self.backwards = !self.backwards;
                }
            }
            if distance_sq > 12.0_f64.powi(2) {
                self.backwards = false;
            } else if distance_sq < 5.0_f64.powi(2) {
                self.backwards = true;
            }
            // AttackGoal calls Mob.lookAt(..., 30, 30) while strafing. The
            // generic SDK look control turns the head only; motion uses entity yaw.
            if separation[0].abs() + separation[2].abs() > f64::EPSILON {
                let desired = -separation[0].atan2(separation[2]).to_degrees() as f32;
                mob.change(&EntityChange {
                    mask: SET_YAW,
                    yaw: crate::mob_catalog::turn(view.yaw, desired, 30.),
                    ..Default::default()
                });
            }
            ai.strafe(
                mob,
                if self.backwards { -1. } else { 1. },
                if self.clockwise { 0.5 } else { -0.5 },
            );
        } else {
            self.strafe = 0;
            ai.walk_to(mob, target.feet, 1.);
        }
        if self.post_shot > 0 {
            self.post_shot -= 1;
        }
        self.advance_dial();
        if !visible {
            return;
        }
        self.charge = (self.charge + 0.1).min(1.);
        if self.charge < 1. || self.dial < WINDUP || self.post_shot > 0 {
            return;
        }
        let charged = charged(mob);
        let pay = pays_for_volley(charged, || mob.combat_random_float().unwrap_or(0.));
        if pay && !store_ammo(mob, left - 1) {
            return;
        }
        let difficulty = world.difficulty().unwrap_or(Difficulty::Normal) as u8;
        let spread = (14.0 - f64::from(difficulty) * 4.) * DISPERSION;
        let sides: &[f64] = if charged { &[3., 0., -3.] } else { &[0.] };
        let mut any = false;
        for &side in sides {
            let target = volley_point(target.point, yaw, side);
            let [x, y, z] = delta(target, muzzle);
            let velocity = unit([x, y + x.hypot(z) * f64::from(0.2_f32), z]).map(|component| {
                let triangle =
                    world.random_double().unwrap_or(0.5) - world.random_double().unwrap_or(0.5);
                (component + triangle * spread) * f64::from(1.2_f32)
            });
            any |= fire(world, mob, muzzle, velocity, charged);
        }
        if any {
            play(world, muzzle, "alexscaves:gumball_launch");
            self.charge = 0.;
            self.post_shot = 5;
        } else if pay {
            store_ammo(mob, left);
        }
    }
}

fn pays_for_volley(charged: bool, roll: impl FnOnce() -> f32) -> bool {
    !charged || roll() < 0.33
}

fn volley_point(aim: [f64; 3], yaw: f64, side: f64) -> [f64; 3] {
    [aim[0] + side * yaw.cos(), aim[1], aim[2] + side * yaw.sin()]
}

fn scatter(world: World<'_>, mob: Entity<'_>, origin: [f64; 3], charged: bool) {
    let sample = || world.random_double().unwrap_or(0.5) as f32;
    let Some(body) = mob.body() else { return };
    let width = body.max[0] - body.min[0];
    let near = || (world.random_double().unwrap_or(0.5) * 2. - 1.) * f64::from(0.3_f32) * width;
    let minimum = if charged { 30 } else { 15 };
    // The release redraws nextInt(5) at every loop condition.
    for index in 0..minimum + 4 {
        if index >= minimum + world.random_int(5).unwrap_or_default() {
            break;
        }
        let at = [
            origin[0] + near(),
            origin[1] + f64::from(0.7_f32) + f64::from(sample() * 0.5),
            origin[2] + near(),
        ];
        let direction = unit([
            f64::from(sample() - 0.5),
            f64::from(sample() - 0.25),
            f64::from(sample() - 0.5),
        ]);
        let speed = f64::from(0.75 + sample() * 0.25);
        fire(world, mob, at, direction.map(|axis| axis * speed), charged);
    }
}

struct BallFactory;
impl ProjectileFactory for BallFactory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == BALL).then(|| BALL.as_bytes().to_vec())
    }
}

#[derive(Deserialize, Serialize)]
struct Flight {
    owner: fastnbt::IntArray,
    motion: [f64; 3],
    damage: f32,
    #[serde(default)]
    charged: bool,
    bounces: u8,
    sound_delay: u8,
    color: u8,
    left_owner: bool,
    contacts: Vec<fastnbt::IntArray>,
}

impl Flight {
    fn encode(&self) -> Option<Vec<u8>> {
        let mut encoded = BALL_MAGIC.to_vec();
        encoded.extend(fastnbt::to_bytes(self).ok()?);
        Some(encoded)
    }

    fn bounce_limit(&self) -> u8 {
        if self.charged { 10 } else { 5 }
    }
}

fn fire(world: World<'_>, mob: Entity<'_>, at: [f64; 3], motion: [f64; 3], charged: bool) -> bool {
    let launch = || {
        let owner = mobs::require().ok()?.uuid(mob)?;
        let ball = Flight {
            owner: crate::abyssal_waves::uuid_words(owner),
            motion,
            damage: mob.attribute_value("minecraft:attack_damage")? as f32
                + if charged { 2. } else { 0. },
            charged,
            bounces: 0,
            sound_delay: 0,
            color: world.random_int(12)? as u8,
            left_owner: false,
            contacts: Vec::new(),
        };
        let payload = ball.encode()?;
        Some(projectile_world::require_named().ok()?.spawn(
            world,
            BALL,
            crate::abyssal_waves::new_uuid(world)?,
            at,
            &payload,
        ))
    };
    launch() == Some(true)
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let stored = event.actor.data();

    let Some(bytes) = stored
        .as_deref()
        .and_then(|data| data.strip_prefix(BALL_MAGIC))
    else {
        return false;
    };
    if let Some(presentation) = PRESENTATION.get() {
        match event.phase {
            Phase::Removed | Phase::Unloaded => presentation.hide(event),
            Phase::Loaded | Phase::Tick => {
                let Some(flight) = fastnbt::from_bytes::<Flight>(bytes).ok() else {
                    presentation.hide(event);
                    event.actor.entity.discard();
                    return true;
                };
                let color = flight.color;
                if event.phase == Phase::Tick && !step(event, flight) {
                    presentation.hide(event);
                    event.actor.entity.discard();
                } else {
                    presentation.show(event, color);
                }
            }
            _ => {}
        }
    }
    true
}

fn step(event: &Event<'_>, mut ball: Flight) -> bool {
    let (Ok(mobs), Ok(entities), Ok(fx)) =
        (mobs::require(), entities::require(), effects::require())
    else {
        return false;
    };
    let actor = event.actor.entity;
    let world = event.world;
    let (Some(shape), Some(uuid)) = (actor.body(), crate::abyssal_waves::read_uuid(&ball.owner))
    else {
        return false;
    };
    if ball.bounces > ball.bounce_limit()
        || ball.contacts.len() > usize::from(ball.bounce_limit()) + 1
        || !ball.damage.is_finite()
        || !ball.motion.into_iter().all(f64::is_finite)
    {
        return false;
    }
    ball.sound_delay = ball.sound_delay.saturating_sub(1);
    let owner = mobs.by_uuid(world, &uuid);
    if !ball.left_owner
        && let Some(owner) = owner
    {
        let min = std::array::from_fn(|axis| shape.min[axis] + ball.motion[axis].min(0.) - 1.);
        let max = std::array::from_fn(|axis| shape.max[axis] + ball.motion[axis].max(0.) + 1.);
        ball.left_owner = fx.projectile_left_owner(world, owner, min, max);
    }
    let Some(hit) = mobs.step_effect_projectile_contact(actor, ball.motion, 0.3, |target| {
        target.is_attackable() == Some(true)
            && !mobs.uuid(target).is_some_and(|id| {
                id == uuid
                    || ball
                        .contacts
                        .iter()
                        .any(|hit| crate::abyssal_waves::read_uuid(hit) == Some(id))
            })
            && owner.is_none_or(|owner| {
                fx.projectile_can_hit(world, owner, target.id(), ball.left_owner)
            })
    }) else {
        return false;
    };
    match hit {
        EffectProjectileContact::Miss(_) => {}
        EffectProjectileContact::Block {
            position,
            block_face,
        } => {
            let Some((_, face)) = block_face else {
                return false;
            };
            let Some((axis, offset)) = reflect(&mut ball.motion, face) else {
                return false;
            };
            let mut clear = position;
            clear[axis] += offset * 0.001;
            actor.set_position(clear);
            if !bounce(&mut ball, world, position) {
                return false;
            }
        }
        EffectProjectileContact::Entity { position, target } => {
            entities.with_entity(world, target, |victim| {
                if let Some(identity) = mobs.uuid(victim) {
                    ball.contacts
                        .push(crate::abyssal_waves::uuid_words(identity));
                }
                play(world, position, "alexscaves:gumball_hit");
                if let Some(owner) = owner {
                    entities.with_entity(world, owner, |source| {
                        mobs.hurt_from(victim, source, source, DAMAGE, ball.damage);
                    });
                } else {
                    victim.hurt(DAMAGE, ball.damage);
                }
            });
            let [x, _, z] = ball.motion;
            let face = if x.abs() > z.abs() {
                if x < 0. { 5 } else { 4 }
            } else if z < 0. {
                3
            } else {
                2
            };
            let Some((axis, offset)) = reflect(&mut ball.motion, face) else {
                return false;
            };
            let mut clear = position;
            clear[axis] += offset * 0.001;
            actor.set_position(clear);
            if !bounce(&mut ball, world, position) {
                return false;
            }
        }
    }
    let inertia = if actor.water_contact().is_some_and(|(water, ..)| water) {
        0.8
    } else {
        0.99
    };
    ball.motion = ball.motion.map(|axis| axis * inertia);
    ball.motion[1] -= f64::from(0.08_f32);
    ball.encode()
        .is_some_and(|bytes| event.actor.set_data(&bytes))
}

fn reflect(velocity: &mut [f64; 3], face: u8) -> Option<(usize, f64)> {
    let (axis, factor) = match face {
        0 | 1 => (1, 0.5),
        2 | 3 => (2, f64::from(0.8_f32)),
        4 | 5 => (0, f64::from(0.8_f32)),
        _ => return None,
    };
    velocity[axis] *= -factor;
    Some((axis, if face.is_multiple_of(2) { -1. } else { 1. }))
}

fn bounce(ball: &mut Flight, world: World<'_>, point: [f64; 3]) -> bool {
    ball.bounces += 1;
    if ball.bounces > ball.bounce_limit() {
        return false;
    }
    if ball.sound_delay == 0 {
        ball.sound_delay = 5;
        play(world, point, "alexscaves:gumball_bounce");
    }
    true
}

struct Presentation {
    displays: Displays,
    billboards: ItemBillboards,
    sprites: Vec<Vec<u8>>,
    active: Mutex<HashMap<[u8; 16], i32>>,
}

impl Presentation {
    fn show(&self, event: &Event<'_>, color: u8) {
        let Some(view) = event.actor.entity.view() else {
            return;
        };
        let mut position = view.position;
        position[1] += 0.25;
        let display = ItemDisplay {
            position,
            rotation: [0., 0., 0., 1.],
            scale: 1.,
            interpolation: 1,
            context: 0,
        };
        let key = event.actor.uuid;
        let previous = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .copied();
        if previous.is_some_and(|id| self.displays.update(event.world, id, &display)) {
            return;
        }
        let sprite = self
            .sprites
            .get(usize::from(color))
            .unwrap_or(&self.sprites[0]);
        if let Some(id) = self.displays.spawn_item(event.world, sprite, &display) {
            self.billboards.set(event.world, id, 3);
            self.active
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, id);
        }
    }

    fn hide(&self, event: &Event<'_>) {
        let prior = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&event.actor.uuid);
        if let Some(id) = prior {
            self.displays.remove(event.world, id);
        }
    }
}

fn squared_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    delta(a, b).into_iter().map(|v| v * v).sum()
}

fn play(world: World<'_>, position: [f64; 3], sound: &str) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, position, sound, SOUND_HOSTILE, 1., 1.);
    }
}

fn delta(end: [f64; 3], start: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|axis| end[axis] - start[axis])
}

fn unit(vector: [f64; 3]) -> [f64; 3] {
    let length = vector[0].hypot(vector[1]).hypot(vector[2]);
    if length > 0. {
        vector.map(|n| n / length)
    } else {
        [0.; 3]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charged_fan_and_ammunition_match_the_release_boundaries() {
        assert!(pays_for_volley(false, || panic!(
            "ordinary shots don't roll"
        )));
        assert!(pays_for_volley(true, || 0.329_999_98));
        assert!(!pays_for_volley(true, || 0.33));
        assert!(!pays_for_volley(true, || 0.999));
        let point = [20., 8., -4.];
        assert_eq!(volley_point(point, 0., 3.), [23., 8., -4.]);
        assert_eq!(volley_point(point, 0., -3.), [17., 8., -4.]);
        assert_eq!(
            volley_point(point, std::f64::consts::FRAC_PI_2, 3.),
            [20., 8., -1.]
        );
    }

    #[test]
    fn a_saved_charged_gumball_keeps_ten_bounces_without_rewriting_ordinary_saves() {
        let flight = Flight {
            owner: crate::abyssal_waves::uuid_words([1; 16]),
            motion: [1., 0.1, -0.2],
            damage: 6.,
            charged: true,
            bounces: 6,
            sound_delay: 2,
            color: 1,
            left_owner: true,
            contacts: Vec::new(),
        };
        let encoded = flight.encode().unwrap();
        let bytes = encoded.strip_prefix(BALL_MAGIC).unwrap();
        let resumed: Flight = fastnbt::from_bytes(bytes).unwrap();
        assert_eq!(resumed.damage, 6.);
        assert_eq!(resumed.bounces, 6);
        assert_eq!(resumed.bounce_limit(), 10);

        let fastnbt::Value::Compound(mut ordinary): fastnbt::Value =
            fastnbt::from_bytes(bytes).unwrap()
        else {
            panic!("flight payload must be a compound")
        };
        ordinary.remove("charged");
        let old: Flight = fastnbt::from_bytes(&fastnbt::to_bytes(&ordinary).unwrap()).unwrap();
        assert_eq!(old.bounce_limit(), 5);
    }

    #[test]
    fn floor_and_walls_dampen_only_the_colliding_axis() {
        let mut motion = [1., -1., 2.];
        assert_eq!(reflect(&mut motion, 1), Some((1, 1.)));
        assert_eq!(motion, [1., 0.5, 2.]);
        assert_eq!(reflect(&mut motion, 4), Some((0, -1.)));
        assert_eq!(motion, [-f64::from(0.8_f32), 0.5, 2.]);
    }

    #[test]
    fn dial_cannot_fire_on_first_unobstructed_charge() {
        let mut duel = Duel::default();
        for _ in 0..10 {
            duel.advance_dial();
            duel.charge = (duel.charge + 0.1).min(1.);
        }
        assert_eq!(duel.charge, 1.);
        assert!(duel.dial < WINDUP);
        for _ in 0..45 {
            duel.advance_dial();
        }
        assert_eq!(duel.dial, WINDUP);
    }
}

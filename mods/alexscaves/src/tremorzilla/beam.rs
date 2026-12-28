//! Alex's Caves 2.0.2 mounted beam: saved charge and the separate spike,
//! preparation, firing and recovery clocks.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{
        EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW, SOUND_NEUTRAL,
    },
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, ENTITY_ALIVE, ENTITY_NON_LIVING, EntitiesExtension, Entity},
    mob_ai, mobs,
    player_actions::{self, ACTION_PRESSED},
};
use serde::{Deserialize, Serialize};

const CHARGE_MAX: i32 = 1000;
const SPIKE_READY: f32 = 0.95;
const SPIKE_STEP: f32 = 0.005;
const SPIKE_RELEASE: f32 = 0.05;
const WINDUP_FRAMES: u8 = 16;
const MIN_BEAM_TICKS: u16 = 100;
const BEAM_TICK_SPAN: u32 = 150;

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct Power {
    #[serde(rename = "Charge")]
    charge: i32,
    #[serde(rename = "SpikesDownAmount")]
    spikes: f32,
    #[serde(rename = "ServerBeamTrigger")]
    pending: bool,
}

impl Power {
    fn saturated(self) -> Self {
        Self {
            charge: self.charge.clamp(0, CHARGE_MAX),
            spikes: if self.spikes.is_finite() {
                self.spikes.clamp(0., 1.)
            } else {
                0.
            },
            pending: self.pending,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Prep(u8),
    Firing {
        tick: u16,
        limit: u16,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Event {
    #[default]
    None,
    Prepare,
    Fire,
    Pulse,
    Finish,
}

impl Phase {
    fn committed(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

/// The rider's packet requests a powered, idle shot; it doesn't spend the
/// charge or set a fixed timeout. The body chooses its real firing length
/// only on the first active firing frame.
fn arm(power: &mut Power, phase: Phase, melee: bool) -> bool {
    if power.charge != CHARGE_MAX || power.pending || phase.committed() || melee {
        return false;
    }
    power.pending = true;
    true
}

fn step(
    power: &mut Power,
    phase: &mut Phase,
    can_prepare: bool,
    cannot_prepare: bool,
    advance: u16,
    limit_draw: impl FnOnce() -> Option<u32>,
) -> Event {
    let event = match *phase {
        Phase::Firing { tick, limit } => {
            power.pending = false;
            // Advance beamTime before asking for a pulse. On the first tick
            // beyond its limit, the release ends without another shot.
            let next = tick + advance;
            if next > limit {
                power.charge = 0;
                *phase = Phase::Idle;
                Event::Finish
            } else {
                power.charge = CHARGE_MAX;
                *phase = Phase::Firing { tick: next, limit };
                if next.is_multiple_of(3) {
                    Event::Pulse
                } else {
                    Event::None
                }
            }
        }
        Phase::Prep(frame) if power.pending && can_prepare => {
            power.spikes = (power.spikes + SPIKE_STEP).min(1.);
            if frame >= WINDUP_FRAMES {
                if let Some(draw) = limit_draw().filter(|r| *r < BEAM_TICK_SPAN) {
                    *phase = Phase::Firing {
                        tick: 0,
                        limit: MIN_BEAM_TICKS + u16::try_from(draw).unwrap_or_default(),
                    };
                    Event::Fire
                } else {
                    Event::None
                }
            } else {
                *phase = Phase::Prep(frame + 1);
                Event::None
            }
        }
        _ if power.pending && can_prepare && power.charge == CHARGE_MAX => {
            let event = if power.spikes >= SPIKE_READY && !cannot_prepare {
                *phase = Phase::Prep(1);
                Event::Prepare
            } else {
                Event::None
            };
            power.spikes = (power.spikes + SPIKE_STEP).min(1.);
            event
        }
        _ => {
            power.pending = false;
            power.spikes = (power.spikes - SPIKE_RELEASE).max(0.);
            *phase = Phase::Idle;
            Event::None
        }
    };
    power.charge = power.charge.saturating_add(1).min(CHARGE_MAX);
    event
}

const DATA: &str = "alexscaves:tremorzilla_beam";
const ACTION: &str = "alexscaves:tremorzilla_beam";
const DAMAGE: &str = crate::release_damage_keys::TREMORZILLA_BEAM;
const REACH: f64 = 100.;
const RADIUS: f64 = 6.;
const STEP: f64 = 7.5;
const BODY_ORIGIN: f64 = 7.5;
const ADVANCEMENT_THRESHOLD: u32 = 20;
const KILL_BEAM_TRIGGER: &str = "alexscaves:tremorzilla_kill_beam";
const STUNNED: &str = "alexscaves:stunned";
const START: &str = "alexscaves:tremorzilla_beam_start";
const END: &str = "alexscaves:tremorzilla_beam_end";
const CHARGE_STEP: &str = "alexscaves:tremorzilla_charge_normal";
const CHARGE_COMPLETE: &str = "alexscaves:tremorzilla_charge_complete";

type Pos = [f64; 3];
use super::{Key, combat, terrain};

#[derive(Default)]
struct Active {
    phase: Phase,
    advanced: Option<i64>,
    aim: Option<Pos>,
    enemy_kills: u32,
    break_reach: f32,
    missing_target_ticks: u16,
    charge_sound_cooldown: u8,
}

static BODY: LazyLock<Mutex<HashMap<Key, Active>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn read(mob: Entity<'_>) -> Power {
    mob.data(DATA)
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<Power>(bytes).ok())
        .unwrap_or_default()
        .saturated()
}

fn write(mob: Entity<'_>, power: Power) -> bool {
    fastnbt::to_bytes(&power).is_ok_and(|bytes| mob.set_data(DATA, &bytes))
}

pub(super) fn request_autonomous(mob: Entity<'_>, key: Key) -> bool {
    let mut power = read(mob);
    if power.charge != CHARGE_MAX || power.pending || has_animation(key) {
        return false;
    }
    let Ok(api) = mobs::require() else {
        return false;
    };
    if mob.combat_random_int(100) != Some(0)
        || api.age(mob).is_none_or(|age| age < 0)
        || api.ordered_to_sit(mob)
    {
        return false;
    }
    arm(&mut power, Phase::Idle, false) && write(mob, power)
}

pub(super) fn pending(mob: Entity<'_>) -> bool {
    read(mob).pending
}

pub(super) fn is_sounding(mob: Entity<'_>) -> bool {
    let power = read(mob);
    // Siren lookup supplies a still-present entity, including a dying body.
    power.charge == CHARGE_MAX && power.spikes > 0.
}

fn charge_cue(power: Power, cooldown: &mut u8) -> Option<(&'static str, f32)> {
    if !power.pending || power.charge != CHARGE_MAX {
        return None;
    }
    let progress = power.spikes * 6.;
    let band = progress.floor() + f64::from(progress.fract()).powi(5) as f32;
    let cue = if *cooldown == 0 && band <= 5. && (band - SPIKE_STEP).floor() != band.floor() {
        *cooldown = 19;
        let sound = if band > 4. {
            CHARGE_COMPLETE
        } else {
            CHARGE_STEP
        };
        Some((sound, 0.7 + power.spikes * 0.7))
    } else {
        None
    };
    *cooldown = cooldown.saturating_sub(1);
    cue
}

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::ClipColliders)?;
    terrain::require(content)?;
    let ents = entities::require()?;
    ents.require_extension(EntitiesExtension::Data)?;
    ents.require_extension(EntitiesExtension::Carriers)?;
    ents.require_extension(EntitiesExtension::Player)?;
    ents.require_extension(EntitiesExtension::EnemyClass)?;
    mobs::require()?.require_extension(mobs::MobsExtension::CriterionTriggers)?;
    player_actions::require()?;
    effects::require()?.require_entity_sound()
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_criterion_trigger(reg, KILL_BEAM_TRIGGER)?;
    player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            reg,
            ACTION,
            "key.special_ability",
            "key.keyboard.g",
            ACTION_PRESSED,
            on_action,
        )
}

fn on_action(world: World<'_>, player: Entity<'_>, _: &str, phase: u8) {
    if phase != ACTION_PRESSED {
        return;
    }
    let (Some(id), Ok(es), Ok(api)) = (player.vehicle(), entities::require(), mobs::require())
    else {
        return;
    };
    es.with_entity(world, id, |mob| {
        if api.kind(mob) == Some(crate::atlatitan::ID) {
            crate::atlatitan::stomp::on_action(world, mob, player, api);
            return;
        }
        let (Some(view), Some((key, t, _))) = (
            combat::controlling(mob, player),
            super::location(world, mob, api),
        ) else {
            return;
        };
        let blocked = combat::melee_in_progress(key, t) || super::chewing(key, mob);
        let lock = BODY.lock().unwrap_or_else(PoisonError::into_inner);
        let phase = lock.get(&key).map_or(Phase::Idle, |timer| timer.phase);
        drop(lock);
        let mut power = read(mob);
        if arm(&mut power, phase, blocked) && write(mob, power) {
            mob.change(&EntityChange {
                mask: SET_BODY_YAW | SET_HEAD_YAW | SET_YAW,
                yaw: view.head_yaw,
                head_yaw: view.head_yaw,
                body_yaw: view.head_yaw,
                ..Default::default()
            });
        }
    });
}

pub(super) fn has_animation(key: Key) -> bool {
    BODY.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .is_some_and(|body| body.phase.committed())
}

pub(super) fn is_firing(key: Key) -> bool {
    BODY.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .is_some_and(|body| matches!(body.phase, Phase::Firing { .. }))
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>, key: Key, now: i64) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        BODY.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        return;
    }
    let (Ok(api), Ok(es), Ok(fx), Some(view)) = (
        mobs::require(),
        entities::require(),
        effects::require(),
        mob.view(),
    ) else {
        return;
    };
    let old = read(mob);
    let mut power = old;
    let melee = combat::melee_in_progress(key, now) || super::chewing(key, mob);
    let passengers = api.passengers(mob);
    let rider = passengers.first().and_then(|&id| {
        es.with_entity(world, id, |player| combat::controlling(mob, player))
            .flatten()
    });
    let quarry = target(world, mob);
    let advance = firing_advance(!passengers.is_empty(), view.position, quarry);
    let stunned = fx.has_effect(mob, STUNNED) == Some(true);
    let (event, aim, prior_kills, sweep, cue) = {
        let mut lock = BODY.lock().unwrap_or_else(PoisonError::into_inner);
        if now.rem_euclid(32) == 0 {
            lock.retain(|&(dimension, _, _), action| {
                dimension != key.0 || action.advanced.is_some_and(|t| now.saturating_sub(t) <= 32)
            });
        }
        if old.pending || lock.contains_key(&key) {
            let state = lock.entry(key).or_default();
            if state.advanced == Some(now) {
                return;
            }
            if state
                .advanced
                .is_some_and(|t| now.saturating_sub(t) > 2 || now < t)
            {
                *state = Active::default();
            }
            state.advanced = Some(now);
            state.missing_target_ticks = if quarry.is_some() {
                0
            } else {
                state.missing_target_ticks.saturating_add(1)
            };
            let can_prepare =
                rider.is_some() || (!api.ordered_to_sit(mob) && state.missing_target_ticks <= 100);
            let event = step(
                &mut power,
                &mut state.phase,
                can_prepare,
                stunned || melee,
                advance,
                || {
                    mob.combat_random_int(BEAM_TICK_SPAN as i32)
                        .and_then(|draw| u32::try_from(draw).ok())
                },
            );
            if event == Event::Fire {
                state.enemy_kills = 0;
                state.break_reach = REACH as f32;
                state.aim = initial_aim(mob, view, rider.is_some(), quarry);
            }
            let pulse_tick = match state.phase {
                Phase::Firing { tick, limit } => {
                    if event != Event::Fire && !stunned {
                        state.aim = Some(track_aim(
                            state.aim.unwrap_or(view.position),
                            view,
                            rider,
                            quarry,
                            mob.age().unwrap_or_default(),
                            tick,
                            limit,
                        ));
                    }
                    tick
                }
                _ => 0,
            };
            let aim = state.aim;
            let kills = state.enemy_kills;
            let sweep = Sweep {
                tick: pulse_tick,
                reach: state.break_reach,
            };
            let cue = charge_cue(power, &mut state.charge_sound_cooldown);
            if !state.phase.committed() && !power.pending {
                lock.remove(&key);
            }
            (event, aim, kills, sweep, cue)
        } else {
            // No rider action or active projectile lives in the normal
            // recharge path. Saturated idle adults do not rewrite state.
            power.charge = (power.charge + 1).min(CHARGE_MAX);
            power.spikes = (power.spikes - SPIKE_RELEASE).max(0.);
            (
                Event::None,
                None,
                0,
                Sweep {
                    tick: 0,
                    reach: REACH as f32,
                },
                None,
            )
        }
    };
    if old != power && !write(mob, power) {
        return;
    }
    if power.pending
        && power.charge == CHARGE_MAX
        && mob
            .age()
            .is_some_and(|age| (i64::from(age) + i64::from(mob.id())) % 10 == 0)
    {
        crate::nuclear_siren::remote_tremorzilla(world, mob);
    }
    match event {
        Event::Prepare => {
            fx.play_entity_sound(world, mob.id(), START, SOUND_NEUTRAL, 8., 1.);
        }
        Event::Finish => {
            if prior_kills > ADVANCEMENT_THRESHOLD {
                for id in api.passengers(mob) {
                    es.with_entity(world, id, |passenger| {
                        if passenger.as_player().is_some() {
                            api.fire_criterion_trigger(passenger, KILL_BEAM_TRIGGER, "{}");
                        }
                    });
                }
            }
            fx.play_entity_sound(world, mob.id(), END, SOUND_NEUTRAL, 8., 1.);
        }
        Event::Pulse if !stunned => {
            if let Some(aim) = aim {
                let (killed, reach) = pulse(world, mob, view, aim, sweep);
                if let Some(state) = BODY
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_mut(&key)
                    && state.advanced == Some(now)
                {
                    state.enemy_kills = state.enemy_kills.saturating_add(killed);
                    state.break_reach = reach;
                }
            }
        }
        Event::None | Event::Fire | Event::Pulse => {}
    }
    if let Some((sound, pitch)) = cue {
        fx.play_entity_sound(world, mob.id(), sound, SOUND_NEUTRAL, 8., pitch);
    }
}

fn direction(view: EntityView) -> Pos {
    let (sin_yaw, cos_yaw) = f64::from(view.head_yaw.to_radians()).sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(view.pitch.to_radians()).sin_cos();
    [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch]
}

fn muzzle(view: EntityView) -> Pos {
    let [x, y, z] = view.position;
    [x, y + BODY_ORIGIN, z]
}

fn toward(from: Pos, unit: Pos, distance: f64) -> Pos {
    std::array::from_fn(|axis| from[axis] + unit[axis] * distance)
}

fn distance_sq(a: Pos, b: Pos) -> f64 {
    (0..3).map(|axis| (a[axis] - b[axis]).powi(2)).sum()
}

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub feet: Pos,
    pub eye: Pos,
    pub width: f64,
    kaiju: bool,
}

pub(super) fn target(world: World<'_>, mob: Entity<'_>) -> Option<Target> {
    let id = mob_ai::require().ok()?.target(mob)?;
    entities::require().ok()?.with_entity(world, id, |target| {
        if target.flags() & ENTITY_ALIVE == 0 {
            return None;
        }
        let feet = target.view()?.position;
        let bounds = target.body()?;
        Some(Target {
            feet,
            eye: [feet[0], feet[1] + target.eye_height()?, feet[2]],
            width: bounds.max[0] - bounds.min[0],
            kaiju: combat::is_kaiju(crate::mob_catalog::logical_entity_id(target)),
        })
    })?
}

fn firing_advance(vehicle: bool, from: Pos, target: Option<Target>) -> u16 {
    if vehicle {
        1
    } else {
        match target {
            None => 3,
            Some(target) if (distance_sq(target.feet, from).sqrt() as f32) > 100. => 8,
            Some(_) => 1,
        }
    }
}

fn add(a: Pos, b: Pos) -> Pos {
    std::array::from_fn(|axis| a[axis] + b[axis])
}

fn rotate_y([x, y, z]: Pos, yaw: f32) -> Pos {
    let (sin, cos) = f64::from((-yaw).to_radians()).sin_cos();
    [x * cos + z * sin, y, z * cos - x * sin]
}

fn initial_aim(
    mob: Entity<'_>,
    view: EntityView,
    mounted: bool,
    target: Option<Target>,
) -> Option<Pos> {
    let source = muzzle(view);
    if let Some(target) = target {
        let x = -100. + mob.combat_random_float()? * 200.;
        let z = 15. + mob.combat_random_float()? * 15.;
        let heading = view.body_yaw - 50. + mob.combat_random_float()? * 100.;
        let origin = if target.kaiju {
            target.eye
        } else {
            target.feet
        };
        Some(add(
            origin,
            rotate_y([f64::from(x), 0., f64::from(z)], heading),
        ))
    } else if mounted {
        Some(add(source, rotate_y([0., 0., 10.], view.body_yaw)))
    } else {
        let y = if mob.combat_random_int(2)? == 0 {
            100.
        } else {
            20.
        };
        Some(add(source, rotate_y([0., y, 6.], view.body_yaw)))
    }
}

fn track_aim(
    previous: Pos,
    view: EntityView,
    rider: Option<EntityView>,
    target: Option<Target>,
    age: i32,
    tick: u16,
    limit: u16,
) -> Pos {
    let source = muzzle(view);
    let (desired, blend) = if let Some(rider) = rider {
        (toward(source, direction(rider), REACH), f64::from(0.2_f32))
    } else if let Some(target) = target {
        let progress = f32::from(tick) / f32::from(limit);
        let fade = f64::from(1. - progress.min(0.75) / 0.75);
        let (sin, cos) = f64::from(age as f32 * 0.2).sin_cos();
        let orbit = rotate_y([sin * 6. * fade, 0., -cos * 6. * fade], view.body_yaw);
        (add(target.feet, orbit), f64::from(0.1_f32))
    } else {
        let sway = f64::from(age as f32 * 0.1).sin() * 10.;
        let offset = rotate_y([sway, previous[1] - source[1], 6.], view.body_yaw);
        (add(source, offset), f64::from(0.1_f32))
    };
    std::array::from_fn(|axis| previous[axis] + (desired[axis] - previous[axis]) * blend)
}

#[derive(Clone, Copy)]
struct Sweep {
    tick: u16,
    reach: f32,
}

fn sweep_centers(start: Pos, unit: Pos, reach: f32) -> impl Iterator<Item = Pos> {
    // The logical loop advances five while each physical center advances
    // 7.5. Its adjustable bound is independent of the 100-block visual clip.
    (1_u32..)
        .step_by(5)
        .take_while(move |&index| (index as f32) < reach)
        .map(move |index| toward(start, unit, (f64::from(index - 1) / 5. + 1.) * STEP))
}

fn pulse(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    target: Pos,
    sweep: Sweep,
) -> (u32, f32) {
    let start = muzzle(view);
    let length = distance_sq(start, target).sqrt();
    if length <= 0.001 {
        return (0, sweep.reach);
    }
    let unit = std::array::from_fn(|axis| (target[axis] - start[axis]) / length);
    let ray = toward(start, unit, REACH);
    let Some(clip) = world.clip_colliders(start, ray) else {
        return (0, sweep.reach);
    };
    let end = if clip.hit { clip.location.0 } else { ray };
    let clipped_reach = distance_sq(start, end).sqrt();
    let clipped_unit = if clipped_reach > 1.0e-4 {
        std::array::from_fn(|i| (end[i] - start[i]) / clipped_reach)
    } else {
        [0.; 3]
    };
    let (Ok(es), Ok(api), Ok(fx)) = (entities::require(), mobs::require(), effects::require())
    else {
        return (0, sweep.reach);
    };
    let owner = api.pet_owner(mob);
    let grief = terrain::allowed(world, mob);
    let devastating = grief && terrain::devastating();
    let radius = if devastating { 5. } else { 3.75 };
    let mut first_cut = None;
    let mut enemy_kills = 0;
    let mut hit = HashSet::new();
    let mut hit_at = |point: Pos| {
        let lo = point.map(|v| v - RADIUS);
        let hi = point.map(|v| v + RADIUS);
        for id in es.entities_matching(world, lo, hi, mob.id(), ENTITY_NON_LIVING) {
            if hit.contains(&id) {
                continue;
            }
            es.with_entity(world, id, |other| {
                let (Some(other_view), Some(body)) = (other.view(), other.body()) else {
                    return;
                };
                let kind = crate::mob_catalog::logical_entity_id(other);
                if other.flags() & ENTITY_ALIVE == 0
                    || kind == super::ID
                    || api.game_mode(other) == Some(3)
                    || combat::protected(world, es, api, mob, other, kind, owner)
                {
                    return;
                }
                let feet = other_view.position;
                let target = [feet[0], (body.min[1] + body.max[1]) * 0.5, feet[2]];
                if distance_sq(point, feet) > RADIUS * RADIUS
                    || !world
                        .clip_colliders(point, target)
                        .is_some_and(|hit| !hit.hit)
                {
                    return;
                }
                let strength = if combat::is_kaiju(kind) {
                    1. - mob
                        .attribute_value("minecraft:knockback_resistance")
                        .unwrap_or(1.)
                } else {
                    1.
                };
                if other.hurt_by(mob.id(), DAMAGE, 20.) != Some(true) {
                    return;
                }
                hit.insert(id);
                if crate::mob_catalog::released_enemy(other, kind)
                    && api.health(other).is_some_and(|(health, _)| health <= 0.)
                {
                    enemy_kills += 1;
                }
                if let Some(motion) = combat::knockback(view, feet, strength) {
                    other.change(&EntityChange {
                        mask: SET_MOTION,
                        motion,
                        ..Default::default()
                    });
                }
                other.add_effect(crate::radiation::IRRADIATED, 6000, 2, false, true);
            });
        }
    };
    let particles = |point| {
        fx.particles(
            world,
            "minecraft:electric_spark",
            point,
            [0.2, 0.2, 0.2],
            0.01,
            3,
        );
    };
    for point in sweep_centers(start, clipped_unit, sweep.reach) {
        if grief && first_cut.is_none() && terrain::cut(world, mob, point, radius) {
            first_cut = Some(distance_sq(start, point).sqrt() as f32);
        }
        hit_at(point);
        if distance_sq(start, point) <= clipped_reach * clipped_reach {
            particles(point);
        }
    }
    hit_at(end);
    if devastating && sweep.tick.is_multiple_of(6) {
        terrain::cut(world, mob, end, 4.);
    }
    particles(end);
    let reach = first_cut.map_or(sweep.reach, |distance| distance.max(sweep.reach - 5.));
    (enemy_kills, reach)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_takes_one_thousand_loaded_ticks_before_admission() {
        let mut power = Power::default();
        let mut phase = Phase::Idle;
        for _ in 0..999 {
            assert_eq!(
                step(&mut power, &mut phase, true, false, 1, || None),
                Event::None
            );
        }
        assert!(!arm(&mut power, phase, false));
        step(&mut power, &mut phase, true, false, 1, || None);
        assert!(!arm(&mut power, phase, true));
        assert!(arm(&mut power, phase, false));
        assert!(!arm(&mut power, phase, false));
    }

    #[test]
    fn windup_and_firing_are_distinct_and_recharge_starts_after_the_last_frame() {
        let mut power = Power {
            charge: CHARGE_MAX,
            spikes: SPIKE_READY,
            pending: false,
        };
        let mut phase = Phase::Idle;
        assert!(arm(&mut power, phase, false));
        assert_eq!(
            step(&mut power, &mut phase, true, true, 1, || None),
            Event::None
        );
        assert_eq!(
            step(&mut power, &mut phase, true, false, 1, || None),
            Event::Prepare
        );
        for _ in 0..15 {
            assert_eq!(
                step(&mut power, &mut phase, true, false, 1, || None),
                Event::None
            );
        }
        assert_eq!(
            step(&mut power, &mut phase, true, false, 1, || Some(149)),
            Event::Fire
        );
        for tick in 1_u16..=249 {
            let expect = if tick.is_multiple_of(3) {
                Event::Pulse
            } else {
                Event::None
            };
            assert_eq!(
                step(&mut power, &mut phase, true, false, 1, || None),
                expect
            );
        }
        assert_eq!(
            step(&mut power, &mut phase, true, false, 1, || None),
            Event::Finish
        );
        assert_eq!(power.charge, 1);
        assert!(!arm(&mut power, phase, false));
    }

    #[test]
    fn firing_outlives_the_rider_and_uses_the_original_target_clock() {
        let mut power = Power {
            charge: CHARGE_MAX,
            spikes: 1.,
            pending: false,
        };
        let mut phase = Phase::Firing {
            tick: 96,
            limit: 100,
        };
        let distant = Target {
            feet: [101., 0., 0.],
            eye: [101., 1., 0.],
            width: 1.,
            kaiju: false,
        };
        assert_eq!(firing_advance(true, [0.; 3], None), 1);
        assert_eq!(firing_advance(false, [0.; 3], None), 3);
        assert_eq!(firing_advance(false, [0.; 3], Some(distant)), 8);
        assert_eq!(firing_advance(false, [1., 0., 0.], Some(distant)), 1);
        assert_eq!(
            step(&mut power, &mut phase, false, false, 3, || None),
            Event::Pulse
        );
        assert_eq!(
            phase,
            Phase::Firing {
                tick: 99,
                limit: 100
            }
        );
        assert_eq!(power.charge, CHARGE_MAX);
        assert_eq!(
            step(&mut power, &mut phase, false, false, 3, || None),
            Event::Finish
        );
    }

    #[test]
    fn living_samples_continue_past_the_separate_visual_endpoint() {
        let points = sweep_centers([0.; 3], [1., 0., 0.], REACH as f32)
            .chain([[35., 0., 0.]])
            .collect::<Vec<_>>();
        assert_eq!(points.len(), 21);
        assert_eq!(points[0], [7.5, 0., 0.]);
        assert_eq!(points[19], [150., 0., 0.]);
        assert_eq!(points[20], [35., 0., 0.]);
        assert_eq!(sweep_centers([0.; 3], [1., 0., 0.], 6.).count(), 1);
        assert_eq!(sweep_centers([0.; 3], [1., 0., 0.], 7.5).count(), 2);
    }

    #[test]
    fn saved_charge_and_pending_request_only_serialize_original_cold_state() {
        let power = Power {
            charge: 900,
            spikes: 0.25,
            pending: true,
        };
        let read: Power = fastnbt::from_bytes(&fastnbt::to_bytes(&power).unwrap()).unwrap();
        assert_eq!(read.saturated(), power);
        assert_eq!(Phase::default(), Phase::Idle);
        assert_eq!(
            Power {
                charge: 1100,
                spikes: f32::NAN,
                pending: false
            }
            .saturated()
            .spikes,
            0.
        );
    }
}

//! Paid, temporary Atlatitan riding from the Alex's Caves 2.0.2 release.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{ENTITY_ALIVE, ENTITY_PLAYER, EntityChange, SET_BODY_YAW, SET_YAW},
    content::{Content, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    mob_ai, mobs,
};

pub(crate) mod stomp;

pub(crate) const ID: &str = "alexscaves:atlatitan";
const SALAD: &str = "alexscaves:serene_salad";
const RIDE_TIME: &str = "alexscaves:atlatitan_rideable_time";
const SALAD_TICKS: u32 = 12_000;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    let entities = entities::require()?;
    entities.require_opaque_data()?;
    for ext in [
        EntitiesExtension::CollisionBox,
        EntitiesExtension::MobGeometry,
        EntitiesExtension::RidingQueries,
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::CombatEffects,
    ] {
        entities.require_extension(ext)?;
    }
    interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
    mobs::require_lifecycle()?;
    let mobs = mobs::require()?;
    for ext in [
        mobs::MobsExtension::Taming,
        mobs::MobsExtension::AgeAndBreeding,
        mobs::MobsExtension::PetsSeats,
    ] {
        mobs.require_extension(ext)?;
    }
    mob_ai::require_steering()?;
    stomp::require(content)
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    stomp::register(reg)?;
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(
            reg,
            ID,
            0,
            Some(crate::mob_catalog::tick),
            Some(crate::mob_catalog::travel),
        )
}

fn rideable(mob: Entity<'_>) -> u32 {
    mob.opaque_data(RIDE_TIME)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes.as_slice()).ok())
        .map_or(0, |bytes| u32::from_le_bytes(bytes).min(SALAD_TICKS))
}

pub(crate) const fn released_scale(baby: bool) -> f32 {
    if baby { 0.15 } else { 1.0 }
}

fn age_dimensions(adult: [f32; 3], baby: bool) -> [f32; 3] {
    adult.map(|value| value * released_scale(baby))
}

pub(crate) fn refresh_age_geometry(mob: Entity<'_>) {
    let (Ok(api), Some(body), Some(eyes), Some(scale)) = (
        mobs::require(),
        mob.body(),
        mob.eye_height(),
        mob.attribute_value("minecraft:scale"),
    ) else {
        return;
    };
    let (Some(age), Some(species)) = (
        api.age(mob),
        crate::release_entities::SPECIES
            .iter()
            .find(|row| row.mob.id == ID),
    ) else {
        return;
    };
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let desired = age_dimensions(species.dimensions, age < 0);
    let measured = [
        body.max[0] - body.min[0],
        body.max[1] - body.min[1],
        eyes,
    ];
    if measured
        .into_iter()
        .zip(desired)
        .any(|(actual, base)| (actual - f64::from(base) * scale).abs() > 1e-4)
    {
        // Native Ravager has no juvenile geometry. Keep the actual size in
        // the owned carrier body, leaving the ordinary scale attribute intact.
        // This also restores the adult dimensions upon genuine ageing.
        mob.set_mob_dimensions(desired);
    }
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    stomp::tick(world, mob);
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    refresh_age_geometry(mob);
    let ticks = rideable(mob);
    if ticks != 0 {
        mob.set_opaque_data(RIDE_TIME, &(ticks - 1).to_le_bytes());
    }
    if mob.age().is_some_and(|age| age > 0 && age % 100 == 0)
        && let Ok(api) = mobs::require()
        && api.health(mob).is_some_and(|(now, max)| now < max)
    {
        api.heal(mob, 2.0);
    }
}

#[derive(serde::Deserialize)]
struct Held {
    id: String,
}

pub(crate) fn interact(ctx: &mut UseMob<'_>) -> UseResult {
    let (Ok(api), Some(mob), Some(player)) = (mobs::require(), ctx.mob, ctx.player) else {
        return UseResult::Fail;
    };
    if mob.flags() & ENTITY_ALIVE == 0 {
        return UseResult::Fail;
    }
    let held = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Held>(&bytes).ok());
    let item = held.as_ref().map_or("", |held| held.id.as_str());
    let adult = api.age(mob).is_some_and(|age| age >= 0);
    if item == SALAD && adult {
        if ctx.stack.count() == 0 || !mob.set_opaque_data(RIDE_TIME, &SALAD_TICKS.to_le_bytes()) {
            return UseResult::Fail;
        }
        if !ctx.creative {
            // Atlatitan's released direct feeding consumes the stack. The
            // crafting-remainder branch only attempts to spawn an empty stack.
            ctx.stack.shrink(1);
        }
        return UseResult::Success;
    }
    let base = crate::pet_commands::feed(ctx);
    if !matches!(base, UseResult::Pass) || !adult || rideable(mob) == 0 {
        return base;
    }
    // The temporary permission belongs to the mount, not to the person who
    // paid for it. A real occupant always wins over a second click.
    if !api.passengers(mob).is_empty() || player.vehicle().is_some() {
        return UseResult::Fail;
    }
    if set_seat(api, mob) && player.start_riding(mob.id(), false) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

fn set_seat(api: mobs::Mobs, mob: Entity<'_>) -> bool {
    let (Some(body), Some(view)) = (mob.body(), mob.view()) else {
        return false;
    };
    let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
    let height = body.max[1] - view.position[1];
    // The release offsets the seated rider half a block forward and above
    // the base riding surface. Citadel's leg-solver and stomp pose are separate.
    api.set_seat_offset(mob, 0, [-sin * 0.5, height * 0.75 + 0.5, cos * 0.5])
}

pub(crate) fn travel(world: World<'_>, mob: Entity<'_>, _: [f64; 3]) -> Option<[f64; 3]> {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return None;
    }
    let api = mobs::require().ok()?;
    let passenger = *api.passengers(mob).first()?;
    let (input, pose) = entities::require()
        .ok()?
        .with_entity(world, passenger, |rider| {
            let pose = rider.view()?;
            if pose.kind & ENTITY_PLAYER == 0 || rider.vehicle() != Some(mob.id()) {
                return None;
            }
            Some((rider.body()?.input, pose))
        })??;
    let moving = input[0] != 0. || input[2] != 0.;
    let speed = mob.attribute_value("minecraft:movement_speed")? as f32;
    let stride = stride(world, api, mob, moving)?;
    if !mob_ai::require_steering()
        .ok()?
        .set_speed(mob, speed * stride)
    {
        return None;
    }
    if let Ok(ai) = mob_ai::require() {
        ai.stop(mob);
        if moving {
            ai.set_target(world, mob, None);
        }
    }
    if moving {
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW,
            yaw: pose.yaw,
            body_yaw: pose.yaw,
            ..Default::default()
        });
        mob.set_pitch(pose.pitch * 0.25);
        set_seat(api, mob);
    }
    // Expiry refuses a new rider. It cannot eject someone already controlling
    // the mount; the release's controlling-passenger method has no timer check.
    // Atlatitan's leg pulse scales its ridden speed, not the direction or the
    // sideways/forward ratio. Keep real gravity and native collision checks.
    mob.set_step_height(f64::from(3.2_f32));
    Some(steering(input))
}

#[derive(Default)]
struct WalkCycle {
    position: f32,
    speed: f32,
    tick: Option<i64>,
}

impl WalkCycle {
    fn sample(&self, stride: f32) -> f32 {
        let phase = f64::from(self.position * 0.05 * 2.0);
        (phase - std::f64::consts::PI * f64::from(stride))
            .cos()
            .abs() as f32
    }

    fn advance(&mut self, now: i64, walking: bool) -> f32 {
        if self.tick != Some(now) {
            if self.tick.is_some_and(|last| now.saturating_sub(last) > 40) {
                // This pose is transient in the release, not saved on a mount.
                *self = Self::default();
            }
            if walking {
                self.position += self.speed;
                self.speed = (self.speed + 0.1).min(1.0);
            } else {
                self.position += (self.sample(0.333) - 0.05).max(0.0).min(self.speed);
                self.speed = (self.speed - 0.025).max(0.0);
            }
            self.tick = Some(now);
        }
        if walking {
            (self.sample(0.66) - 0.65).max(0.0) / (1.0 - 0.65)
        } else {
            0.0
        }
    }
}

type CycleKey = (&'static str, [u8; 16]);

fn stride(world: World<'_>, api: mobs::Mobs, mob: Entity<'_>, moving: bool) -> Option<f32> {
    static CYCLES: OnceLock<Mutex<HashMap<CycleKey, WalkCycle>>> = OnceLock::new();
    let now = world.game_time()?;
    let key = (world.dimension_id()?, api.uuid(mob)?);
    let mut cycles = CYCLES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if now % 128 == 0 {
        cycles.retain(|(dimension, _), cycle| {
            *dimension != key.0
                || cycle
                    .tick
                    .is_some_and(|tick| now.saturating_sub(tick) < 128)
        });
    }
    Some(cycles.entry(key).or_default().advance(now, moving))
}

fn steering(input: [f64; 3]) -> [f64; 3] {
    let sideways = input[0] as f32 * 0.35;
    let mut forward = input[2] as f32 * 0.8;
    if forward < 0. {
        forward *= 0.5;
    }
    [sideways, 0., forward].map(f64::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_juvenile_geometry_scales_the_registered_body() {
        let adult = [5.0, 8.0, 6.8];
        assert_eq!(age_dimensions(adult, false), adult);
        let young = age_dimensions(adult, true);
        for (actual, expected) in young.into_iter().zip([0.75, 1.2, 1.02]) {
            assert!((actual - expected).abs() < 1e-5);
        }
    }

    #[test]
    fn steering_uses_released_ground_axes_and_halves_reverse() {
        assert_eq!(steering([1., 7., 1.]), [0.35_f32, 0., 0.8].map(f64::from));
        assert_eq!(
            steering([-1., 7., -1.]),
            [-0.35_f32, 0., -0.4].map(f64::from)
        );
        assert_eq!(steering([0.; 3]), [0.; 3]);
    }

    #[test]
    fn ridden_leg_cycle_has_waits_and_pulses_and_does_not_advance_twice() {
        let mut cycle = WalkCycle::default();
        let gait = (1..100)
            .map(|tick| {
                let speed = cycle.advance(tick, true);
                assert_eq!(cycle.advance(tick, true), speed);
                speed
            })
            .collect::<Vec<_>>();
        assert_eq!(gait[0], 0.0);
        assert!(gait.iter().any(|speed| *speed > 0.95));
        assert!(gait.contains(&0.0));
        assert_eq!(cycle.advance(100, false), 0.0);
    }
}

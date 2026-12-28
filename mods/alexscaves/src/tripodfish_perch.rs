//! Native Tripodfish bottom-perching cycle from the pinned 2.0.2 release.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity, EntityChange, SET_MOTION},
    mob_ai::{self, Goal, MobAiExtension, StatefulGoal, goal_control},
    tags,
};

const ID: &str = "alexscaves:tripodfish";
const SWIMMING: [f32; 3] = [0.95, 0.5, 0.425];
const STANDING: [f32; 3] = [0.95, 1.5, 1.275];

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for ext in [
        WorldExtension::FluidId,
        WorldExtension::ClipColliders,
        WorldExtension::Random,
        WorldExtension::GameTime,
        WorldExtension::Dimension,
        WorldExtension::DimensionMinimumY,
    ] {
        content.require_extension(ext)?;
    }
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    entities::require()?.require_extension(EntitiesExtension::DamageAccepted)?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    mob_ai::require_stateful_goals()?;
    tags::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(registry, ID)?;
    entities::require().map_err(missing)?.on_damage_accepted(
        registry,
        ID,
        crate::mob_catalog::accepted_hurt,
    )?;
    ai.configure_navigator(registry, ID, abi::MobNavigator::Swimming)?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Perch>(
            registry,
            &Goal {
                kind: ID,
                key: 0xe54a_89d5_ab4d_0950,
                priority: 2,
                controls: goal_control::MOVE,
            },
        )
}

fn tagged_water(world: World<'_>, pos: Pos) -> Option<bool> {
    let tags = tags::require().ok()?;
    world.with_fluid_id(pos, |id| tags.contains("fluid", "minecraft:water", id))
}

fn water(world: World<'_>, pos: Pos) -> bool {
    tagged_water(world, pos) == Some(true)
}

fn destination(world: World<'_>, start: [f64; 3], bottom: bool) -> Option<[f64; 3]> {
    let origin = Pos::from_coords(start);
    let min_y = world.min_y()?;
    let mut water_cell = None;
    for _ in 0..15 {
        let sampled = Pos {
            x: origin.x.saturating_add(world.random_int(20)? - 10),
            y: origin.y.saturating_add(world.random_int(20)? - 10),
            z: origin.z.saturating_add(world.random_int(20)? - 10),
        };
        if sampled.y > min_y && water(world, sampled) {
            water_cell = Some(sampled);
        }
    }
    let mut base = water_cell?;
    while base.y > min_y.saturating_add(1) && water(world, lower(base)) {
        base = lower(base);
    }
    if bottom {
        let support = lower(base);
        let state = world.block_state(support)?;
        let dry_or_water =
            world.with_fluid_id(support, |id| id == "minecraft:empty")? || water(world, support);
        if state == crate::CONTENT.get()?.state("minecraft:air")? || !dry_or_water {
            return None;
        }
    }
    let lift = if bottom { 1 } else { 3 + world.random_int(3)? };
    let mut cell = Pos {
        y: base.y.saturating_add(lift),
        ..base
    };
    while cell.y > base.y && !water(world, cell) {
        cell = lower(cell);
    }
    let at = cell.center();
    world.clip_colliders(start, at).filter(|hit| !hit.hit)?;
    Some(at)
}

fn lower(pos: Pos) -> Pos {
    Pos {
        y: pos.y.saturating_sub(1),
        ..pos
    }
}

fn near_bottom(world: World<'_>, at: [f64; 3]) -> bool {
    let Some(min_y) = world.min_y() else {
        return false;
    };
    let mut cell = Pos::from_coords(at);
    // Count the contiguous tagged water *down from the current feet*. Air around
    // the top of the standing body is not a reason to refuse a perch.
    for _ in 0..2 {
        if cell.y <= min_y {
            return true;
        }
        match tagged_water(world, cell) {
            Some(true) => cell = lower(cell),
            Some(false) => return true,
            None => return false,
        }
    }
    cell.y <= min_y || tagged_water(world, cell) == Some(false)
}

#[derive(Clone, Copy)]
pub(crate) struct SwimAlarm {
    pub(crate) origin: [f64; 3],
    until: i64,
}
type Threats = HashMap<(&'static str, i32), SwimAlarm>;
static FLEE: LazyLock<Mutex<Threats>> = LazyLock::new(Mutex::default);

pub(crate) fn accepted_hit(world: World<'_>, mob: Entity<'_>) {
    let (Some(dim), Some(now), Some(view)) = (world.dimension_id(), world.game_time(), mob.view())
    else {
        return;
    };
    let mut alarms = FLEE.lock().unwrap_or_else(PoisonError::into_inner);
    alarms.retain(|(alarm_dim, _), alarm| *alarm_dim != dim || alarm.until > now);
    if mob.flags() & ENTITY_ALIVE != 0 {
        alarms.insert(
            (dim, mob.id()),
            SwimAlarm {
                origin: Pos::from_coords(view.position).center(),
                until: now.saturating_add(40 + i64::from(world.random_int(40).unwrap_or(0))),
            },
        );
    } else {
        alarms.remove(&(dim, mob.id()));
    }
}

pub(crate) fn swim_alarm(world: World<'_>, mob: Entity<'_>) -> Option<SwimAlarm> {
    let key = (world.dimension_id()?, mob.id());
    let now = world.game_time()?;
    let mut alarms = FLEE.lock().unwrap_or_else(PoisonError::into_inner);
    let alarm = alarms.get(&key).copied()?;
    if alarm.until > now {
        Some(alarm)
    } else {
        alarms.remove(&key);
        None
    }
}

pub(crate) fn dist_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}
pub(crate) fn flee_target(world: World<'_>, at: [f64; 3], origin: [f64; 3]) -> Option<[f64; 3]> {
    let mut best = None;
    let mut score = dist_sq(at, origin);
    for _ in 0..10 {
        let offset = [
            world.random_int(33)? - 16,
            world.random_int(15)? - 7,
            world.random_int(33)? - 16,
        ];
        let raw = std::array::from_fn(|i| at[i] + f64::from(offset[i]));
        let pos = Pos::from_coords(raw);
        let target = pos.center();
        let d = dist_sq(target, origin);
        if d > score
            && water(world, pos)
            && world.clip_colliders(at, target).is_some_and(|hit| !hit.hit)
        {
            score = d;
            best = Some(target);
        }
    }
    best
}

fn preserve_perch(elapsed: i64, length: i64, early_exit: bool) -> bool {
    elapsed < length && !early_exit
}

#[derive(Default)]
struct Perch {
    stand_since: Option<i64>,
    swim_since: Option<i64>,
    stand_for: i64,
    flee_to: Option<[f64; 3]>,
    path: Option<([f64; 3], bool)>,
}

impl Perch {
    fn try_wander(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        ai: mob_ai::MobAi,
        start: [f64; 3],
        wants_perch: bool,
    ) -> bool {
        let Some(at) = destination(world, start, wants_perch) else {
            return false;
        };
        if self.stand_since.is_some() {
            if !mob.set_mob_dimensions(SWIMMING) {
                return false;
            }
            self.stand_since = None;
        }
        // The Java goal starts once it finds a candidate even if navigation
        // can't build a path; its stop hook still observes the current depth.
        ai.walk_to(mob, at, 1.0);
        self.path = Some((at, wants_perch));
        true
    }
}

fn zero_motion(mob: Entity<'_>) {
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..Default::default()
    });
}

impl StatefulGoal for Perch {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mob.flags() & ENTITY_ALIVE != 0
    }
    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(now), Some(view), Ok(ai)) = (world.game_time(), mob.view(), mob_ai::require())
        else {
            return;
        };
        let wet = mob.water_contact().is_some_and(|contact| contact.0);
        if !wet {
            if self.stand_since.take().is_some() {
                mob.set_mob_dimensions(SWIMMING);
            }
            self.swim_since = None;
            self.path = None;
            ai.stop(mob);
            return;
        }
        if let Some(alarm) = swim_alarm(world, mob) {
            if self.stand_since.take().is_some() {
                mob.set_mob_dimensions(SWIMMING);
                ai.stop(mob);
            }
            self.path = None;
            self.swim_since = Some(now);
            if self.flee_to.is_none_or(|p| dist_sq(view.position, p) < 6.0) || !ai.navigating(mob) {
                self.flee_to = flee_target(world, view.position, alarm.origin);
                if let Some(at) = self.flee_to {
                    ai.walk_to(mob, at, f64::from(1.6_f32));
                }
            }
            return;
        }
        if self.flee_to.take().is_some() {
            ai.stop(mob);
        }
        if let Some(standing) = self.stand_since {
            if preserve_perch(
                now.saturating_sub(standing),
                self.stand_for,
                world.random_int(100) == Some(0),
            ) || !self.try_wander(world, mob, ai, view.position, false)
            {
                ai.stop(mob);
                zero_motion(mob);
                return;
            }
            self.swim_since = Some(now);
            return;
        }
        if let Some((target, wants_perch)) = self.path {
            // The released goal ends when its navigator finishes OR remaining
            // distance reaches three blocks, not when it reaches a snapped floor.
            if ai.navigating(mob) && dist_sq(view.position, target) > 9.0 {
                return;
            }
            self.path = None;
            if wants_perch && near_bottom(world, view.position) && mob.set_mob_dimensions(STANDING)
            {
                ai.stop(mob);
                zero_motion(mob);
                self.stand_since = Some(now);
                self.stand_for = 400 + i64::from(world.random_int(400).unwrap_or(0));
                return;
            }
        }
        let swim = *self.swim_since.get_or_insert(now);
        let wants_perch = now.saturating_sub(swim) > 300 || world.random_int(5) == Some(0);
        self.try_wander(world, mob, ai, view.position, wants_perch);
    }
    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if self.stand_since.take().is_some() {
            mob.set_mob_dimensions(SWIMMING);
        }
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_pose_and_perch_release_boundaries() {
        assert_eq!((SWIMMING[1], STANDING[1]), (0.5, 1.5));
        assert!(preserve_perch(399, 400, false));
        assert!(!preserve_perch(400, 400, false));
        assert!(!preserve_perch(1, 799, true));
    }
}

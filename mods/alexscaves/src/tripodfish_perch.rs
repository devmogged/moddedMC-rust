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

fn water(world: World<'_>, pos: Pos) -> bool {
    world.fluid_id(pos).is_some_and(|id| {
        tags::require().is_ok_and(|api| api.contains("fluid", "minecraft:water", &id))
    })
}

fn destination(world: World<'_>, start: [f64; 3], bottom: bool) -> Option<[f64; 3]> {
    let origin = Pos::from_coords(start);
    let spread = 10 + world.random_int(20)?;
    for _ in 0..15 {
        let p = Pos {
            x: origin
                .x
                .saturating_add(world.random_int(spread)? - spread / 2),
            y: origin
                .y
                .saturating_add(world.random_int(spread)? - spread / 2),
            z: origin
                .z
                .saturating_add(world.random_int(spread)? - spread / 2),
        };
        if !water(world, p) {
            continue;
        }
        let mut at = p.center();
        if bottom {
            let mut end = at;
            end[1] -= 3.0;
            let Some(hit) = world
                .clip_colliders(at, end)
                .filter(|hit| hit.hit && hit.face == 1)
            else {
                continue;
            };
            at[1] = hit.location.0[1] + 0.05;
            let above = [at[0], at[1] + 1.45, at[2]];
            if !water(world, Pos::from_coords(at)) || !water(world, Pos::from_coords(above)) {
                continue;
            }
        }
        if world.clip_colliders(start, at).is_some_and(|hit| !hit.hit) {
            return Some(at);
        }
    }
    None
}

#[derive(Clone, Copy)]
struct Alarm {
    origin: [f64; 3],
    until: i64,
}
type Threats = HashMap<(&'static str, i32), Alarm>;
static FLEE: LazyLock<Mutex<Threats>> = LazyLock::new(Mutex::default);

pub(crate) fn accepted_hit(world: World<'_>, mob: Entity<'_>, _: &str, _: f32, _: f32, _: f32) {
    let (Some(dim), Some(now), Some(view)) = (world.dimension_id(), world.game_time(), mob.view())
    else {
        return;
    };
    let mut alarms = FLEE.lock().unwrap_or_else(PoisonError::into_inner);
    alarms.retain(|_, alarm| alarm.until > now);
    if mob.flags() & ENTITY_ALIVE != 0 {
        alarms.insert(
            (dim, mob.id()),
            Alarm {
                origin: Pos::from_coords(view.position).center(),
                until: now.saturating_add(40 + i64::from(world.random_int(40).unwrap_or(0))),
            },
        );
    } else {
        alarms.remove(&(dim, mob.id()));
    }
}

fn dist_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}
fn flee_target(world: World<'_>, at: [f64; 3], origin: [f64; 3]) -> Option<[f64; 3]> {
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
    path: Option<([f64; 3], bool, i64)>,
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
        let fleeing = world.dimension_id().and_then(|dim| {
            FLEE.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&(dim, mob.id()))
                .copied()
                .filter(|alarm| alarm.until > now)
        });
        if let Some(alarm) = fleeing {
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
            ) {
                ai.stop(mob);
                mob.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: [0.0; 3],
                    ..Default::default()
                });
                return;
            }
            if !mob.set_mob_dimensions(SWIMMING) {
                return;
            }
            self.stand_since = None;
            self.swim_since = Some(now);
        }
        let swim = *self.swim_since.get_or_insert(now);
        if let Some((target, wants_perch, timeout)) = self.path {
            let d2 = target
                .into_iter()
                .zip(view.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>();
            if wants_perch && d2 <= 1.0 {
                ai.stop(mob);
                if mob.set_mob_dimensions(STANDING) {
                    self.stand_since = Some(now);
                    self.stand_for = 400 + i64::from(world.random_int(400).unwrap_or(0));
                }
                self.path = None;
                return;
            }
            if now < timeout && ai.navigating(mob) {
                return;
            }
            self.path = None;
        }
        let wants_perch = now.saturating_sub(swim) > 300 || world.random_int(5) == Some(0);
        if let Some(at) = destination(world, view.position, wants_perch)
            && ai.walk_to(mob, at, 1.0)
        {
            self.path = Some((at, wants_perch, now.saturating_add(120)));
        }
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

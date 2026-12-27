//! Ordinary Vesper ambush and orbit, from VesperEntity and VesperAttackGoal 2.0.2.
mod ambient;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU16, Ordering},
    },
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_BLOCKING, ENTITY_PLAYER, EntityBody, EntityChange, MobNavigator,
        SET_MOTION, SET_YAW, native_target_predicate as predicate,
    },
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAi, MobAiExtension, NativeGoal, StatefulGoal, goal_control},
    mobs::{self, MobMoveTarget},
    worldgen_lookup,
};

use crate::{
    forlorn_spawns::{clear_vesper_roost, vesper_is_roosting},
    mob_catalog::{logical_entity_id, turn},
    underzealot::{GLOOMOTH, VESPER},
};

const SCREAM: &str = "alexscaves:vesper_scream";
const FLAP: &str = "alexscaves:vesper_flap";
const BITE_FRAME: i64 = 8;
const BITE_LENGTH: i64 = 15;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::GameTime,
        WorldExtension::Dimension,
        WorldExtension::Surface,
        WorldExtension::BlockSolid,
        WorldExtension::FluidId,
        WorldExtension::ClipColliders,
    ] {
        content.require_extension(extension)?;
    }
    worldgen_lookup::require()?;
    let es = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::CollisionBox,
        EntitiesExtension::Carriers,
        EntitiesExtension::Players,
        EntitiesExtension::CombatRandom,
    ] {
        es.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    for extension in [
        MobAiExtension::Combat,
        MobAiExtension::VanillaGoals,
        MobAiExtension::RuntimeNavigator,
        MobAiExtension::NavigationQueries,
    ] {
        ai.require_extension(extension)?;
    }
    mob_ai::require_goals()?;

    mob_ai::require_goal_control()?;
    mob_ai::require_stateful_goals()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, VESPER)?;
    ai.configure_navigator(reg, VESPER, MobNavigator::Flying)?;
    if let Ok(policies) = mobs::require_policies() {
        // This released Monster does not inherit the Phantom carrier's light-triggered fire.
        policies.set_daylight_burning(reg, VESPER, false)?;
    }
    let native = mob_ai::require_goals().map_err(missing)?;
    native.add(reg, VESPER, 0, NativeGoal::Swim)?;
    native.add(
        reg,
        VESPER,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    native.add(
        reg,
        VESPER,
        4,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 8.,
        },
    )?;
    native.add(reg, VESPER, 4, NativeGoal::LookAround)?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    goals.add::<Acquire<true>>(
        reg,
        &Goal {
            kind: VESPER,
            key: 0x7665_7370_706c_6179,
            priority: 2,
            controls: goal_control::TARGET,
        },
    )?;
    goals.add::<Acquire<false>>(
        reg,
        &Goal {
            kind: VESPER,
            key: 0x7665_7370_6d6f_7468,
            priority: 3,
            controls: goal_control::TARGET,
        },
    )?;
    goals.add::<Ambush>(
        reg,
        &Goal {
            kind: VESPER,
            key: 0x7665_7370_6269_7465,
            priority: 1,
            controls: goal_control::MOVE,
        },
    )?;
    goals.add::<ambient::Ambient>(
        reg,
        &Goal {
            kind: VESPER,
            key: 0x7665_7370_726f_616d,
            priority: 3,
            controls: goal_control::MOVE,
        },
    )
}

fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| b[i] - a[i])
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    delta(a, b).into_iter().map(|v| v * v).sum()
}

fn attackable(mob: Entity<'_>, target: i32) -> bool {
    mob_ai::require_goal_control()
        .is_ok_and(|ai| ai.target_predicates(mob, target) & predicate::CAN_ATTACK != 0)
}

fn play(world: World<'_>, mob: Entity<'_>, id: &str, loudness: f32) {
    if let Ok(sounds) = effects::require() {
        sounds.play_entity_sound(world, mob.id(), id, SOUND_HOSTILE, loudness, 1.);
    }
}

fn target_box(body: EntityBody, roost: bool, range: f64, min_y: f64) -> ([f64; 3], [f64; 3]) {
    if roost {
        (
            [body.min[0] - 2., min_y - 5., body.min[2] - 2.],
            [body.max[0] + 2., body.max[1] + 1., body.max[2] + 2.],
        )
    } else {
        (body.min.map(|v| v - range), body.max.map(|v| v + range))
    }
}

fn intersects(body: EntityBody, min: [f64; 3], max: [f64; 3]) -> bool {
    (0..3).all(|i| body.max[i] > min[i] && body.min[i] < max[i])
}

#[derive(Default)]
struct Acquire<const PLAYER: bool> {
    target: Option<i32>,
    last_seen: i64,
}

impl<const PLAYER: bool> StatefulGoal for Acquire<PLAYER> {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(view), Some(body), Some(now), Ok(es), Ok(ai)) = (
            mob.view(),
            mob.body(),
            world.game_time(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return false;
        };
        if mob.vehicle().is_some() || mob.combat_random_int(10) != Some(0) {
            return false;
        }
        let Some(follow) = mob.attribute_value("minecraft:follow_range") else {
            return false;
        };
        let roost = vesper_is_roosting(mob);
        let min_y = if roost {
            let Some(height) = entities::require_dimension_destinations()
                .ok()
                .and_then(|dimensions| dimensions.destination(world.dimension_id()?))
            else {
                return false;
            };
            f64::from(height.min_y)
        } else {
            0.
        };
        let (min, max) = target_box(body, roost, if PLAYER { 20. } else { 32. }, min_y);
        let candidates = if PLAYER {
            es.players(world)
        } else {
            es.entities_matching(world, min, max, mob.id(), 0)
        };
        self.target = candidates
            .into_iter()
            .filter_map(|id| {
                es.with_entity(world, id, |target| {
                    let other = target.view()?;
                    if (if PLAYER {
                        other.kind & ENTITY_PLAYER == 0
                    } else {
                        logical_entity_id(target) != GLOOMOTH
                    }) || !intersects(target.body()?, min, max)
                        || !attackable(mob, id)
                        || !ai.can_see(mob, target)
                    {
                        return None;
                    }
                    let distance = distance_squared(view.position, other.position);
                    (distance <= follow * follow
                        && ai.navigation_reaches(mob, other.position, 1.5) == Some(true))
                    .then_some((id, distance))
                })
                .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
            .map(|(id, _)| id);
        self.last_seen = now;
        self.target.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(id), Some(now), Some(view), Ok(es), Ok(ai)) = (
            self.target,
            world.game_time(),
            mob.view(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return false;
        };
        if mob.vehicle().is_some() || ai.target(mob) != Some(id) || !attackable(mob, id) {
            return false;
        }
        es.with_entity(world, id, |target| {
            if ai.can_see(mob, target) {
                self.last_seen = now;
            }
            now - self.last_seen <= 60
                && target.view().is_some_and(|other| {
                    mob.attribute_value("minecraft:follow_range")
                        .is_some_and(|follow| {
                            distance_squared(view.position, other.position) <= follow * follow
                        })
                })
        }) == Some(true)
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let (Some(target), Ok(goals)) = (self.target, mob_ai::require_goal_control()) {
            goals.set_target(world, mob, Some(target));
        }
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let (Some(target), Ok(goals)) = (self.target.take(), mob_ai::require_goal_control())
            && goals.target(mob) == Some(target)
        {
            goals.set_target(world, mob, None);
        }
    }
}

// Only the owning flight goal can claim this temporary move controller. Its
// drop hook also clears the lease when an active actor unloads or despawns.
fn airborne<T>(f: impl FnOnce(&mut HashSet<[u8; 16]>) -> T) -> T {
    static FLIGHT: OnceLock<Mutex<HashSet<[u8; 16]>>> = OnceLock::new();
    f(&mut FLIGHT
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|lock| lock.into_inner()))
}

// The released groundedFor is a live body countdown, not saved data or
// a world-time deadline. A selector instance owns its transient lease.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct GroundKey {
    dimension: &'static str,
    runtime: i32,
    uuid: [u8; 16],
}

type Groundings = HashMap<GroundKey, Weak<AtomicU16>>;

fn ground_key(world: World<'_>, mob: Entity<'_>) -> Option<GroundKey> {
    Some(GroundKey {
        dimension: world.dimension_id()?,
        runtime: mob.id(),
        uuid: mobs::require().ok()?.uuid(mob)?,
    })
}

fn grounding() -> &'static Mutex<Groundings> {
    static ACTIVE: OnceLock<Mutex<Groundings>> = OnceLock::new();
    ACTIVE.get_or_init(Mutex::default)
}

fn remove_grounding(entries: &mut Groundings, key: GroundKey, counter: &Arc<AtomicU16>) {
    if entries
        .get(&key)
        .is_some_and(|active| active.ptr_eq(&Arc::downgrade(counter)))
    {
        entries.remove(&key);
    }
}

#[derive(Default)]
struct GroundLease(Option<(GroundKey, Arc<AtomicU16>)>);

impl GroundLease {
    fn set(&mut self, world: World<'_>, mob: Entity<'_>, ticks: u16) {
        let Some(key) = ground_key(world, mob) else {
            return;
        };
        let counter = Arc::new(AtomicU16::new(ticks));
        let mut entries = grounding().lock().unwrap_or_else(|lock| lock.into_inner());
        if let Some((old_key, old)) = self.0.replace((key, Arc::clone(&counter))) {
            remove_grounding(&mut entries, old_key, &old);
        }
        entries.insert(key, Arc::downgrade(&counter));
    }
}

impl Drop for GroundLease {
    fn drop(&mut self) {
        if let Some((key, counter)) = self.0.take() {
            let mut entries = grounding().lock().unwrap_or_else(|lock| lock.into_inner());
            remove_grounding(&mut entries, key, &counter);
        }
    }
}

fn grounding_counter(key: GroundKey) -> Option<Arc<AtomicU16>> {
    grounding()
        .lock()
        .unwrap_or_else(|lock| lock.into_inner())
        .get(&key)
        .and_then(Weak::upgrade)
}

fn is_grounded(world: World<'_>, mob: Entity<'_>) -> bool {
    ground_key(world, mob)
        .and_then(grounding_counter)
        .is_some_and(|counter| counter.load(Ordering::Relaxed) > 0)
}

fn decrement_grounding(counter: &AtomicU16) -> bool {
    counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
            left.checked_sub(1)
        })
        .unwrap_or_else(|left| left)
        <= 1
}

/// The existing Vesper body lifecycle runs after its native living tick.
/// Even a stopped attack goal retains the released live grounding budget.
pub(crate) fn tick_grounding(world: World<'_>, mob: Entity<'_>) {
    let Some(key) = ground_key(world, mob) else {
        return;
    };
    let Some(counter) = grounding_counter(key) else {
        return;
    };
    if decrement_grounding(&counter) {
        let mut entries = grounding().lock().unwrap_or_else(|lock| lock.into_inner());
        remove_grounding(&mut entries, key, &counter);
    }
}

#[derive(Default)]
struct Flight {
    lease: Option<[u8; 16]>,
    mode: Option<bool>,
}

impl Flight {
    fn clear(&mut self) {
        if let Some(id) = self.lease.take() {
            airborne(|ids| ids.remove(&id));
        }
    }

    fn set(&mut self, mob: Entity<'_>, ai: MobAi, fly: bool) {
        if self.mode == Some(fly) {
            return;
        }
        let Ok(native) = mobs::require() else {
            return;
        };
        if fly {
            if let Some(id) = native.uuid(mob)
                && ai.set_navigator(mob, MobNavigator::Flying)
            {
                clear_vesper_roost(mob);
                native.set_no_gravity(mob, true);
                self.lease = Some(id);
                self.mode = Some(true);
                airborne(|ids| ids.insert(id));
            }
        } else {
            self.clear();
            ai.set_navigator(mob, MobNavigator::Ground);
            native.set_no_gravity(mob, false);
            self.mode = Some(false);
        }
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        self.clear();
    }
}

pub(crate) fn move_control(mob: Entity<'_>, target: Option<MobMoveTarget>) -> bool {
    if vesper_is_roosting(mob) {
        return true;
    }
    let Some(id) = mobs::require().ok().and_then(|native| native.uuid(mob)) else {
        return false;
    };
    if !airborne(|ids| ids.contains(&id)) {
        return false;
    }
    if let (Some(target), Some(view), Some(body)) = (target, mob.view(), mob.body()) {
        let d = delta(view.position, target.position);
        let span = d.into_iter().map(|n| n * n).sum::<f64>().sqrt();
        if span > f64::EPSILON {
            let acceleration = d.map(|n| n * target.speed * 0.05 / span);
            let mut motion = std::array::from_fn(|i| (view.motion[i] + acceleration[i]) * 0.95);
            motion[1] -= 0.01;
            let size = (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.;
            let yaw = -(acceleration[0].atan2(acceleration[2]).to_degrees() as f32);
            mob.change(&EntityChange {
                mask: SET_MOTION | if span >= size { SET_YAW } else { 0 },
                motion,
                yaw: turn(view.yaw, yaw, 8.),
                ..Default::default()
            });
        }
    }
    true
}

struct Orbit {
    center: [f64; 3],
    started: i64,
    length: i64,
}

impl Orbit {
    fn redirect(slot: &mut Option<Self>, center: [f64; 3], now: i64, length: i64) {
        // A new bite updates the center and duration, not the elapsed orbit.
        let started = slot.as_ref().map_or(now, |orbit| orbit.started);
        *slot = Some(Self {
            center,
            started,
            length,
        });
    }

    fn destination(&self, now: i64) -> Option<[f64; 3]> {
        let tick = now - self.started;
        if tick > self.length {
            return None;
        }
        let remaining = 1. - tick as f64 / self.length as f64;
        let radius = 3. + remaining * 5.;
        let theta = (9. * tick as f64).to_radians();
        Some([
            self.center[0] + radius * theta.sin(),
            self.center[1] + 4. + remaining * 3.,
            self.center[2] + radius * theta.cos(),
        ])
    }
}

#[derive(Default)]
struct Ambush {
    grounding: GroundLease,
    flight: Flight,
    target: Option<i32>,
    depart: Option<i64>,
    strike: Option<(i32, i64)>,
    orbit: Option<Orbit>,
}

fn retained(mob: Entity<'_>) -> Option<i32> {
    if mob.vehicle().is_some() {
        return None;
    }
    let target = mob_ai::require().ok()?.target(mob)?;
    attackable(mob, target).then_some(target)
}

impl StatefulGoal for Ambush {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        retained(mob).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(now), Ok(es), Ok(ai), Some(view), Some(body)) = (
            retained(mob),
            world.game_time(),
            entities::require(),
            mob_ai::require(),
            mob.view(),
            mob.body(),
        ) else {
            return;
        };
        if self.target != Some(id) {
            play(world, mob, SCREAM, 3.);
            self.target = Some(id);
            self.strike = None;
        }
        let flying = !is_grounded(world, mob);
        if flying && self.flight.lease.is_none() {
            self.depart = Some(now);
        }
        self.flight.set(mob, ai, flying);
        if self.depart.is_some_and(|tick| now - tick >= 10) && flying {
            self.depart = None;
            play(world, mob, FLAP, 1.);
        }
        es.with_entity(world, id, |target| {
            let (Some(quarry), Some(quarry_body), Some(eye)) =
                (target.view(), target.body(), target.eye_height())
            else {
                return;
            };
            let aim = [
                quarry.position[0],
                quarry.position[1] + eye,
                quarry.position[2],
            ];
            let orbit = flying
                .then(|| self.orbit.as_ref()?.destination(now))
                .flatten();
            if orbit.is_none() {
                self.orbit = None;
            }
            let speed = if flying { 2.5 } else { 1. };
            ai.walk_to(mob, orbit.unwrap_or(quarry.position), speed);
            ai.look_at(mob, orbit.unwrap_or(aim));

            let reach = body.max[0] - body.min[0] + quarry_body.max[0] - quarry_body.min[0] + 0.5;
            let close = distance_squared(view.position, quarry.position) < reach * reach;
            if self
                .strike
                .is_some_and(|(_, started)| now - started >= BITE_LENGTH)
            {
                self.strike = None;
            }
            match self.strike {
                Some((quarry_id, started))
                    if quarry_id == id
                        && now - started == BITE_FRAME
                        && close
                        && ai.can_see(mob, target) =>
                {
                    let Some(damage) = mob.attribute_value("minecraft:attack_damage") else {
                        return;
                    };
                    let blocking = target.flags() & ENTITY_BLOCKING != 0;
                    let lured = logical_entity_id(target) == GLOOMOTH
                        && crate::gloomoth_light::selected_light(world, target).is_some_and(
                            |light| distance_squared(quarry.position, light.center()) < 32.,
                        );
                    let hit = ai.attack(world, mob, id, damage as f32);
                    if hit && lured && target.flags() & ENTITY_ALIVE == 0 {
                        if let Some(extra) = mob
                            .combat_random_int(40)
                            .and_then(|value| u16::try_from(value).ok())
                        {
                            self.grounding.set(world, mob, 100 + extra);
                        }
                        self.flight.set(mob, ai, false);
                        self.depart = None;
                    }
                    if let Some(extra) = mob.combat_random_int(80) {
                        Orbit::redirect(&mut self.orbit, aim, now, 60 + i64::from(extra));
                    }
                    if blocking {
                        if quarry.kind & ENTITY_PLAYER != 0
                            && let Some(base) = mobs::require_lifecycle().ok().and_then(|native| {
                                native.attribute_base(mob, "minecraft:attack_damage")
                            })
                        {
                            let wear = if base >= 3. {
                                1 + base.floor() as u32
                            } else {
                                0
                            };
                            target.player_damage_blocking_item(wear);
                        }
                        if let Some(extra) = mob
                            .combat_random_int(40)
                            .and_then(|value| u16::try_from(value).ok())
                        {
                            self.grounding.set(world, mob, 60 + extra);
                        }
                        self.flight.set(mob, ai, false);
                        self.depart = None;
                        self.orbit = None;
                    }
                }
                None if close && target.flags() & ENTITY_ALIVE != 0 => {
                    self.strike = Some((id, now));
                }
                _ => {}
            }
        });
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        self.strike = None;
        self.orbit = None;
        self.depart = None;
        if let Ok(ai) = mob_ai::require() {
            self.flight.set(mob, ai, false);
            ai.stop(mob);
            // A later ambient/ceiling encounter starts with a flight evaluator.
            ai.set_navigator(mob, MobNavigator::Flying);
            self.flight.mode = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grounded_budget_decrements_only_on_explicit_body_ticks() {
        for initial in [60, 99, 100, 139] {
            let counter = AtomicU16::new(initial);
            assert_eq!(counter.load(Ordering::Relaxed), initial);
            for remaining in (1..initial).rev() {
                assert!(!decrement_grounding(&counter));
                assert_eq!(counter.load(Ordering::Relaxed), remaining);
            }
            assert!(decrement_grounding(&counter));
            assert!(decrement_grounding(&counter));
            assert_eq!(counter.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn retiring_old_lease_cannot_clear_replacement_or_another_runtime_body() {
        let key = GroundKey {
            dimension: "minecraft:overworld",
            runtime: 21,
            uuid: [9; 16],
        };
        let next_body = GroundKey { runtime: 22, ..key };
        let old = Arc::new(AtomicU16::new(80));
        let current = Arc::new(AtomicU16::new(60));
        let other = Arc::new(AtomicU16::new(99));
        let mut entries = Groundings::new();
        entries.insert(key, Arc::downgrade(&old));
        entries.insert(key, Arc::downgrade(&current));
        entries.insert(next_body, Arc::downgrade(&other));
        remove_grounding(&mut entries, key, &old);
        assert_eq!(
            entries.get(&key).and_then(Weak::upgrade).unwrap().load(Ordering::Relaxed),
            60
        );
        remove_grounding(&mut entries, key, &current);
        assert!(!entries.contains_key(&key));
        assert_eq!(
            entries.get(&next_body).and_then(Weak::upgrade).unwrap().load(Ordering::Relaxed),
            99
        );
    }

    #[test]
    fn target_columns_and_aerial_search_are_distinct() {
        let body = EntityBody {
            min: [4., 12., 4.],
            max: [5.2, 13.65, 5.2],
            ..Default::default()
        };
        assert_eq!(
            target_box(body, true, 20., -64.),
            ([2., -69., 2.], [7.2, 14.65, 7.2])
        );
        assert_eq!(
            target_box(body, true, 32., -64.),
            target_box(body, true, 20., -64.)
        );
        assert_ne!(
            target_box(body, false, 32., -64.),
            target_box(body, false, 20., -64.)
        );
    }

    #[test]
    fn orbit_uses_the_captured_eyes_and_shrinks_without_retargeting() {
        let orbit = Orbit {
            center: [8., 20., 4.],
            started: 150,
            length: 60,
        };
        assert_eq!(orbit.destination(150), Some([8., 27., 12.]));
        assert!(orbit.destination(210).is_some_and(|at| {
            at[1] == 24. && (distance_squared([8., 24., 4.], at) - 9.).abs() < 1e-6
        }));
        assert_eq!(orbit.destination(211), None);
    }

    #[test]
    fn another_bite_changes_the_orbit_center_without_resetting_elapsed_time() {
        let mut orbit = None;
        Orbit::redirect(&mut orbit, [0., 0., 0.], 150, 100);
        Orbit::redirect(&mut orbit, [9., 30., 6.], 180, 75);
        let orbit = orbit.unwrap();
        assert_eq!(orbit.started, 150);
        assert_eq!(orbit.center, [9., 30., 6.]);
        assert_eq!(orbit.length, 75);
        assert!(orbit.destination(180).unwrap()[1] < 37.);
    }
}

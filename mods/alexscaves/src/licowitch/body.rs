//! Released Licowitch body action independent of finding a combat target.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    entities::Entity,
    equipment::{self, Slot},
    mob_ai, mobs,
};

use super::relocation::{self, Jump};

const EAT_DURATION: i32 = 100;
const HEAL_FRAME: i32 = 90;
const EAT_COOLDOWN: i32 = 200;
const CANDY: &str = "alexscaves:candy_cane";
const STAFF: &str = "alexscaves:sugar_staff";
const POSE_TAG: &str = "moddedmc:licowitch_held_pose";

type ActorKey = (&'static str, i32);
static STATES: LazyLock<Mutex<HashMap<ActorKey, Body>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static ENABLED: AtomicBool = AtomicBool::new(false);
static HAS_BODIES: AtomicBool = AtomicBool::new(false);
static CANDY_STACK: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static STAFF_STACK: OnceLock<Option<Vec<u8>>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hand {
    Candy,
    Staff,
    Potion,
}

impl Hand {
    fn stack(self) -> Option<&'static [u8]> {
        let (key, stack) = match self {
            Self::Candy => (CANDY, &CANDY_STACK),
            Self::Staff => (STAFF, &STAFF_STACK),
            Self::Potion => return super::potion::held_stack(POSE_TAG),
        };
        stack
            .get_or_init(|| {
                fastnbt::to_bytes(&fastnbt::nbt!({
                    "id": key, "count": 1i32,
                    "components": {"minecraft:custom_data": {POSE_TAG: 1i8}}
                }))
                .ok()
            })
            .as_deref()
    }
}

#[derive(Clone, Copy)]
pub(super) enum CastPose {
    Staff,
    Potion,
    Unarmed,
}

#[derive(Default)]
struct Recovery {
    began: Option<i32>,
    next: i32,
    healed: bool,
}

impl Recovery {
    fn frame(&self, age: i32) -> Option<i32> {
        let frame = age.checked_sub(self.began?)?;
        (0..EAT_DURATION).contains(&frame).then_some(frame)
    }

    fn step(&mut self, age: i32, hurt: bool, casting: bool) -> bool {
        if self.frame(age).is_none() {
            self.began = None;
            if hurt && !casting && age >= self.next && age.rem_euclid(20) == 8 {
                self.began = Some(age);
                self.next = age.saturating_add(EAT_COOLDOWN);
                self.healed = false;
            }
        }
        if !self.healed && self.frame(age).is_some_and(|frame| frame >= HEAL_FRAME) {
            self.healed = true;
            return true;
        }
        false
    }

    fn movement_locked(&self, age: i32) -> bool {
        self.frame(age)
            .is_some_and(|frame| 10 < frame && frame < HEAL_FRAME)
    }
}

#[derive(Default)]
struct Body {
    recovery: Recovery,
    casting_until: Option<(i64, CastPose)>,
    bowl_jump: Option<Jump>,
    last_seen: i64,
    hand: Option<Hand>,
    replaced: Option<Vec<u8>>,
}

fn key(world: World<'_>, actor: Entity<'_>) -> Option<(ActorKey, i64)> {
    Some(((world.dimension_id()?, actor.id()), world.game_time()?))
}

fn pose_item(stack: &[u8]) -> bool {
    let Ok(Value::Compound(row)) = fastnbt::from_bytes::<Value>(stack) else {
        return false;
    };
    let Some(Value::Compound(components)) = row.get("components") else {
        return false;
    };
    let Some(Value::Compound(data)) = components.get("minecraft:custom_data") else {
        return false;
    };
    data.get(POSE_TAG) == Some(&Value::Byte(1))
}

fn show(body: &mut Body, actor: Entity<'_>, desired: Option<Hand>) {
    if body.hand == desired {
        return;
    }
    let Ok(api) = equipment::require() else {
        return;
    };
    let prior = api.living_held_stack(actor, true);
    if let Some(desired) = desired {
        if body.hand.is_none() || prior.as_deref().is_some_and(|stack| !pose_item(stack)) {
            body.replaced = prior;
        }
        if api.set_living_equipment(actor, Slot::MainHand, desired.stack(), true) {
            body.hand = Some(desired);
        }
    } else {
        if prior.as_deref().is_some_and(pose_item) {
            api.set_living_equipment(actor, Slot::MainHand, body.replaced.as_deref(), false);
        }
        body.replaced = None;
        body.hand = None;
    }
}

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if mobs::require_witch_carrier().is_err() {
        return Ok(());
    }
    content.require_extension(WorldExtension::GameTime)?;
    equipment::require()?.require_living_actions()
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // The native Witch consumes and rewrites its hand while self-drinking.
    // Never publish a competing body action when that unowned controller
    // cannot be disabled. Other Licowitch gameplay still loads on older hosts.
    let Ok(carrier) = mobs::require_witch_carrier() else {
        return Ok(());
    };
    carrier.suppress_self_drink(reg, super::ID)?;
    ENABLED.store(true, Ordering::Relaxed);
    Ok(())
}

pub(super) fn casting(world: World<'_>, actor: Entity<'_>, pose: Option<CastPose>) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let Some((key, now)) = key(world, actor) else {
        return;
    };
    if pose.is_none() && !HAS_BODIES.load(Ordering::Relaxed) {
        return;
    }
    let mut bodies = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let body = if pose.is_some() {
        HAS_BODIES.store(true, Ordering::Relaxed);
        bodies.entry(key).or_default()
    } else {
        let Some(body) = bodies.get_mut(&key) else {
            return;
        };
        body
    };
    body.last_seen = now;
    // Reduced native selectors normally visit every two ticks. A disabled or
    // interrupted selector must not strand the held pose or block later meals.
    body.casting_until = pose.map(|pose| (now.saturating_add(3), pose));
}

pub(super) fn recovering(world: World<'_>, actor: Entity<'_>) -> (bool, bool) {
    if !HAS_BODIES.load(Ordering::Relaxed) {
        return (false, false);
    }
    let (Some((key, _)), Some(age)) = (key(world, actor), actor.age()) else {
        return (false, false);
    };
    STATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .map_or((false, false), |body| {
            (
                body.recovery.frame(age).is_some(),
                body.recovery.movement_locked(age),
            )
        })
}

pub(super) fn start_bowl_jump(world: World<'_>, actor: Entity<'_>, destination: [f64; 3]) -> bool {
    let (Some((key, now)), Some(jump), Ok(ai)) = (
        key(world, actor),
        Jump::new(actor, destination),
        mob_ai::require(),
    ) else {
        return false;
    };
    if !relocation::landing_clear(world, actor, destination) {
        return false;
    }
    let mut bodies = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let body = bodies.entry(key).or_default();
    if body.bowl_jump.is_some() {
        return false;
    }
    body.bowl_jump = Some(jump);
    body.last_seen = now;
    HAS_BODIES.store(true, Ordering::Relaxed);
    drop(bodies);
    ai.stop(actor);
    ai.strafe(actor, 0., 0.);
    true
}

pub(super) fn bowl_jump_pending(world: World<'_>, actor: Entity<'_>) -> bool {
    HAS_BODIES.load(Ordering::Relaxed)
        && key(world, actor).is_some_and(|(key, _)| {
            STATES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&key)
                .is_some_and(|body| body.bowl_jump.is_some())
        })
}

pub(super) fn tick(world: World<'_>, actor: Entity<'_>) {
    let recovery_enabled = ENABLED.load(Ordering::Relaxed);
    if !recovery_enabled && !HAS_BODIES.load(Ordering::Relaxed) {
        return;
    }
    let Some(age) = actor.age() else { return };
    let is_candidate = recovery_enabled && age.rem_euclid(20) == 8;
    if age > 2 && !is_candidate && !HAS_BODIES.load(Ordering::Relaxed) {
        return;
    }
    let Some((key, now)) = key(world, actor) else {
        return;
    };
    let mut bodies = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    if !bodies.contains_key(&key) && !is_candidate {
        // A stock display stack can remain on the native carrier across cold
        // load. It is not an item the Licowitch earned or a saved action.
        if recovery_enabled
            && age <= 2
            && let Ok(api) = equipment::require()
            && api
                .living_held_stack(actor, true)
                .as_deref()
                .is_some_and(pose_item)
        {
            api.set_living_equipment(actor, Slot::MainHand, None, false);
        }
        return;
    }
    let Ok(api) = mobs::require() else { return };
    let injured = is_candidate
        && api
            .health(actor)
            .is_some_and(|(hp, max)| 0. < hp && hp < max);
    if !injured && !bodies.contains_key(&key) {
        return;
    }
    let body = bodies.entry(key).or_default();
    body.last_seen = now;
    HAS_BODIES.store(true, Ordering::Relaxed);
    let casting = body.casting_until.filter(|(until, _)| now <= *until);
    let jump = body.bowl_jump;
    let heal = body
        .recovery
        .step(age, injured, casting.is_some() || jump.is_some());
    let desired = if body
        .recovery
        .frame(age)
        .is_some_and(|frame| frame < HEAL_FRAME)
    {
        Some(Hand::Candy)
    } else {
        match casting.map(|(_, pose)| pose) {
            Some(CastPose::Staff) => Some(Hand::Staff),
            Some(CastPose::Potion) => Some(Hand::Potion),
            Some(CastPose::Unarmed) | None => None,
        }
    };
    show(body, actor, desired);
    let hold_movement = body.recovery.movement_locked(age);
    if jump.is_none()
        && casting.is_none()
        && body.recovery.frame(age).is_none()
        && age >= body.recovery.next
    {
        bodies.remove(&key);
    }
    drop(bodies);
    // The queued destination belongs to the body, not the cooking goal:
    // acquiring a target or losing the bowl cannot restart the forty frames.
    if let Some(jump) = jump
        && let Ok(ai) = mob_ai::require()
        && jump.step(world, actor, ai)
        && let Some(body) = STATES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&key)
    {
        body.bowl_jump = None;
    }
    if hold_movement && let Ok(ai) = mob_ai::require() {
        ai.stop(actor);
    }
    if heal {
        api.heal(actor, 5.);
    }
}

pub(super) fn death(world: World<'_>, actor: Entity<'_>) {
    if !HAS_BODIES.load(Ordering::Relaxed) {
        return;
    }
    if let Some((key, _)) = key(world, actor) {
        STATES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
    }
}

pub(crate) fn prune(world: World<'_>) {
    if !HAS_BODIES.load(Ordering::Relaxed) {
        return;
    }
    let (Some(dimension), Some(now)) = (world.dimension_id(), world.game_time()) else {
        return;
    };
    if now.rem_euclid(32) != 0 {
        return;
    }
    let mut bodies = STATES.lock().unwrap_or_else(PoisonError::into_inner);
    bodies.retain(|&(id, _), body| id != dimension || now.saturating_sub(body.last_seen) <= 32);
    HAS_BODIES.store(!bodies.is_empty(), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eating_obeys_animation_priority_exact_frames_and_cooldown() {
        let mut body = Recovery::default();
        assert!(!body.step(8, true, true));
        assert_eq!(body.frame(8), None);
        assert!(!body.step(9, true, false));
        assert!(!body.step(28, true, false));
        assert_eq!(body.frame(28), Some(0));
        assert!(!body.movement_locked(38));
        assert!(body.movement_locked(39));
        assert!(body.movement_locked(117));
        assert!(!body.step(117, true, false));
        assert!(!body.movement_locked(118));
        assert!(body.step(118, true, false));
        assert!(!body.step(119, true, false));
        assert_eq!(body.frame(128), None);
        assert!(!body.step(208, true, false));
        assert_eq!(body.frame(208), None);
        assert!(!body.step(228, true, false));
        assert_eq!(body.frame(228), Some(0));
    }

    #[test]
    fn body_owned_candy_and_staff_are_real_marked_stacks() {
        for hand in [Hand::Candy, Hand::Staff] {
            assert!(pose_item(hand.stack().unwrap()));
        }
    }
}

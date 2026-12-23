//! Alex's Caves 2.0.2 GumWormAttackGoal and its safe-dig move controller.
mod idle;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    Pos,
    abi::{ENTITY_ALIVE, EntityView},
    content::World,
    entities::{self, Entity},
    mob_ai, mobs,
};

use super::{delta, diggable, squared};

#[derive(Default)]
struct Defense {
    target: i32,
    last_tick: i64,
    wait_until: i64,
    biting: bool,
    jump: Option<Jump>,
    leap_height: f32,
    idle: Option<idle::Idle>,
}

struct Jump {
    active: bool,
    ticks: u8,
    duration: u8,
}

static DEFENSES: LazyLock<Mutex<HashMap<[u8; 16], Defense>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn target(world: World<'_>, worm: Entity<'_>) -> Option<(i32, [f64; 3], f64)> {
    let id = mob_ai::require().ok()?.target(worm)?;
    entities::require().ok()?.with_entity(world, id, |entity| {
        if entity.flags() & ENTITY_ALIVE == 0 {
            return None;
        }
        let body = entity.body()?;
        Some((id, entity.view()?.position, body.max[0] - body.min[0]))
    })?
}

fn safe_dig(world: World<'_>, pos: Pos) -> bool {
    diggable(world, pos) && diggable(world, pos.offset(0, -1, 0))
}

pub(super) fn protect_dig(world: World<'_>, at: [f64; 3], motion: [f64; 3]) -> [f64; 3] {
    // Keep actual transit in loaded, allowed cells as well as the chosen end.
    // A large attack impulse is not permission to skip a protected thin layer.
    let count = (squared(motion).sqrt() * 4.).ceil().clamp(1., 128.) as u32;
    let mut admitted = 0.;
    for step in 1..=count {
        let ratio = f64::from(step) / f64::from(count);
        let cell = Pos::from_coords(std::array::from_fn(|i| at[i] + motion[i] * ratio));
        if !safe_dig(world, cell) {
            break;
        }
        admitted = ratio;
    }
    motion.map(|axis| axis * admitted)
}

pub(super) fn move_toward(
    world: World<'_>,
    view: EntityView,
    wanted: [f64; 3],
    speed: f64,
) -> [f64; 3] {
    if !safe_dig(world, Pos::from_coords(wanted)) {
        let [x, y, z] = view.motion;
        return [x, y + 0.1, z].map(|v| v * f64::from(0.7_f32));
    }
    let diff = delta(view.position, wanted);
    let length = squared(diff).sqrt();
    if length <= f64::EPSILON {
        return view.motion;
    }
    std::array::from_fn(|i| {
        (view.motion[i] + diff[i] * (speed * 0.25 / length)) * f64::from(0.9_f32)
    })
}

pub(super) fn defend(world: World<'_>, worm: Entity<'_>, view: EntityView) -> Option<[f64; 3]> {
    if mobs::require_lifecycle().ok()?.no_ai(worm) != Some(false) {
        return None;
    }
    let uuid = mobs::require().ok()?.uuid(worm)?;
    let now = world.game_time()?;
    let (id, destination, width) = target(world, worm)?;
    let toward = delta(view.position, destination);
    let distance = squared(toward).sqrt();
    let mut defenses = DEFENSES.lock().unwrap_or_else(PoisonError::into_inner);
    if defenses.len() > 64 {
        defenses.retain(|_, state| now.saturating_sub(state.last_tick) < 700);
    }
    let state = defenses.entry(uuid).or_default();
    let previous_tick = std::mem::replace(&mut state.last_tick, now);
    if state.target != id || now.saturating_sub(previous_tick) > 1 {
        state.target = id;
        state.biting = false;
        state.leap_height = 0.2 + worm.combat_random_float()? * 0.2;
        state.jump = None;
    }
    if now < state.wait_until {
        return None;
    }
    let buried = worm.in_wall() == Some(true);
    // 2.0.2 tests leapAttackCooldown >= 0, but initializes it at zero
    // and decrements only positive values. Its separate attack recovery
    // above is effective. OnGround arms a leap; entering material starts it.
    if distance > 13. && state.jump.is_none() && (buried || view.on_ground) {
        state.jump = Some(Jump {
            active: false,
            ticks: 0,
            duration: 15 + u8::try_from(worm.combat_random_int(8)?).ok()?,
        });
    }
    state.idle = None;
    let motion = if let Some(jump) = &mut state.jump {
        jump.active |= buried;
        if !jump.active {
            view.motion
        } else if jump.ticks > jump.duration {
            state.jump = None;
            view.motion
        } else {
            jump.ticks += 1;
            let height =
                (1. - f32::from(jump.ticks) / f32::from(jump.duration)) * 8. * state.leap_height;
            let mut motion =
                std::array::from_fn(|i| (toward[i] + view.motion[i]) * f64::from(0.1_f32));
            motion[1] += f64::from(height);
            motion
        }
    } else {
        move_toward(world, view, destination, 1.)
    };
    let leaping = state.jump.as_ref().is_some_and(|jump| jump.active);
    let was_biting = state.biting;
    state.biting = distance < 15. + width;
    drop(defenses);
    if was_biting && super::damage_mouth(world, worm, view, None, Some(id), leaping) {
        if let Some(current) = DEFENSES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&uuid)
        {
            current.wait_until = now + if leaping { 100 } else { 20 };
            current.target = -1;
            current.jump = None;
            current.biting = false;
        }
        super::play_chew(world, worm, view.position);
    }
    Some(motion)
}

pub(super) fn idle(world: World<'_>, head: Entity<'_>, view: EntityView) -> Option<[f64; 3]> {
    if mobs::require_lifecycle().ok()?.no_ai(head) != Some(false) {
        return None;
    }
    let uuid = mobs::require().ok()?.uuid(head)?;
    let now = world.game_time()?;
    let toward = target(world, head).map(|(_, position, _)| position);
    let mut defenses = DEFENSES.lock().unwrap_or_else(PoisonError::into_inner);
    if defenses.len() > 64 {
        defenses.retain(|_, state| now.saturating_sub(state.last_tick) < 700);
    }
    let state = defenses.entry(uuid).or_default();
    if now.saturating_sub(state.last_tick) > 1 {
        state.idle = None;
        state.jump = None;
    }
    state.last_tick = now;
    if toward.is_none() {
        state.target = -1;
        state.jump = None;
        state.biting = false;
    }
    if state.idle.is_none() {
        // Goal admission uses the ordinary selector cadence, not a search on every travel tick.
        if now % 2 != 0 {
            return None;
        }
        state.idle = idle::Idle::pick(world, head, view, toward);
    }
    let motion = state.idle.as_mut()?.motion(world, head, view);
    if motion.is_none() {
        state.idle = None;
    }
    motion
}

pub(super) fn jumping(world: World<'_>, worm: Entity<'_>) -> bool {
    let Some(uuid) = mobs::require().ok().and_then(|api| api.uuid(worm)) else {
        return false;
    };
    DEFENSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&uuid)
        .is_some_and(|state| {
            (state.jump.as_ref().is_some_and(|jump| jump.active)
                || state.idle.as_ref().is_some_and(idle::Idle::leaping))
                && world
                    .game_time()
                    .is_some_and(|now| now.saturating_sub(state.last_tick) <= 1)
        })
}

pub(super) fn forget(worm: Entity<'_>) {
    if let Some(uuid) = mobs::require().ok().and_then(|api| api.uuid(worm)) {
        DEFENSES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&uuid);
    }
}

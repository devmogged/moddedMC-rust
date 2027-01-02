use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_BLOCKING, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityView},
    equipment::Equipment,
    mob_ai::{GoalControl, native_target_predicate},
    mobs::MobHealth,
};

use crate::{ENTITIES, MOB_AI, MOBS, ancient_guardian::combat, haunted_guard};

const FOLLOW_RANGE: f64 = 30.0;
const CACHE_TICKS: u64 = 20 * 60 * 5;
static RULES: OnceLock<GoalControl> = OnceLock::new();
static EQUIPMENT: OnceLock<Equipment> = OnceLock::new();
static HEALTH: OnceLock<MobHealth> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = RULES.set(moddedmc_api::mob_ai::require_goal_control()?);
    let equipment = moddedmc_api::equipment::require()?;
    equipment.require_disable_active_shield()?;
    let _ = EQUIPMENT.set(equipment);
    let health = moddedmc_api::mobs::require_health()?;
    health.require_death_animation()?;
    let _ = HEALTH.set(health);
    Ok(())
}

/// SideAreaAttack disables a raised shield after attempting the hit, even on a block.
pub fn disable_shield(victim: Entity<'_>, ticks: u32) {
    if victim.flags() & ENTITY_BLOCKING != 0
        && let Some(equipment) = EQUIPMENT.get()
    {
        equipment.disable_active_shield(victim, ticks);
    }
}

pub fn die(world: World<'_>, mob: Entity<'_>, pose: &str, ticks: u8) {
    show(world, mob, pose, "");
    if let Some(health) = HEALTH.get() {
        health.set_death_animation_ticks(mob, ticks);
    }
}

pub struct Runtime<T>(Mutex<Option<Cache<T>>>);

struct Cache<T> {
    entries: HashMap<([u8; 16], i32), (u64, T)>,
    cleanup: u64,
}

impl<T: Default> Runtime<T> {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn with<R>(&self, mob: Entity<'_>, visit: impl FnOnce(&mut T) -> R) -> Option<R> {
        let key = (MOBS.get()?.uuid(mob)?, mob.id());
        let now = moddedmc_api::tick_count();
        let mut states = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let cache = states.get_or_insert_with(|| Cache {
            entries: HashMap::new(),
            cleanup: 0,
        });
        if now >= cache.cleanup {
            cache
                .entries
                .retain(|_, (last, _)| now.saturating_sub(*last) <= CACHE_TICKS);
            cache.cleanup = now.saturating_add(CACHE_TICKS);
        }
        let (last, state) = cache.entries.entry(key).or_default();
        *last = now;
        Some(visit(state))
    }
}

#[derive(Clone, Copy, Default)]
pub struct TargetState {
    retaliation_tick: Option<i32>,
    rank: u8,
    unseen: u8,
}

pub fn distance_squared(from: [f64; 3], to: [f64; 3]) -> f64 {
    from.into_iter()
        .zip(to)
        .map(|(from, to)| (to - from).powi(2))
        .sum()
}

pub fn player_and_golem_priority(entity: Entity<'_>, kind: Option<&str>) -> Option<u8> {
    if entity.view()?.kind & ENTITY_PLAYER != 0 {
        return Some(2);
    }
    if kind.is_some() {
        return None;
    }
    match crate::vanilla_type_path(entity.type_id()) {
        "iron_golem" => Some(3),
        "snow_golem" => Some(4),
        _ => None,
    }
}

pub fn can_attack(mob: Entity<'_>, target: i32) -> bool {
    RULES.get().is_some_and(|rules| {
        rules.target_predicates(mob, target) & native_target_predicate::CAN_ATTACK != 0
    })
}

pub fn select_target(
    world: World<'_>,
    mob: Entity<'_>,
    state: TargetState,
    first_ambient_rank: u8,
    priority: impl Fn(Entity<'_>, Option<&str>) -> Option<u8>,
) -> TargetState {
    select_target_in_range(
        world,
        mob,
        state,
        first_ambient_rank,
        FOLLOW_RANGE,
        priority,
    )
}

pub fn select_target_in_range(
    world: World<'_>,
    mob: Entity<'_>,
    mut state: TargetState,
    first_ambient_rank: u8,
    follow_range: f64,
    priority: impl Fn(Entity<'_>, Option<&str>) -> Option<u8>,
) -> TargetState {
    let (Some(ai), Some(entities), Some(rules), Some(mobs), Some(own)) = (
        MOB_AI.get(),
        ENTITIES.get(),
        RULES.get(),
        MOBS.get(),
        mob.view(),
    ) else {
        return state;
    };
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && state.retaliation_tick != Some(stamp)
        && rules.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK != 0
        && ai.set_target(world, mob, Some(id))
    {
        return TargetState {
            retaliation_tick: Some(stamp),
            rank: 1,
            unseen: 0,
        };
    }
    let current = haunted_guard::target(world, mob).is_some_and(|(id, at)| {
        let flags = rules.target_predicates(mob, id);
        if flags & native_target_predicate::CAN_ATTACK == 0
            || distance_squared(own.position, at) > follow_range * follow_range
        {
            return false;
        }
        if flags & native_target_predicate::LINE_OF_SIGHT != 0 {
            state.unseen = 0;
        } else {
            state.unseen = state.unseen.saturating_add(1);
        }
        state.unseen <= 60
    });
    let rank = if current {
        state.rank
    } else {
        if ai.target(mob).is_some() {
            ai.set_target(world, mob, None);
        }
        u8::MAX
    };
    let searches = [1, 2, 3, 4].map(|rank_to_check| {
        (first_ambient_rank..rank).contains(&rank_to_check) && world.random_int(10) == Some(0)
    });
    if !searches.iter().any(|&search| search) {
        return state;
    }
    let min = own.position.map(|axis| axis - follow_range);
    let max = own.position.map(|axis| axis + follow_range);
    let mut closest = None;
    for id in entities.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        let candidate = entities
            .with_entity(world, id, |actor| {
                let rank = priority(actor, mobs.kind(actor))?;
                let at = actor.view()?.position;
                let range = distance_squared(own.position, at);
                let required =
                    native_target_predicate::CAN_ATTACK | native_target_predicate::LINE_OF_SIGHT;
                (searches[usize::from(rank - 1)]
                    && (rank == 2 || (at[1] - own.position[1]).abs() <= 4.0)
                    && range < follow_range * follow_range
                    && rules.target_predicates(mob, id) & required == required)
                    .then_some((rank, range, id))
            })
            .flatten();
        if let Some(candidate) = candidate
            && closest.is_none_or(|previous| candidate < previous)
        {
            closest = Some(candidate);
        }
    }
    if let Some((rank, _, id)) = closest
        && ai.set_target(world, mob, Some(id))
    {
        state.rank = rank;
        state.unseen = 0;
    }
    state
}

pub fn show(world: World<'_>, mob: Entity<'_>, pose: &str, variant: &str) {
    if let Some(presentation) = crate::PRESENTATION.get() {
        presentation.set(world, mob, pose, variant);
    }
}

pub fn sleep(phase: u32, world: World<'_>, mob: Entity<'_>, asleep: bool, pose: &str) -> bool {
    use moddedmc_api::mob_ai::goal_phase;

    if phase == goal_phase::START {
        show(world, mob, pose, "");
    }
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        hold(mob);
    }
    asleep && matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
}

pub fn hold(mob: Entity<'_>) {
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    if let Some(view) = mob.view() {
        combat::motion(mob, [0.0, view.motion[1], 0.0]);
    }
}

pub fn chase(
    phase: u32,
    world: World<'_>,
    mob: Entity<'_>,
    sleeping: bool,
    repath: impl FnOnce() -> u64,
    set_repath: impl FnOnce(u64),
) -> bool {
    use moddedmc_api::mob_ai::goal_phase;

    let Some(ai) = MOB_AI.get() else { return false };
    match phase {
        goal_phase::CAN_START => !sleeping && haunted_guard::target(world, mob).is_some(),
        goal_phase::CONTINUE => haunted_guard::target(world, mob).is_some() && ai.navigating(mob),
        goal_phase::START => ai.set_aggressive(mob, true),
        goal_phase::STOP => {
            ai.stop(mob);
            ai.set_aggressive(mob, false);
            false
        }
        goal_phase::TICK => {
            if let Some((_, at)) = haunted_guard::target(world, mob) {
                ai.look_at(mob, at);
                let tick = moddedmc_api::tick_count();
                if tick >= repath() {
                    ai.walk_to(mob, at, 3.0);
                    let delay = 4 + world.random_int(7).unwrap_or_default() as u64;
                    set_repath(tick.saturating_add(delay));
                }
            }
            false
        }
        _ => false,
    }
}

pub fn sweep(
    world: World<'_>,
    mob: Entity<'_>,
    radius: f64,
    height: f64,
    arc: f64,
    mut visit: impl FnMut(Entity<'_>, EntityView, [f64; 3]),
) {
    let (Some(entities), Some(mobs), Some(own), Some(view)) =
        (ENTITIES.get(), MOBS.get(), mob.body(), mob.view())
    else {
        return;
    };
    let extent = [radius, height, radius];
    let min = std::array::from_fn(|i| own.min[i] - extent[i]);
    let max = std::array::from_fn(|i| own.max[i] + extent[i]);
    for id in entities.entities_matching(
        world,
        min,
        max,
        mob.id(),
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |actor| {
            let (Some(target), Some(body)) = (actor.view(), actor.body()) else {
                return;
            };
            if target.kind & ENTITY_LIVING == 0
                || actor.flags() & ENTITY_ALIVE == 0
                || mobs.allied(mob, actor)
            {
                return;
            }
            let delta = std::array::from_fn(|i| target.position[i] - view.position[i]);
            let [x, y, z] = delta;
            let flat = x.hypot(z);
            let width = body.max[0] - body.min[0];
            let relative = (z.atan2(x).to_degrees() - 90.0).rem_euclid(360.0)
                - f64::from(view.body_yaw).rem_euclid(360.0);
            let angle = arc * 0.5;
            if y <= height
                && flat.hypot(y) <= radius + width * 0.5
                && ((flat <= radius && relative.abs() <= angle) || relative.abs() >= 360.0 - angle)
            {
                visit(actor, target, delta);
            }
        });
    }
}

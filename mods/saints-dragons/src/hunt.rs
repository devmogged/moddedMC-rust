//! Hunger-driven prey tracking and fresh-drop consumption.
use crate::{ENTITIES, MOB_AI, MOBS, STACKS, TAGS, flight, hunger, taming};
use fastnbt::Value;
use moddedmc_api::{
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    mob_ai::goal_phase,
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

pub const GOAL: u64 = 200;
const START_HUNGER: i32 = 60;

// DragonEntity.markPassiveHuntTarget records a UUID only when a targeting
// behavior chose Source.HUNT. A diet tag is not a record of that decision.
#[derive(Clone, Copy)]
struct Prey {
    id: i32,
    uuid: [u8; 16],
    diet: &'static str,
}

impl Prey {
    fn selected(world: World<'_>, id: i32, name: &str) -> Option<Self> {
        let diet = prey_tag(name)?;
        ENTITIES.get()?.with_entity(world, id, |target| {
            if target.flags() & ENTITY_ALIVE == 0 || !admitted(diet, target) {
                return None;
            }
            Some(Self {
                id,
                uuid: MOBS.get()?.uuid(target)?,
                diet,
            })
        })?
    }

    fn matches(self, target: Entity<'_>) -> bool {
        target.id() == self.id
            && MOBS.get().and_then(|m| m.uuid(target)) == Some(self.uuid)
            && admitted(self.diet, target)
    }

    fn retaliation(self, mob: Entity<'_>) -> bool {
        MOB_AI
            .get()
            .and_then(|ai| ai.last_hurt_by(mob))
            .is_some_and(|(id, _)| id == self.id)
    }

    fn current(self, mob: Entity<'_>) -> bool {
        MOB_AI.get().and_then(|ai| ai.target(mob)) == Some(self.id) && !self.retaliation(mob)
    }
}

#[derive(Default)]
struct Hunt {
    prey: Option<Prey>,
    site: Option<([f64; 3], u64)>,
    item: Option<i32>,
    next_drop_scan: u64,
    move_refresh: u8,
    next_eat: u64,
    seen: u64,
}

impl Hunt {
    fn reset_drop_search(&mut self, site: Option<([f64; 3], u64)>) {
        self.site = site;
        self.item = None;
        self.next_drop_scan = 0;
        self.move_refresh = 0;
        // The separate meal interval outlives the search.
    }

    fn begin_drop_tick(&mut self) -> Option<[f64; 3]> {
        let (site, _) = self.site?;
        self.move_refresh = self.move_refresh.saturating_sub(1);
        Some(site)
    }

    // DragonHuntAndEatBehaviour keeps an active path for ten behavior
    // ticks. A finished or failed path can be requested again immediately.
    fn should_request_move(&mut self, navigating: impl FnOnce() -> bool) -> bool {
        if self.move_refresh > 0 && navigating() {
            return false;
        }
        self.move_refresh = 10;
        true
    }

    // The Java behavior clears its rescan cooldown when prey dies, then
    // searches again five ticks after each scan if no food is tracked.
    fn should_scan_drops(&mut self, now: u64) -> bool {
        if self.item.is_some() || now < self.next_drop_scan {
            return false;
        }
        self.next_drop_scan = now.saturating_add(5);
        true
    }
}

static HUNTS: Mutex<Option<HashMap<i32, Hunt>>> = Mutex::new(None);

// 0.9.88 ModTags.EntityTypes and DragonTargetingHelper.isTaggedHuntTarget.
// Query the effective pack (including replace:true), not a second diet list.
fn prey_tag(name: &str) -> Option<&'static str> {
    Some(match name {
        "cindervane" => "saintsdragons:hunt_prey/cindervane",
        "raevyx" => "saintsdragons:hunt_prey/raevyx",
        "ignivorus" => "saintsdragons:hunt_prey/ignivorus",
        "varasuchus" => "saintsdragons:hunt_prey/varasuchus",
        "volitans" => "saintsdragons:hunt_prey/volitans",
        _ => return None,
    })
}

pub fn supported(name: &str) -> bool {
    prey_tag(name).is_some()
}

pub(crate) fn tagged_prey(name: &str, target: Entity<'_>) -> bool {
    prey_tag(name).is_some_and(|tag| crate::roster::has_entity_tag(target, tag))
}

fn admitted(diet: &str, target: Entity<'_>) -> bool {
    crate::roster::has_entity_tag(target, diet)
        && if diet == "saintsdragons:hunt_prey/raevyx" {
            MOBS.get().is_some_and(|m| m.kind(target).is_none()) && target.is_animal() == Some(true)
        } else {
            passive(target)
        }
}

/// An explicit hostile or owner-defense target supersedes hunting, even for the same animal.
pub(crate) fn clear_raevyx_selection(id: i32) {
    if let Some(hunt) = HUNTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|all| all.get_mut(&id))
    {
        hunt.prey = None;
    }
}

/// DragonTargetingHelper.isBiteOnlyPreyTarget: the hunt target must
/// still be the same individual and must not have attacked the dragon.
pub(crate) fn bite_only(world: World<'_>, mob: Entity<'_>, target: i32) -> bool {
    let Some(prey) = marked(mob, target) else {
        return false;
    };
    ENTITIES.get().and_then(|e| {
        e.with_entity(world, target, |t| {
            t.flags() & ENTITY_ALIVE != 0 && prey.matches(t)
        })
    }) == Some(true)
}

fn marked(mob: Entity<'_>, id: i32) -> Option<Prey> {
    let prey = HUNTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(&mob.id())?
        .prey?;
    (prey.id == id && prey.current(mob)).then_some(prey)
}

pub(crate) fn bite_only_target(mob: Entity<'_>, target: Entity<'_>) -> bool {
    target.flags() & ENTITY_ALIVE != 0
        && marked(mob, target.id()).is_some_and(|prey| prey.matches(target))
}

/// The species-specific long-range scanners share the same admission gate
/// as the short-range hunt, including the post-kill search exclusion.
pub(crate) fn can_acquire(mob: Entity<'_>) -> bool {
    eligible(mob) && hunger::level(mob) <= START_HUNGER && !active(mob.id())
}

pub(crate) fn mark_selected(world: World<'_>, mob: Entity<'_>, id: i32) {
    if let Some(kind) = MOBS.get().and_then(|m| m.kind(mob))
        && let Some(name) = kind.strip_prefix("saintsdragons:")
        && let Some(prey) = Prey::selected(world, id, name)
        && prey.current(mob)
    {
        let mut lock = HUNTS.lock().unwrap_or_else(PoisonError::into_inner);
        let hunt = lock.get_or_insert_default().entry(mob.id()).or_default();
        hunt.prey = Some(prey);
        hunt.seen = tick_count();
    }
}

fn passive(target: Entity<'_>) -> bool {
    if target.as_player().is_some()
        || MOBS
            .get()
            .and_then(|m| m.kind(target))
            .and_then(|kind| kind.strip_prefix("saintsdragons:"))
            .is_some_and(|name| hunger::DRAGONS.contains(&name))
    {
        return false;
    }
    // Fish in the release tags are WATER_AMBIENT, not Animal subclasses.
    target.is_animal() == Some(true)
        || matches!(
            target.type_id().trim_start_matches("minecraft:"),
            "cod" | "salmon" | "pufferfish" | "tropical_fish"
        )
}

fn eligible(mob: Entity<'_>) -> bool {
    crate::config::gameplay("hungerDecayEnabled")
        && mob.flags() & ENTITY_ALIVE != 0
        && !crate::eggs::is_juvenile(mob)
        && !crate::senses::rescue_active(mob.id())
        && !crate::stun::raevyx_stunned(mob)
        && !crate::stun::volitans_stunned(mob)
        && !crate::stun::ignivorus_stunned(mob)
        && mob.vehicle().is_none()
        && MOBS.get().is_some_and(|m| m.passengers(mob).is_empty())
        && taming::order_name(mob) != "stay"
        && crate::roost::sleep_clip(mob.id()).is_none()
        && hunger::level(mob) < 100
}

pub fn forget(id: i32) {
    if let Some(all) = HUNTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        all.remove(&id);
    }
}

pub fn active(id: i32) -> bool {
    HUNTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&id))
        .is_some_and(|hunt| hunt.prey.is_some() || hunt.site.is_some())
}

pub fn sweep(now: u64) {
    if now.is_multiple_of(200)
        && let Some(all) = HUNTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        all.retain(|_, hunt| now.saturating_sub(hunt.seen) < 400);
    }
}

/// Track dead prey independently of the movement goal: native combat may own movement.
pub fn tick(world: World<'_>, mob: Entity<'_>, name: &str) {
    if !supported(name) {
        return;
    }
    let (Some(ai), Some(mobs), Some(entities), Some(view)) =
        (MOB_AI.get(), MOBS.get(), ENTITIES.get(), mob.view())
    else {
        return;
    };
    let now = tick_count();
    let can_seek = eligible(mob);
    let mut lock = HUNTS.lock().unwrap_or_else(PoisonError::into_inner);
    let all = lock.get_or_insert_default();
    if !can_seek {
        if let Some(prey) = all.remove(&mob.id()).and_then(|hunt| hunt.prey)
            && prey.current(mob)
            && entities.with_entity(world, prey.id, |target| prey.matches(target)) == Some(true)
        {
            crate::senses::set_combat_target(ai, world, mob, None);
        }
        return;
    }
    let hunt = all.entry(mob.id()).or_default();
    hunt.seen = now;
    if let Some(prey) = hunt.prey.take() {
        let status = entities
            .with_entity(world, prey.id, |target| {
                if prey.retaliation(mob) || !prey.matches(target) {
                    return None;
                }
                let alive = target.flags() & ENTITY_ALIVE != 0;
                let credited = !alive
                    && (mobs.kill_credit(target) == Some(mob.id())
                        || ai
                            .last_hurt_by(target)
                            .is_some_and(|(id, _)| id == mob.id()));
                Some((alive, credited, target.view()?.position))
            })
            .flatten();
        match status {
            Some((false, true, pos)) => {
                hunt.reset_drop_search(Some((pos, now + 60)));
                if ai.target(mob) == Some(prey.id) {
                    crate::senses::set_combat_target(ai, world, mob, None);
                }
            }
            Some((true, _, _)) if prey.current(mob) => {
                if hunger::level(mob) <= START_HUNGER {
                    hunt.prey = Some(prey);
                    return;
                }
                crate::senses::set_combat_target(ai, world, mob, None);
            }
            _ => {}
        }
    }
    // A retaliation or owner-defense target interrupts the food search even
    // if its species is on the diet list. Do not silently adopt it as prey.
    if hunt.site.is_some_and(|(_, until)| now > until) || ai.target(mob).is_some() {
        hunt.reset_drop_search(None);
    }
    if hunt.site.is_some()
        || ai.target(mob).is_some()
        || hunger::level(mob) > START_HUNGER
        || !(now + mob.id() as u64).is_multiple_of(80)
    {
        return;
    }
    let Some(diet) = prey_tag(name) else { return };
    let pos = view.position;
    let nearest = entities
        .entities_matching(
            world,
            pos.map(|v| v - 16.0),
            pos.map(|v| v + 16.0),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::entities::ENTITY_NON_LIVING
                | moddedmc_api::entities::ENTITY_IS_PLAYER,
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if target.flags() & ENTITY_ALIVE == 0
                        || !admitted(diet, target)
                        || !crate::abilities::enemy(world, mob, target)
                        || !crate::senses::recognizes(mob, target)
                    {
                        return None;
                    }
                    let distance =
                        flight::length_squared(flight::offset(target.view()?.position, pos));
                    (distance <= 256.0).then_some((distance, id))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, id)) = nearest
        && let Some(prey) = Prey::selected(world, id, name)
        && !prey.retaliation(mob)
        && crate::senses::set_combat_target(ai, world, mob, Some(id))
        && prey.current(mob)
    {
        hunt.prey = Some(prey);
    }
}

fn food(item: Entity<'_>, name: &str, fresh: bool) -> Option<(HashMap<String, Value>, [f64; 3])> {
    if fresh && !item.age().is_some_and(|age| age <= 100) {
        return None;
    }
    let bytes = STACKS.get()?.entity_stack(item)?;
    let stack: HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
    if !matches!(stack.get("count"), Some(Value::Int(count)) if *count > 0) {
        return None;
    }
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    if !TAGS
        .get()?
        .contains("item", &format!("saintsdragons:foods/{name}"), id)
    {
        return None;
    }
    Some((stack, item.view()?.position))
}

fn ability_active(mob: Entity<'_>, species: &str) -> bool {
    match species {
        "cindervane" => crate::combat::active_attack(mob).is_some(),
        "raevyx" => crate::combat_raevyx::ambient_blocks(mob).1,
        "ignivorus" => crate::combat_ignivorus::ability_active(mob),
        "varasuchus" => crate::combat_varasuchus::ambient_blocks(mob).1,
        "volitans" => crate::combat_volitans::ability_active(mob),
        _ => true,
    }
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(stacks), Some(view)) = (
        MOB_AI.get(),
        MOBS.get(),
        ENTITIES.get(),
        STACKS.get(),
        mob.view(),
    ) else {
        return false;
    };
    let Some(name) = mobs
        .kind(mob)
        .and_then(|k| k.strip_prefix("saintsdragons:"))
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        return false;
    }
    if !eligible(mob) {
        return false;
    }
    let now = tick_count();
    // Species runtimes can consult the hunt during targeting. Never
    // take their locks while owning HUNTS.
    let busy = phase == goal_phase::TICK && ability_active(mob, name);
    let mut lock = HUNTS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(hunt) = lock.as_mut().and_then(|all| all.get_mut(&mob.id())) else {
        return false;
    };
    // DragonHuntAndEatBehaviour tracks a live animal but returns before
    // producing movement. Let the species' combat goal own approach,
    // targeting, ability timings and damage. The hunt moves only for drops.
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return hunt.site.is_some();
    }
    if phase != goal_phase::TICK {
        return false;
    }
    let Some(site) = hunt.begin_drop_tick() else {
        return false;
    };
    if hunt.item.is_some_and(|id| {
        entities.with_entity(world, id, |e| food(e, name, false).is_some()) != Some(true)
    }) {
        hunt.item = None;
    }
    if hunt.should_scan_drops(now) {
        let min = [site[0] - 8.0, site[1] - 5.0, site[2] - 8.0];
        let max = [site[0] + 8.0, site[1] + 5.0, site[2] + 8.0];
        hunt.item = entities
            .entities_matching(
                world,
                min,
                max,
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                    | moddedmc_api::entities::ENTITY_IS_PLAYER,
            )
            .into_iter()
            .filter_map(|id| {
                entities
                    .with_entity(world, id, |e| {
                        food(e, name, true).map(|(_, pos)| {
                            (
                                flight::length_squared(flight::offset(pos, view.position)),
                                id,
                            )
                        })
                    })
                    .flatten()
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id);
    }
    if let Some(id) = hunt.item {
        entities.with_entity(world, id, |item| {
            let Some((mut stack, pos)) = food(item, name, false) else {
                return;
            };
            ai.look_at(mob, pos);
            let reach = mob
                .body()
                .map_or(1.5, |b| ((b.max[0] - b.min[0]) * 0.75 + 0.75).max(1.5));
            if flight::length_squared(flight::offset(pos, view.position)) > reach * reach {
                if !hunt.should_request_move(|| ai.navigating(mob)) {
                    return;
                }
                let wet = |p| {
                    matches!(
                        world.fluid_id(flight::cell(p)).as_deref(),
                        Some("minecraft:water" | "minecraft:flowing_water")
                    )
                };
                // shortcut: the generic navigation goal has no dedicated airborne landing intent.
                ai.walk_to(
                    mob,
                    pos,
                    if wet(view.position) || wet(pos) {
                        0.25
                    } else {
                        1.0
                    },
                );
                return;
            }
            ai.stop(mob);
            if now < hunt.next_eat || busy {
                return;
            }
            let Some(Value::Int(count)) = stack.get_mut("count") else {
                return;
            };
            if *count <= 0 {
                return;
            }
            *count -= 1;
            let remaining = if *count == 0 {
                Vec::new()
            } else {
                let Ok(bytes) = fastnbt::to_bytes(&stack) else {
                    return;
                };
                bytes
            };
            if stacks.set_entity_stack(item, &remaining) {
                hunger::feed(mob, false);
                if let Some(Value::String(food)) = stack.get("id") {
                    crate::audio::hunt_eat(world, mob, name, food);
                }
                hunt.next_eat = now + 20;
                if remaining.is_empty() {
                    hunt.item = None;
                }
            }
        });
    }
    false
}

#[cfg(test)]
mod tests {
    use super::Hunt;

    fn approach(hunt: &mut Hunt, navigating: bool) -> bool {
        assert!(hunt.begin_drop_tick().is_some());
        hunt.should_request_move(|| navigating)
    }

    #[test]
    fn refreshes_an_active_path_every_ten_drop_ticks() {
        let mut hunt = Hunt::default();
        hunt.reset_drop_search(Some(([1.0; 3], 60)));
        let requests: Vec<_> = (1..=31).filter(|_| approach(&mut hunt, true)).collect();
        assert_eq!(requests, [1, 11, 21, 31]);
        // Ticks without a usable drop still count; no new request on their own.
        for _ in 0..9 {
            assert!(hunt.begin_drop_tick().is_some());
        }
        assert!(approach(&mut hunt, true));
    }

    #[test]
    fn idle_or_failed_paths_retry_without_waiting_and_restart_the_interval() {
        let mut hunt = Hunt::default();
        hunt.reset_drop_search(Some(([1.0; 3], 60)));
        assert!(approach(&mut hunt, false));
        assert!(!approach(&mut hunt, true));
        assert!(approach(&mut hunt, false));
        assert!(approach(&mut hunt, false));
        for _ in 0..9 {
            assert!(!approach(&mut hunt, true));
        }
        assert!(approach(&mut hunt, true));
    }

    #[test]
    fn interrupted_search_cannot_delay_a_new_site_or_bypass_the_meal_interval() {
        let mut hunt = Hunt {
            next_eat: 25,
            ..Hunt::default()
        };
        hunt.reset_drop_search(Some(([1.0; 3], 60)));
        assert!(hunt.should_scan_drops(10));
        hunt.item = Some(42);
        assert!(approach(&mut hunt, true));
        assert!(!approach(&mut hunt, true));

        hunt.reset_drop_search(None);
        assert!(hunt.begin_drop_tick().is_none());
        assert_eq!(hunt.item, None);
        hunt.reset_drop_search(Some(([5.0; 3], 72)));
        assert_eq!(hunt.begin_drop_tick(), Some([5.0; 3]));
        assert!(hunt.should_scan_drops(12));
        assert!(hunt.should_request_move(|| true));
        assert_eq!(hunt.next_eat, 25);
    }
}

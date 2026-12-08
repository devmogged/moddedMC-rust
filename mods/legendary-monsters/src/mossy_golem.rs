//! Mossy Golem companion actions from Legendary Monsters 2.2.4.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::UNLOADED_STATE,
    content::World,
    entities::Entity,
    mob_ai::{Goal, goal_control, goal_phase},
    tags::Tags,
};

use crate::{
    CONTENT, EFFECTS, ENTITIES, MOB_AI, MOBS, ancient_guardian::combat, arena, companions,
    haunted_guard,
};

const GROWTH: u64 = 0x4c4d_9500;
const TARGET: u64 = 0x4c4d_9501;
const SMASH: u64 = 0x4c4d_9502;
const CHASE: u64 = 0x4c4d_9503;
const ATTACK_FLAGS: u32 = goal_control::MOVE | goal_control::LOOK | goal_control::JUMP;
const INITIAL_DELAY: u64 = 20;
const COOLDOWN: u64 = 260;
const PULSE_TICK: u8 = 14;
const ANIMATION_TICKS: u8 = 60;
const TRIGGER_RADIUS: i32 = 3;
const PULSE_RADIUS: i32 = 4;
const GROWTH_STAGES: u8 = 5;
const SMASH_TICKS: u8 = 35;
const SMASH_HIT_TICK: u8 = 12;
const SMASH_LOOK_TICKS: u8 = 20;
static TAGS: OnceLock<Tags> = OnceLock::new();
static CLOCKS: arena::Runtime<Clock> = arena::Runtime::new();

#[derive(Default)]
struct Clock {
    next: Option<u64>,
    frame: u8,
    smash: u8,
    repath: u64,
    events: [Option<i64>; 3],
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    Ok(())
}

pub const fn owns_goal(key: u64) -> bool {
    matches!(key, GROWTH | TARGET | SMASH | CHASE)
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = MOB_AI.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (key, priority, controls) in [
        (GROWTH, 1, ATTACK_FLAGS),
        (TARGET, 2, goal_control::TARGET),
        (SMASH, 1, ATTACK_FLAGS),
        (CHASE, 2, goal_control::MOVE | goal_control::LOOK),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: companions::MOSSY_GOLEM,
                key,
                priority,
                controls,
            },
        )?;
    }
    ai.on_hurt(registry, companions::MOSSY_GOLEM, crate::encounters::hurt)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    match key {
        GROWTH => growth_goal(phase, world, mob),
        TARGET => {
            if phase == goal_phase::TICK {
                select_defence_target(world, mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        SMASH => smash(phase, world, mob),
        CHASE => arena::chase(
            phase,
            world,
            mob,
            matches!(companions::command(mob), Some(1..=3)),
            || CLOCKS.with(mob, |clock| clock.repath).unwrap_or(u64::MAX),
            |repath| {
                CLOCKS.with(mob, |clock| clock.repath = repath);
            },
        ),
        _ => false,
    }
}

fn growth_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let now = moddedmc_api::tick_count();
    match phase {
        goal_phase::CAN_START => {
            CLOCKS.with(mob, |clock| {
                now >= *clock.next.get_or_insert(now + INITIAL_DELAY)
            }) == Some(true)
                && companions::command(mob) != Some(1)
                && mob
                    .view()
                    .is_some_and(|view| has_immature_crop(world, view.position))
        }
        goal_phase::CONTINUE => {
            CLOCKS.with(mob, |clock| clock.frame <= ANIMATION_TICKS) == Some(true)
        }
        goal_phase::START => {
            CLOCKS.with(mob, |clock| {
                clock.next = Some(now + COOLDOWN);
                clock.frame = 0;
            });
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            if CLOCKS.with(mob, |clock| {
                clock.frame = clock.frame.saturating_add(1);
                clock.frame == PULSE_TICK
            }) == Some(true)
                && let Some(view) = mob.view()
            {
                pulse(world, view.position);
            }
            false
        }
        _ => false,
    }
}

fn select_defence_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(ai), Some(mobs), Some(entities)) = (MOB_AI.get(), MOBS.get(), ENTITIES.get()) else {
        return;
    };
    let command = companions::command(mob);
    if matches!(command, Some(1 | 3)) {
        arena::hold(mob);
    }
    if matches!(command, Some(1 | 2)) {
        if ai.target(mob).is_some() {
            ai.set_target(world, mob, None);
        }
        return;
    }
    let owner = companions::owner(mob);
    let (owner_hit, owner_hurt) = owner
        .and_then(|owner| mobs.by_uuid(world, &owner))
        .and_then(|id| {
            entities.with_entity(world, id, |actor| {
                (mobs.last_hurt_mob(actor), mobs.last_hurt_by_mob(actor))
            })
        })
        .unwrap_or_default();
    let candidates = [owner_hit, owner_hurt, mobs.last_hurt_by_mob(mob)];
    let fresh = CLOCKS.with(mob, |clock| {
        candidates.map(|candidate| candidate.map(|(_, time)| time)) != clock.events
    }) == Some(true);
    if fresh {
        let previous = CLOCKS.with(mob, |clock| clock.events).unwrap_or_default();
        let selected = candidates
            .into_iter()
            .zip(previous)
            .find_map(|(candidate, previous)| {
                let (id, time) = candidate?;
                if Some(time) == previous || !arena::can_attack(mob, id) {
                    return None;
                }
                entities
                    .with_entity(world, id, |actor| {
                        (!allied_companion(owner, actor) && !mobs.allied(mob, actor)).then_some(id)
                    })
                    .flatten()
            });
        CLOCKS.with(mob, |clock| {
            clock.events = candidates.map(|candidate| candidate.map(|(_, time)| time))
        });
        if let Some(id) = selected {
            ai.set_target(world, mob, Some(id));
        }
    }
    if let Some(id) = ai.target(mob)
        && !arena::can_attack(mob, id)
    {
        ai.set_target(world, mob, None);
    }
}

fn allied_companion(owner: Option<[u8; 16]>, actor: Entity<'_>) -> bool {
    owner.is_some_and(|owner| {
        companions::owner(actor) == Some(owner)
            || MOBS.get().and_then(|mobs| mobs.uuid(actor)) == Some(owner)
    })
}

fn smash(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let can_attack = !matches!(companions::command(mob), Some(1 | 2));
    match phase {
        goal_phase::CAN_START => {
            can_attack
                && mob.view().is_some_and(|view| {
                    haunted_guard::target(world, mob)
                        .is_some_and(|(_, at)| arena::distance_squared(view.position, at) < 9.0)
                })
        }
        goal_phase::CONTINUE => {
            can_attack && CLOCKS.with(mob, |clock| clock.smash < SMASH_TICKS) == Some(true)
        }
        goal_phase::START => {
            CLOCKS.with(mob, |clock| clock.smash = 0);
            arena::hold(mob);
            false
        }
        goal_phase::TICK => {
            if let (Some(own), Some(frame)) = (
                mob.view(),
                CLOCKS.with(mob, |clock| {
                    clock.smash = clock.smash.saturating_add(1);
                    clock.smash
                }),
            ) {
                if frame < SMASH_LOOK_TICKS
                    && let Some((_, at)) = haunted_guard::target(world, mob)
                {
                    combat::face(mob, own.position, at);
                }
                if frame == SMASH_HIT_TICK {
                    hit(world, mob, own.position);
                }
            }
            false
        }
        _ => false,
    }
}

fn hit(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return;
    };
    let owner = companions::owner(mob);
    arena::sweep(world, mob, 4.0, 2.0, 180.0, |actor, _, _| {
        if mobs.kind(actor) != Some(companions::MOSSY_GOLEM) && !allied_companion(owner, actor) {
            ai.attack(world, mob, actor.id(), 7.5);
        }
    });
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            at,
            "minecraft:entity.dragon_fireball.explode",
            5,
            1.0,
            1.0,
        );
        effects.particles(world, "minecraft:poof", at, [1.5, 0.2, 1.5], 0.025, 10);
    }
}

pub fn damage_allowed(world: World<'_>, damage: &str) -> bool {
    if matches!(damage, "minecraft:fall" | "minecraft:trident") {
        return false;
    }
    let (Some(entities), Some((_, direct))) = (
        ENTITIES.get(),
        MOB_AI.get().and_then(|ai| ai.damage_source()),
    ) else {
        return true;
    };
    entities
        .with_entity(world, direct, |source| {
            !matches!(
                crate::vanilla_type_path(source.type_id()),
                "arrow" | "spectral_arrow" | "trident"
            )
        })
        .unwrap_or(true)
}

fn cells(at: [f64; 3], radius: i32) -> impl Iterator<Item = Pos> {
    let [x, y, z] = at.map(|coordinate| coordinate.floor() as i32);
    (-radius..=radius).flat_map(move |dy| {
        (-radius..=radius).flat_map(move |dx| {
            (-radius..=radius).map(move |dz| Pos {
                x: x + dx,
                y: y + dy,
                z: z + dz,
            })
        })
    })
}

fn age_property(description: &str) -> Option<(&str, &str, u8)> {
    let (_, tail) = description
        .split_once("[age=")
        .or_else(|| description.split_once(",age="))?;
    let end = tail.find([',', ']'])?;
    let age = tail[..end].parse().ok()?;
    let age_start = description.len() - tail.len();
    Some((&description[..age_start], &tail[end..], age))
}

fn growth(world: World<'_>, pos: Pos, crop_only: bool) -> Option<(u32, u32)> {
    let content = CONTENT.get()?;
    let mut state = UNLOADED_STATE;
    if !world.read(&[pos], std::slice::from_mut(&mut state)) || state == UNLOADED_STATE {
        return None;
    }
    let description = content.describe_state(state)?;
    if crop_only {
        let id = description.split_once('[')?.0;
        if !TAGS.get()?.contains("block", "minecraft:crops", id) {
            return None;
        }
    }
    let (start, tail, age) = age_property(&description)?;
    let state_at_age = |age| content.state(&format!("{start}{age}{tail}"));
    for max in [7, 5, 3, 2, 1] {
        if state_at_age(max).is_some() {
            if age < max && (crop_only || matches!(max, 3 | 5 | 7)) {
                return state_at_age((age + GROWTH_STAGES).min(max)).map(|next| (state, next));
            }
            return None;
        }
    }
    None
}

fn has_immature_crop(world: World<'_>, at: [f64; 3]) -> bool {
    cells(at, TRIGGER_RADIUS).any(|pos| growth(world, pos, true).is_some())
}

fn pulse(world: World<'_>, at: [f64; 3]) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, at, "minecraft:item.bone_meal.use", 5, 2.0, 0.75);
        effects.particles(
            world,
            "minecraft:happy_villager",
            at,
            [1.0, 0.2, 1.0],
            0.0,
            20,
        );
    }
    for pos in cells(at, PULSE_RADIUS) {
        if let Some((current, next)) = growth(world, pos, false) {
            world.compare_state(pos, current, next);
        }
    }
}

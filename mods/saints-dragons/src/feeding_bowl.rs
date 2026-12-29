//! DragonFeedingBowlBlock and DragonFeedingBowlBlockEntity (1.0.0c).
//! The block state is authoritative. The per-world index contains positions only.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{CONTENT, MOBS, STACKS, eggs, taming};

pub const ID: &str = "saintsdragons:dragon_feeding_bowl";
pub const CAPACITY: usize = 24;
const STACK_LIMIT: usize = 16;
const RADIUS_SQUARED: f64 = 512.0 * 512.0;
type States = [u32; CAPACITY + 1];

fn states() -> Option<&'static States> {
    static STATES: OnceLock<States> = OnceLock::new();
    if let Some(states) = STATES.get() {
        return Some(states);
    }
    let content = CONTENT.get()?;
    let mut ids = [0; CAPACITY + 1];
    for (count, id) in ids.iter_mut().enumerate() {
        *id = content.state(&format!("{ID}[meals={count}]"))?;
    }
    Some(STATES.get_or_init(|| ids))
}

fn meals(states: &States, state: u32) -> Option<usize> {
    states.iter().position(|&id| id == state)
}

#[derive(Serialize, Deserialize)]
struct Stack {
    id: String,
    #[serde(default)]
    count: i32,
}

fn stack(count: usize) -> Vec<u8> {
    fastnbt::to_bytes(&Stack {
        id: taming::HEARTY_MEAL.into(),
        count: count as i32,
    })
    .expect("plain hearty meal")
}

#[derive(Debug, PartialEq)]
enum Action {
    Insert,
    Withdraw,
    Full,
    Pass,
}

fn action(stored: usize, held: Option<&str>, main: bool, offhand_meal: bool) -> Action {
    match held {
        Some(taming::HEARTY_MEAL) if stored == CAPACITY => Action::Full,
        Some(taming::HEARTY_MEAL) => Action::Insert,
        None if main && stored > 0 && !offhand_meal => Action::Withdraw,
        _ => Action::Pass,
    }
}

pub fn use_block(click: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let ids = states()?;
    let stored = meals(ids, click.state)?;
    let player = click.player?;
    let held = if click.with_item {
        if click.stack.count() == 0 {
            None
        } else {
            Some(fastnbt::from_bytes::<Stack>(&click.stack.read()?).ok()?.id)
        }
    } else {
        // useWithoutItem supplies a synthetic empty stack even when holding a non-meal.
        player.player_inventory_item(player.player_selected_slot()?)
    };
    let offhand_meal = held.is_none()
        && click.main_hand
        && player.player_inventory_item(40).as_deref() == Some(taming::HEARTY_MEAL);
    let replace = |next: usize| {
        click
            .world
            .compare_state(click.position, click.state, ids[next])
    };
    match action(stored, held.as_deref(), click.main_hand, offhand_meal) {
        Action::Pass => return Some(BlockUseResult::Pass),
        Action::Full => (),
        Action::Insert => {
            if !click.with_item {
                return Some(BlockUseResult::Pass);
            }
            if replace(stored + 1) && !click.creative {
                click.stack.shrink(1);
            }
        }
        Action::Withdraw => {
            // give uses vanilla inventory insertion and drops overflow.
            if replace(stored - 1) && !click.give(&stack(1)) {
                click
                    .world
                    .compare_state(click.position, ids[stored - 1], click.state);
                return Some(BlockUseResult::Fail);
            }
        }
    }
    Some(BlockUseResult::Success)
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5)
}

fn drops(stored: usize) -> impl Iterator<Item = Vec<u8>> {
    (0..stored)
        .step_by(STACK_LIMIT)
        .map(move |start| stack((stored - start).min(STACK_LIMIT)))
}

pub fn replaced(world: World<'_>, event: &ContentEvent) {
    if event.reason != content::STATE_CHANGED {
        return;
    }
    let (Some(ids), Some(stacks)) = (states(), STACKS.get()) else {
        return;
    };
    if let Some(stored) = meals(ids, event.previous)
        && meals(ids, event.state).is_none()
    {
        for drop in drops(stored) {
            stacks.spawn(world, center(event.position), [0.0, 0.2, 0.0], &drop);
        }
    }
}

type Bowls = HashMap<usize, Arc<HashSet<Pos>>>;
static LOADED: LazyLock<Mutex<Bowls>> = LazyLock::new(Default::default);

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Some(ids) = states() else { return };
    let mut worlds = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let positions = Arc::make_mut(worlds.entry(world.id()).or_default());
    for event in events {
        if event.reason == content::NEIGHBOR_CHANGED {
            continue;
        }
        if event.reason != content::UNLOADED && meals(ids, event.state).is_some_and(|n| n > 0) {
            positions.insert(event.position);
        } else {
            positions.remove(&event.position);
        }
    }
}

fn closest(
    dragon: [f64; 3],
    positions: impl IntoIterator<Item = Pos>,
    mut read: impl FnMut(Pos) -> Option<usize>,
) -> Option<(Pos, usize)> {
    let mut best = None;
    let mut limit = RADIUS_SQUARED;
    for pos in positions {
        let [x, y, z] = center(pos);
        let distance = (x - dragon[0]).powi(2) + (y - dragon[1]).powi(2) + (z - dragon[2]).powi(2);
        if distance <= limit
            && let Some(count @ 1..) = read(pos)
        {
            best = Some((pos, count));
            limit = distance;
        }
    }
    best
}

fn take_meal(world: World<'_>, dragon: [f64; 3]) -> bool {
    let Some(ids) = states() else { return false };
    let positions = LOADED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&world.id())
        .cloned();
    let Some(positions) = positions else {
        return false;
    };
    let Some((pos, count)) = closest(dragon, positions.iter().copied(), |pos| {
        let mut state = [content::UNLOADED_STATE];
        world
            .read(&[pos], &mut state)
            .then(|| meals(ids, state[0]))?
    }) else {
        return false;
    };
    world.compare_state(pos, ids[count], ids[count - 1])
}

// HeartyDragonMealItem.DRAGON_EFFECTS. Nulljaw gets hunger only.
fn effects(species: &str) -> Option<(f32, bool)> {
    match species {
        "atroxiia" | "sylvestria" => Some((28.0, false)),
        "cindervane" => Some((15.0, true)),
        "hakuguma" => Some((20.0, false)),
        "ignivorus" => Some((30.0, true)),
        "raevyx" | "volitans" => Some((28.0, true)),
        "stegonaut" => Some((18.0, false)),
        "varasuchus" => Some((35.0, true)),
        _ => None,
    }
}

fn due(age: i32) -> bool {
    age % 80 == 0
}

pub fn feed(world: World<'_>, mob: Entity<'_>, species: &str) -> bool {
    if !mob.age().is_some_and(due) || mob.flags() & moddedmc_api::abi::ENTITY_ALIVE == 0 {
        return false;
    }
    let (Some(mobs), Some(view)) = (MOBS.get(), mob.view()) else {
        return false;
    };
    if mobs.health(mob).is_none_or(|(hp, _)| hp <= 0.0) || !take_meal(world, view.position) {
        return false;
    }
    crate::visuals::interaction_eat(world, mob, species);
    crate::audio::eat_sound(world, mob, Some(species));
    if let Some((heal, regenerate)) = effects(species) {
        let baby = eggs::is_juvenile(mob);
        let regenerate = if baby {
            species == "raevyx"
        } else {
            regenerate
        };
        if regenerate {
            mob.add_effect("minecraft:regeneration", 200, 1, false, true);
        }
        if baby {
            if eggs::feed_growth(world, mob, species, 4800).is_some() {
                taming::feed_particles(world, mob, true);
            }
        } else {
            mobs.heal(mob, heal);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meal_in_either_hand_takes_priority_and_full_bowl_consumes_the_click_only() {
        for main in [true, false] {
            assert_eq!(
                action(23, Some(taming::HEARTY_MEAL), main, false),
                Action::Insert
            );
            assert_eq!(
                action(24, Some(taming::HEARTY_MEAL), main, false),
                Action::Full
            );
        }
        assert_eq!(action(0, None, true, false), Action::Pass);
        assert_eq!(action(1, None, true, true), Action::Pass);
        assert_eq!(action(1, None, false, false), Action::Pass);
        assert_eq!(action(1, Some("minecraft:beef"), true, false), Action::Pass);
        assert_eq!(action(24, None, true, false), Action::Withdraw);
    }

    #[test]
    fn checks_use_the_dragon_age_every_eighty_ticks() {
        assert_eq!(
            (1..=241).filter(|&age| due(age)).collect::<Vec<_>>(),
            [80, 160, 240]
        );
    }

    #[test]
    fn breaks_return_exact_meal_stacks() {
        for stored in 0..=24 {
            let mut total = 0;
            for bytes in drops(stored) {
                let drop: Stack = fastnbt::from_bytes(&bytes).unwrap();
                assert_eq!(drop.id, taming::HEARTY_MEAL);
                assert!((1..=16).contains(&drop.count));
                total += drop.count;
            }
            assert_eq!(total as usize, stored);
        }
    }

    #[test]
    fn radius_includes_boundary_and_ignores_unloaded_or_empty_bowls() {
        let at = |x| Pos { x, y: 0, z: 0 };
        let dragon = center(at(0));
        let read = |pos: Pos| match pos.x {
            1 => None,
            2 => Some(0),
            _ => Some(3),
        };
        assert_eq!(closest(dragon, [at(513), at(1), at(2)], read), None);
        assert_eq!(
            closest(dragon, [at(512), at(1), at(2)], read),
            Some((at(512), 3))
        );
        assert_eq!(
            closest(dragon, [at(4), at(1), at(-3), at(5)], read),
            Some((at(-3), 3))
        );
    }

    #[test]
    fn adult_meal_effects_are_independent_of_direct_interaction_handlers() {
        assert_eq!(effects("nulljaw"), None);
        assert_eq!(effects("hakuguma"), Some((20.0, false)));
        assert_eq!(effects("varasuchus"), Some((35.0, true)));
        assert_eq!(effects("raevyx"), Some((28.0, true)));
        assert_eq!(effects("stegonaut"), Some((18.0, false)));
    }
}

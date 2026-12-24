//! Use the server's own goal selector and navigator in place of a fake player.
use crate::distance_squared as distance;
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    effects::{self, Effects, SOUND_NEUTRAL},
    entities::{self, ENTITY_ALIVE, ENTITY_SNEAKING, Entities, EntitiesExtension, Entity},
    equipment::{self, Equipment, Slot},
    mob_ai::{
        self, Goal, MobAi, MobAiExtension, goal_control, goal_phase, native_target_predicate,
    },
    mobs::{self, Mobs, MobsExtension},
    tags,
};

use super::{Trough, read};
use crate::{item_id, world_generation::JavaRandom};

const GIVE_UP: u64 = 400;
const LOVE_TICKS: i32 = 600;
const LOVE_HEARTS: u8 = 18;

struct Config {
    range: f64,
    cooldown: u64,
    max_animals: usize,
    love_chance: f64,
    look_chance: f64,
}

impl Config {
    fn load() -> Self {
        let json = std::fs::read_to_string(moddedmc_api::data_dir().join("feeding-trough.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .unwrap_or_default();
        Self {
            range: json["range"]
                .as_f64()
                .filter(|r| r.is_finite() && *r >= 0.)
                .unwrap_or(10.),
            cooldown: json["cooldown"].as_u64().filter(|t| *t >= 1).unwrap_or(30),
            max_animals: json["maxAnimals"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(32),
            love_chance: json["loveChance"]
                .as_f64()
                .filter(|p| *p > 0. && *p <= 1.)
                .unwrap_or(0.333333333),
            look_chance: json["lookChance"].as_f64().unwrap_or(0.015),
        }
    }
}

struct Host {
    ai: MobAi,
    control: mob_ai::GoalControl,
    mobs: Mobs,
    entities: Entities,
    effects: Effects,
    equipment: Equipment,
    config: Config,
}

static HOST: OnceLock<Host> = OnceLock::new();

// Match each carrier's temptation priority and speed. Native panic and mating
// goals still interrupt the trip. An animal must also accept the item as food.
const ANIMALS: &[(&str, u32, f64)] = &[
    ("minecraft:cow", 3, 1.25),
    ("minecraft:mooshroom", 3, 1.25),
    ("minecraft:chicken", 3, 1.),
    ("minecraft:pig", 4, 1.2),
    ("minecraft:sheep", 3, 1.1),
    ("minecraft:rabbit", 3, 1.),
    ("minecraft:bee", 3, 1.25),
    ("minecraft:turtle", 2, 1.1),
    ("minecraft:horse", 3, 1.25),
    ("minecraft:donkey", 3, 1.25),
    ("minecraft:mule", 3, 1.25),
    ("minecraft:llama", 5, 1.25),
    ("minecraft:trader_llama", 5, 1.25),
    ("minecraft:panda", 4, 1.),
    ("minecraft:strider", 3, 1.4),
    ("minecraft:cat", 4, 0.6),
    ("minecraft:ocelot", 3, 0.6),
    ("minecraft:zombie_horse", 3, 1.25),
];

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_collision_envelope()?;
    content.require_extension(WorldExtension::ClipColliders)?;
    content.require_extension(WorldExtension::RandomDistributions)?;
    content.require_extension(WorldExtension::Random)?;
    let entities = entities::require()?;
    entities.require_registry_id()?;
    for ext in [
        EntitiesExtension::Movement,
        EntitiesExtension::AnimalClass,
        EntitiesExtension::MobGeometry,
        EntitiesExtension::EntityEvents,
        EntitiesExtension::Players,
    ] {
        entities.require_extension(ext)?;
    }
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::AgeAndBreeding)?;
    mobs.require_extension(MobsExtension::Taming)?;
    let equipment = equipment::require()?;
    equipment.require_living_hands()?;
    equipment.require_living_slot_wear()?;
    let ai = mob_ai::require()?;
    let control = mob_ai::require_goal_control()?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    let effects = effects::require()?;
    effects.require_item_stack_particles()?;
    tags::require()?;
    let _ = HOST.set(Host {
        entities,
        ai,
        control,
        mobs,
        effects,
        equipment,
        config: Config::load(),
    });
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (index, &(kind, priority, _)) in ANIMALS.iter().enumerate() {
        host.ai.add_vanilla_goal(
            reg,
            &Goal {
                kind,
                key: index as u64,
                priority,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::CHECK_DORMANT,
            },
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Target {
    pos: Pos,
    incarnation: u64,
    until: u64,
    ready: u64,
}

#[derive(Default)]
struct Index {
    time: u64,
    blocks: HashMap<Pos, (u64, u64)>,
    targets: HashMap<i32, Target>,
}

static INDEX: OnceLock<Mutex<HashMap<usize, Index>>> = OnceLock::new();

fn with_index<T>(world: World<'_>, f: impl FnOnce(&mut Index) -> T) -> Option<T> {
    let mut worlds = INDEX.get()?.lock().unwrap_or_else(PoisonError::into_inner);
    Some(f(worlds.get_mut(&world.id())?))
}

/// The active entity callback only visits ticking chunks. A stale entry is
/// never sufficient to feed an animal, the cell is rechecked on each use.
pub(crate) fn tick(world: World<'_>, _: i64, pos: Pos, state: u32, incarnation: u64) {
    let now = moddedmc_api::tick_count();
    let mut worlds = INDEX
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let index = worlds.entry(world.id()).or_default();
    if now != index.time {
        index.time = now;
        index
            .blocks
            .retain(|_, (_, last)| now.saturating_sub(*last) <= 1);
        index
            .targets
            .retain(|_, target| now < target.until || now < target.ready);
    }
    index.blocks.insert(pos, (incarnation, now));
    drop(worlds);
    // A checkpoint can land between an inventory write and its derived state.
    if now.is_multiple_of(20)
        && let Some((before, trough)) = read(world, pos)
        && before.state == state
        && super::states().is_some_and(|ids| ids[usize::from(trough.full())] != state)
    {
        super::refresh(world, pos, &before, &trough);
    }
}

fn block_distance(pos: Pos, at: [f64; 3]) -> f64 {
    distance([pos.x, pos.y, pos.z].map(f64::from), at.map(f64::floor))
}

fn target(host: &Host, world: World<'_>, id: i32, at: [f64; 3], start: bool) -> Option<Target> {
    let now = moddedmc_api::tick_count();
    let range_sq = host.config.range.powi(2);
    let candidate = with_index(world, |index| {
        if let Some(target) = index.targets.get(&id) {
            if target.ready > now {
                return None;
            }
            if target.until > now && block_distance(target.pos, at) <= range_sq {
                return Some((*target, false));
            }
        }
        if !start {
            return None;
        }
        let (&pos, &(incarnation, _)) = index
            .blocks
            .iter()
            .filter(|(pos, (_, last))| {
                now.saturating_sub(*last) <= 1 && block_distance(**pos, at) <= range_sq
            })
            .min_by_key(|(pos, _)| (block_distance(**pos, at) as u64, pos.x, pos.y, pos.z))?;
        Some((
            Target {
                pos,
                incarnation,
                until: now + GIVE_UP,
                ready: now,
            },
            true,
        ))
    })??;
    if candidate.1 && f64::from(world.random_float()?) > host.config.look_chance * 20. {
        return None;
    }
    Some(candidate.0)
}

fn first_food(
    host: &Host,
    animal: Entity<'_>,
    trough: &Trough,
    accepts: impl Fn(&str) -> bool,
) -> Option<usize> {
    trough.slots.iter().position(|slot| {
        slot.as_ref()
            .and_then(|stack| item_id(stack))
            .is_some_and(|id| host.mobs.is_breeding_food(animal, &id) && accepts(&id))
    })
}

fn tempting_food(host: &Host, animal: Entity<'_>, trough: &Trough) -> Option<usize> {
    let tag = match animal.registry_id() {
        "minecraft:horse" | "minecraft:donkey" | "minecraft:mule" => {
            Some("minecraft:horse_tempt_items")
        }
        "minecraft:llama" | "minecraft:trader_llama" => Some("minecraft:llama_tempt_items"),
        "minecraft:strider" => Some("minecraft:strider_tempt_items"),
        _ => None,
    };
    first_food(host, animal, trough, |id| {
        tag.is_none_or(|tag| tags::require().is_ok_and(|t| t.contains("item", tag, id)))
    })
}

fn feeding_food(host: &Host, animal: Entity<'_>, trough: &Trough) -> Option<usize> {
    // Released tryFeedingAnimal deliberately walks physical slots again
    // using only Animal.isFood. It may pay an earlier ordinary food while a
    // different slot holds the actual TemptGoal lure.
    first_food(host, animal, trough, |_| true)
}

// The native mod goal is registered before equal-priority vanilla goals;
// the released injection, in contrast, only runs when the real temptation
// lookup failed. For the exact equine tag, respect genuine held lures first.
// This covers release-standard player visibility; new 26.3 MobVisibility
// component policies and different species' native targeting remain separate.
fn real_equine_lure(host: &Host, world: World<'_>, animal: Entity<'_>, at: [f64; 3]) -> bool {
    if !matches!(
        animal.registry_id(),
        "minecraft:horse" | "minecraft:donkey" | "minecraft:mule"
    ) {
        return false;
    }
    let (Some(range), Ok(tags)) = (
        animal.attribute_value("minecraft:tempt_range"),
        tags::require(),
    ) else {
        return false;
    };
    if !range.is_finite() || range <= 0. {
        return false;
    }
    host.entities.players(world).into_iter().any(|id| {
        host.entities.with_entity(world, id, |player| {
            if player.flags() & ENTITY_ALIVE == 0
                || host.mobs.game_mode(player).is_none_or(|mode| mode == 3)
            {
                return false;
            }
            let Some(view) = player.view() else {
                return false;
            };
            let dist = distance(at, view.position);
            if dist > range * range
                || ![true, false].into_iter().any(|main| {
                    host.equipment
                        .living_held_item(player, main)
                        .is_some_and(|item| {
                            tags.contains("item", "minecraft:horse_tempt_items", &item)
                        })
                })
            {
                return false;
            }
            let flags = host.control.target_predicates(animal, id);
            if flags & native_target_predicate::VALID == 0 {
                return false;
            }
            let mut visibility = if player.flags() & ENTITY_SNEAKING == 0 {
                1.0
            } else {
                0.8
            };
            if flags & native_target_predicate::INVISIBLE != 0 {
                let worn = [Slot::Head, Slot::Chest, Slot::Legs, Slot::Feet]
                    .into_iter()
                    .filter(|&slot| host.equipment.living_slot_stack(player, slot).is_some())
                    .count();
                visibility *= 0.7 * f64::from((worn as f32 / 4.0).max(0.1));
            }
            dist <= (range * visibility).max(2.0).powi(2)
        }) == Some(true)
    })
}

fn eligible(host: &Host, animal: Entity<'_>) -> bool {
    animal.flags() & ENTITY_ALIVE != 0
        && host.mobs.age(animal) == Some(0)
        && host.mobs.is_in_love(animal) == Some(false)
}

pub(crate) fn goal(phase: u32, key: u64, world: World<'_>, animal: Entity<'_>) -> bool {
    if phase == goal_phase::IS_DORMANT {
        return INDEX.get().is_none();
    }
    if INDEX.get().is_none() {
        return false;
    }
    let Some(host) = HOST.get() else { return false };
    match phase {
        goal_phase::STOP => {
            host.ai.stop(animal);
            false
        }
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            let Some(view) = animal.view() else {
                return false;
            };
            if real_equine_lure(host, world, animal, view.position) {
                return false;
            }
            let Some(target) = target(
                host,
                world,
                animal.id(),
                view.position,
                phase == goal_phase::CAN_START,
            ) else {
                return false;
            };
            if !eligible(host, animal) {
                return false;
            }
            let Some((before, trough)) = read(world, target.pos) else {
                return false;
            };
            if before.incarnation != target.incarnation
                || tempting_food(host, animal, &trough).is_none()
            {
                with_index(world, |index| index.targets.remove(&animal.id()));
                return false;
            }
            // The exact released TroughPointer calls tryEatingOrTickCooldown
            // before its collider/visibility ray. A genuine near animal pays
            // here even when the trough is occluded; only pursuit needs sight.
            if feeding_reach(animal, target.pos, view.position) == Some(true)
                && pay_feed(host, world, animal, target, phase == goal_phase::CONTINUE)
            {
                return false;
            }
            let Some(eye) = animal.eye_height() else {
                return false;
            };
            let mut eyes = view.position;
            eyes[1] += eye;
            let mut destination = target.pos.center();
            destination[1] -= 0.4375;
            if !world
                .clip_colliders(eyes, destination)
                .is_some_and(|hit| hit.hit && hit.block == target.pos)
            {
                return false;
            }
            with_index(world, |index| index.targets.insert(animal.id(), target));
            true
        }
        goal_phase::TICK => {
            if let Some(t) =
                with_index(world, |index| index.targets.get(&animal.id()).copied()).flatten()
                // The selector can tick a running goal before it calls CONTINUE again.
                && (t.ready..t.until).contains(&moddedmc_api::tick_count())
                && eligible(host,animal)
                && let Some(&(_, _, speed)) = ANIMALS.get(key as usize)
            {
                approach(host, world, animal, t, speed);
            }
            true
        }
        _ => true,
    }
}

fn feeding_reach(animal: Entity<'_>, pos: Pos, at: [f64; 3]) -> Option<bool> {
    let body = animal.body()?;
    let width = body.max[0] - body.min[0];
    Some(distance(at, pos.center()) < (0.5 + width * 1.8).powi(2))
}

fn approach(host: &Host, world: World<'_>, animal: Entity<'_>, target: Target, speed: f64) {
    let Some(view) = animal.view() else {
        return;
    };
    if real_equine_lure(host, world, animal, view.position) {
        return;
    }
    match feeding_reach(animal, target.pos, view.position) {
        Some(true) => {
            pay_feed(host, world, animal, target, true);
        }
        Some(false) => {
            let center = target.pos.center();
            host.ai.look_at(animal, center);
            host.ai.walk_to(animal, center, speed);
        }
        None => {}
    }
}

fn pay_feed(
    host: &Host,
    world: World<'_>,
    animal: Entity<'_>,
    mut target: Target,
    stop_navigation: bool,
) -> bool {
    let Some((before, mut trough)) = read(world, target.pos) else {
        return false;
    };
    if before.incarnation != target.incarnation || tempting_food(host, animal, &trough).is_none() {
        return false;
    }
    let Some(slot) = feeding_food(host, animal, &trough) else {
        return false;
    };
    let Some(item) = trough.consume(slot) else {
        return false;
    };
    let mut rng = JavaRandom::new(trough.seed);
    trough.seed = rng.next_long();
    let love = rng.next_double() < host.config.love_chance;
    if !trough.save(world, target.pos, &before) {
        return false;
    }
    let now = moddedmc_api::tick_count();
    target.ready = now.saturating_add(if love { 1 } else { host.config.cooldown });
    target.until = now;
    with_index(world, |index| index.targets.insert(animal.id(), target));
    // A new candidate may feed before it ever becomes an active goal; do not
    // stop a different navigation there. A continuing/active trough may stop.
    if stop_navigation {
        host.ai.stop(animal);
    }
    eating(host.effects, world, animal, &item);
    if love && within_limit(host, world, target.pos) && host.mobs.set_love_ticks(animal, LOVE_TICKS)
    {
        animal.broadcast_event(LOVE_HEARTS);
    }
    true
}

fn within_limit(host: &Host, world: World<'_>, pos: Pos) -> bool {
    let min = [pos.x, pos.y, pos.z].map(f64::from);
    let range = host.config.range;
    let mut animals = 0;
    for id in host.entities.entities_in(
        world,
        min.map(|n| n - range),
        min.map(|n| n + 1. + range),
        -1,
    ) {
        if host
            .entities
            .with_entity(world, id, |a| a.is_animal() == Some(true))
            == Some(true)
        {
            animals += 1;
            if animals > host.config.max_animals {
                return false;
            }
        }
    }
    true
}

fn eating(effects: Effects, world: World<'_>, animal: Entity<'_>, stack: &[u8]) {
    let (Some(view), Some(height)) = (animal.view(), animal.eye_height()) else {
        return;
    };
    let random = || world.random_float().unwrap_or_default();
    effects.play_sound(
        world,
        view.position,
        "minecraft:entity.generic.eat",
        SOUND_NEUTRAL,
        if world.random_int(2) == Some(0) {
            0.5
        } else {
            1.
        },
        (random() - random()) * 0.2 + 1.,
    );
    let (sp, cp) = (-f64::from(view.pitch).to_radians()).sin_cos();
    let (sy, cy) = (-f64::from(view.yaw).to_radians()).sin_cos();
    let rotate = |x: f64, y: f64, z: f64| {
        let z1 = z * cp - y * sp;
        [x * cy + z1 * sy, y * cp + z * sp, z1 * cy - x * sy]
    };
    for _ in 0..16 {
        let mut direction = rotate(
            (f64::from(random()) - 0.5) * 0.1,
            world.random_double().unwrap_or_default() * 0.1 + 0.1,
            0.,
        );
        direction[1] += 0.05;
        let offset = rotate(
            (f64::from(random()) - 0.5) * 0.3,
            -f64::from(random()) * 0.6 - 0.3,
            0.6,
        );
        let [x, y, z] = view.position;
        effects.item_stack_particles(
            world,
            stack,
            [x + offset[0], y + height + offset[1], z + offset[2]],
            direction,
            0.,
            1,
            None,
        );
    }
}

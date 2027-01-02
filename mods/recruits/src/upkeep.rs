//! Owner-assigned upkeep destinations and the source supply visit.
use std::sync::OnceLock;

use moddedmc_api::{
    Command, InterfaceUnavailable, Pos,
    commands::{Argument, Commands, Node},
    containers::{self, Container, Containers, EntityMobExtract, MobExtract, NO_FACE},
    content::World,
    entities::{ENTITY_ALIVE, Entity, EntityBody},
    mob_ai::goal_phase,
    stacks,
};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai, claim_protection, config,
    model::{Order, Recruit, item_id},
    units,
};

const FIRST: u64 = 1290;
const COOLDOWN: u16 = 3000;
const FORCED_FLAG: u16 = 1 << 15;
// RecruitUpkeepPosGoal.tick takes at most three items per visit. Each
// extraction journals one stack, so a crash can split that visit.
const FOOD_PER_VISIT: u8 = 3;
const FOOD_SHIFT: u32 = 13;
const FOOD_MASK: u16 = 0b11 << FOOD_SHIFT;
static CONTAINERS: OnceLock<Containers> = OnceLock::new();
static EXTRACT: OnceLock<MobExtract> = OnceLock::new();
static ENTITY_EXTRACT: OnceLock<EntityMobExtract> = OnceLock::new();

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Upkeep {
    pub position: Pos,
    pub dimension: String,
    pub cooldown: u16,
    pub forced: bool,
    pub food_collected: u8,
    pub entity: Option<[u8; 16]>,
}

impl Upkeep {
    pub(crate) fn finish_visit(&mut self) {
        self.cooldown = COOLDOWN;
        self.forced = false;
        self.food_collected = 0;
    }

    fn remaining_food(&self) -> u32 {
        u32::from(FOOD_PER_VISIT - self.food_collected)
    }

    fn deferred_food(&self, remaining: u32, resumed: bool) -> Option<Box<Self>> {
        if resumed || remaining == 0 || remaining > self.remaining_food() {
            return None;
        }
        let mut pending = Box::new(self.clone());
        pending.food_collected = FOOD_PER_VISIT - remaining as u8;
        Some(pending)
    }

    fn record_food(&mut self, amount: u32) -> bool {
        if amount == 0 || amount > self.remaining_food() {
            return false;
        }
        self.food_collected += amount as u8;
        if self.food_collected == FOOD_PER_VISIT {
            // Publish completion in the very same image as the last debit.
            self.finish_visit();
        }
        true
    }

    pub fn encode(&self, bytes: &mut Vec<u8>) {
        for value in [self.position.x, self.position.y, self.position.z] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        // Existing saves used only 0..=3000 and the forced flag. Their
        // representation stays identical until a partial visit is committed.
        let flags = self.cooldown
            | (u16::from(self.food_collected) << FOOD_SHIFT)
            | if self.forced { FORCED_FLAG } else { 0 };
        bytes.extend_from_slice(&flags.to_le_bytes());
        bytes.extend_from_slice(self.dimension.as_bytes());
        if let Some(entity) = self.entity {
            bytes.push(0);
            bytes.extend_from_slice(&entity);
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let coordinate = |offset| {
            Some(i32::from_le_bytes(
                bytes.get(offset..offset + 4)?.try_into().ok()?,
            ))
        };
        let position = Pos {
            x: coordinate(0)?,
            y: coordinate(4)?,
            z: coordinate(8)?,
        };
        let flags = u16::from_le_bytes(bytes.get(12..14)?.try_into().ok()?);
        let cooldown = flags & !(FORCED_FLAG | FOOD_MASK);
        let food_collected = ((flags & FOOD_MASK) >> FOOD_SHIFT) as u8;
        let tail = bytes.get(14..)?;
        let (dimension, entity) = match tail.iter().position(|byte| *byte == 0) {
            Some(index) => (
                std::str::from_utf8(&tail[..index]).ok()?,
                Some(tail.get(index + 1..)?.try_into().ok()?),
            ),
            None => (std::str::from_utf8(tail).ok()?, None),
        };
        if cooldown > COOLDOWN
            || food_collected >= FOOD_PER_VISIT
            || dimension.is_empty()
            || dimension.len() > 128
            || !dimension.contains(':')
            || !dimension
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b":_./-".contains(&c))
            || [position.x, position.y, position.z]
                .iter()
                .any(|v| v.unsigned_abs() >= 30_000_000)
        {
            return None;
        }
        Some(Self {
            position,
            dimension: dimension.to_owned(),
            cooldown,
            forced: flags & FORCED_FLAG != 0,
            food_collected,
            entity,
        })
    }
}

pub fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = CONTAINERS.set(containers::require()?);
    let _ = EXTRACT.set(containers::require_mob_extract()?);
    let _ = ENTITY_EXTRACT.set(containers::require_entity_mob_extract()?);
    Ok(())
}

pub fn register(nodes: &mut Vec<Node<'static>>, group: u32) {
    for (index, scope) in [None, Some(group)].into_iter().enumerate() {
        let root = nodes.len() as u32;
        nodes.push(Node {
            parent: scope,
            name: "upkeep",
            argument: Argument::Literal,
            tag: None,
        });
        let mut parent = root;
        for (i, name) in ["x", "y", "z"].into_iter().enumerate() {
            let next = nodes.len() as u32;
            nodes.push(Node {
                parent: Some(parent),
                name,
                argument: Argument::Integer {
                    min: -29_999_999,
                    max: 29_999_999,
                },
                tag: (i == 2).then_some(FIRST + index as u64),
            });
            parent = next;
        }
        nodes.push(Node {
            parent: scope,
            name: "upkeep-clear",
            argument: Argument::Literal,
            tag: Some(FIRST + 2 + index as u64),
        });
        let root = nodes.len() as u32;
        nodes.push(Node {
            parent: scope,
            name: "upkeep-entity",
            argument: Argument::Literal,
            tag: None,
        });
        nodes.push(Node {
            parent: Some(root),
            name: "source",
            argument: Argument::Entity,
            tag: Some(FIRST + 4 + index as u64),
        });
    }
}

pub fn handles(tag: u64) -> bool {
    (FIRST..FIRST + 6).contains(&tag)
}

fn center(position: Pos) -> [f64; 3] {
    position.center()
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn within_visit_radius(distance_squared: f64, mobile: bool) -> bool {
    if mobile {
        // RecruitUpkeepEntityGoal.tick uses a strict squared cutoff.
        distance_squared < 50.0
    } else {
        distance_squared <= 9.0
    }
}

fn block_at(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}

fn mobile_id(world: World<'_>, uuid: &[u8; 16]) -> Option<i32> {
    MOBS.get()?.by_uuid(world, uuid)
}

// RecruitUpkeepEntityGoal.findEntity searches the recruit's collision box
// inflated by 100 on each axis. This is not the stationary goal's sphere.
fn mobile_in_range(observer: EntityBody, source: EntityBody) -> bool {
    let (min, max) = units::army_command_bounds(observer.min, observer.max);
    (0..3).all(|axis| source.max[axis] > min[axis] && source.min[axis] < max[axis])
}

// The command and the visiting recruit each search from their own body.
// The commander's waypoint check supplies its own stricter range instead.
fn target_position(
    world: World<'_>,
    target: &Upkeep,
    observer: Option<Entity<'_>>,
) -> Option<[f64; 3]> {
    if world.dimension_id() != Some(target.dimension.as_str()) {
        return None;
    }
    let Some(uuid) = &target.entity else {
        let location = center(target.position);
        if let Some(actor) = observer
            && distance(actor.view()?.position, location) > 10000.0
        {
            return None;
        }
        return Some(location);
    };
    ENTITIES
        .get()?
        .with_entity(world, mobile_id(world, uuid)?, |source| {
            if ENTITY_EXTRACT.get()?.slots(source) == 0 {
                return None;
            }
            if let Some(actor) = observer
                && !mobile_in_range(actor.body()?, source.body()?)
            {
                return None;
            }
            Some(source.view()?.position)
        })
        .flatten()
}

fn native_container(world: World<'_>, pos: Pos) -> bool {
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return false;
    }
    content.describe_state(state[0]).is_some_and(|description| {
        let id = description.split('[').next().unwrap_or(&description);
        matches!(
            id,
            "minecraft:chest"
                | "minecraft:trapped_chest"
                | "minecraft:barrel"
                | "minecraft:dispenser"
                | "minecraft:dropper"
                | "minecraft:shulker_box"
        ) || (id.starts_with("minecraft:") && id.ends_with("_shulker_box"))
    })
}

// A double chest exposes both halves through the native container interface.
// Fail closed if either half is unavailable or outside the owner's access.
fn block_upkeep_allowed(world: World<'_>, owner: [u8; 16], pos: Pos) -> bool {
    check_upkeep_block(
        world,
        pos,
        |part| claim_protection::upkeep_allowed(world, owner, part),
        false,
    )
}

/// Use the host's vanilla lid predicate for each chest half, independent of
/// claim authorization. Automation inventories need not enforce lid use.
fn upkeep_lid_clear(world: World<'_>, pos: Pos) -> bool {
    check_upkeep_block(
        world,
        pos,
        |part| world.chest_blocked(part) == Some(false),
        true,
    )
}

fn check_upkeep_block(
    world: World<'_>,
    pos: Pos,
    check: impl Fn(Pos) -> bool,
    chest_only: bool,
) -> bool {
    if !chest_only && !check(pos) {
        return false;
    }
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return false;
    }
    let Some(description) = content.describe_state(state[0]) else {
        return false;
    };
    let Some((id, properties)) = description.split_once('[') else {
        return !matches!(
            description.as_str(),
            "minecraft:chest" | "minecraft:trapped_chest"
        );
    };
    if !matches!(id, "minecraft:chest" | "minecraft:trapped_chest") {
        return true;
    }
    if chest_only && !check(pos) {
        return false;
    }
    let property = |key: &str| {
        properties
            .trim_end_matches(']')
            .split(',')
            .find_map(|pair| {
                let (name, value) = pair.split_once('=')?;
                (name == key).then_some(value)
            })
    };
    let (dx, dz) = match property("facing") {
        Some("north") => (1, 0),
        Some("east") => (0, 1),
        Some("south") => (-1, 0),
        Some("west") => (0, -1),
        _ => return false,
    };
    let sign = match property("type") {
        Some("single") => return true,
        Some("left") => 1,
        Some("right") => -1,
        _ => return false,
    };
    let other = Pos {
        x: pos.x + dx * sign,
        y: pos.y,
        z: pos.z + dz * sign,
    };
    world.read(&[other], &mut state) && check(other)
}

fn target_allowed(world: World<'_>, owner: [u8; 16], target: &Upkeep, location: [f64; 3]) -> bool {
    if target.entity.is_some() {
        claim_protection::upkeep_allowed(world, owner, block_at(location))
    } else {
        block_upkeep_allowed(world, owner, target.position)
    }
}

/// Recheck the commander's source at the first waypoint before sharing it.
pub(crate) fn commander_target(
    world: World<'_>,
    owner: [u8; 16],
    target: &Upkeep,
    at: [f64; 3],
) -> Option<Upkeep> {
    let location = target_position(world, target, None)?;
    if distance(at, location) >= 5000.0
        || !target_allowed(world, owner, target, location)
        || (target.entity.is_none() && !native_container(world, target.position))
    {
        return None;
    }
    let mut target = target.clone();
    target.cooldown = 0;
    target.forced = true;
    target.food_collected = 0;
    Some(target)
}

pub fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(entities), Some(api)) =
        (command.player, MOBS.get(), ENTITIES.get(), MOB_AI.get())
    else {
        return 0;
    };
    let index = tag - FIRST;
    let mut mobile = None;
    if index >= 4
        && !commands.select(&command, "source", Argument::Entity, |_, source, _| {
            if ENTITY_EXTRACT
                .get()
                .is_some_and(|api| api.slots(source) != 0)
            {
                mobile = mobs.uuid(source);
            }
        })
    {
        return 0;
    }
    if index >= 4 && mobile.is_none() {
        return 0;
    }
    let pos = if index < 2 {
        let (Some(x), Some(y), Some(z)) = (
            commands.integer(&command, "x"),
            commands.integer(&command, "y"),
            commands.integer(&command, "z"),
        ) else {
            return 0;
        };
        Some(Pos { x, y, z })
    } else {
        None
    };
    let group = if index % 2 == 1 {
        let Some(group) = commands.string(&command, "color") else {
            return 0;
        };
        Some(group)
    } else {
        None
    };
    let updated = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            let at = sender.view()?.position;
            let selection = match group.as_deref() {
                Some(name) => Some(crate::groups::resolve(world, owner, name)?),
                None => None,
            };
            let target = if let Some(position) = pos {
                if distance(at, center(position)) > 10000.0
                    || !native_container(world, position)
                    || !block_upkeep_allowed(world, owner, position)
                {
                    return None;
                }
                Some(Upkeep {
                    position,
                    dimension: world.dimension_id()?.to_owned(),
                    cooldown: 0,
                    forced: true,
                    food_collected: 0,
                    entity: None,
                })
            } else if let Some(uuid) = mobile {
                let mut target = Upkeep {
                    position: block_at(at),
                    dimension: world.dimension_id()?.to_owned(),
                    cooldown: 0,
                    forced: true,
                    food_collected: 0,
                    entity: Some(uuid),
                };
                let location = target_position(world, &target, Some(sender))?;
                target.position = block_at(location);
                if !claim_protection::upkeep_allowed(world, owner, target.position) {
                    return None;
                }
                Some(target)
            } else {
                None
            };
            // Both MessageUpkeepPos and MessageUpkeepEntity select recruits
            // using the player's expanded body, including its outer edges.
            let body = sender.body()?;
            let (min, max) = units::army_command_bounds(body.min, body.max);
            let nearby = entities.entities_matching(
                world,
                min,
                max,
                -1,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                    | moddedmc_api::abi::ENTITY_NON_LIVING
                    | moddedmc_api::abi::ENTITY_IS_PLAYER,
            );
            let mut count = 0;
            for id in nearby {
                count += usize::from(
                    entities
                        .with_entity(world, id, |mob| {
                            let Some(mut state) = ai::state(mob) else {
                                return false;
                            };
                            if state.owner != Some(owner)
                                || !state.listens_to_owner()
                                || mob.flags() & ENTITY_ALIVE == 0
                                || selection
                                    .as_ref()
                                    .is_some_and(|group| !group.matches(&state, owner))
                            {
                                return false;
                            }
                            state.upkeep.clone_from(&target);
                            if !mobs.set_state(mob, &state.encode()) {
                                return false;
                            }
                            api.stop(mob);
                            if target.is_some() {
                                let _ = api.set_target(world, mob, None);
                            }
                            true
                        })
                        .unwrap_or(false),
                );
            }
            Some(count)
        })
        .flatten()
        .unwrap_or(0);
    command.reply(&format!("Updated upkeep for {updated} owned recruits"));
    i32::from(updated != 0)
}

fn wages_due(state: &Recruit) -> bool {
    let rules = config::payment();
    rules.enabled && state.payment_ticks >= rules.interval_ticks
}

fn wage_shortfall(state: &Recruit, required: u16) -> u32 {
    u32::from(required.saturating_sub(state.payment_credit))
}

fn notify_owner(world: World<'_>, mob: Entity<'_>, owner: Option<[u8; 16]>, message: &str) {
    let (Some(owner), Some(mobs), Some(entities)) = (owner, MOBS.get(), ENTITIES.get()) else {
        return;
    };
    let Some(id) = mobs.by_uuid(world, &owner) else {
        return;
    };
    let name = mob.display_name().unwrap_or_else(|| "Recruit".to_owned());
    let _ = entities.with_entity(world, id, |player| {
        mobs.message(player, &format!("{name}: {message}"), false)
    });
}

pub fn advance(world: World<'_>, mob: Entity<'_>) {
    let Some(mobs) = MOBS.get() else {
        return;
    };
    let Some(mut state) = ai::state(mob) else {
        return;
    };
    let Some(upkeep) = &mut state.upkeep else {
        return;
    };
    if target_position(world, upkeep, Some(mob)).is_none_or(|location| {
        state
            .owner
            .is_none_or(|owner| !target_allowed(world, owner, upkeep, location))
    }) {
        let message = if upkeep.entity.is_some() {
            "Cannot reach the assigned upkeep entity"
        } else {
            "Cannot reach the assigned upkeep container"
        };
        notify_owner(world, mob, state.owner, message);
        state.upkeep = None;
    } else if upkeep.cooldown != 0 {
        upkeep.cooldown = upkeep.cooldown.saturating_sub(20);
    } else {
        return;
    }
    let _ = mobs.set_state(mob, &state.encode());
}

pub(crate) fn needs_visit(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let (Some(target), Some(owner), Some(mobs), Some(api)) =
        (&state.upkeep, state.owner, MOBS.get(), MOB_AI.get())
    else {
        return false;
    };
    if state.order == Order::Protect {
        return false;
    }
    let requested = target.forced
        || target.food_collected != 0
        || wages_due(state)
        || (target.cooldown == 0
            && state.food_reserve.is_empty()
            && mobs.health(mob).is_some_and(|(health, maximum)| {
                state.needs_to_eat(health, maximum, api.target(mob).is_some())
            }));
    requested
        && target_position(world, target, Some(mob))
            .is_some_and(|location| target_allowed(world, owner, target, location))
}

fn plain(stack: &[u8]) -> bool {
    let Ok(fields) =
        fastnbt::from_bytes::<std::collections::HashMap<String, fastnbt::Value>>(stack)
    else {
        return false;
    };
    fields
        .get("components")
        .is_none_or(|v| matches!(v, fastnbt::Value::Compound(entries) if entries.is_empty()))
}

fn food_eligible(stack: &[u8], id: &str) -> bool {
    !config::food_blacklisted(id)
        && stacks::require_inspection()
            .ok()
            .and_then(|inspection| inspection.food(stack))
            .is_some_and(|food| {
                food.nutrition >= 0 && food.saturation.is_finite() && food.saturation >= 0.0
            })
}

// RecruitUpkeepPosGoal.java:195–226 scans the half-open eight-block cube,
// returning the first inventory containing eligible food. Only if none
// contains food does it choose an arbitrary other inventory.
fn find_supply_replacement(
    origin: Pos,
    seed: u64,
    mut inspect: impl FnMut(Pos) -> Option<bool>,
) -> Option<Pos> {
    let mut empty = Vec::new();
    for x in -8..8 {
        for y in -8..8 {
            for z in -8..8 {
                let position = Pos {
                    x: origin.x + x,
                    y: origin.y + y,
                    z: origin.z + z,
                };
                if position == origin
                    || [position.x, position.y, position.z]
                        .iter()
                        .any(|value| value.unsigned_abs() >= 30_000_000)
                {
                    continue;
                }
                match inspect(position) {
                    Some(true) => return Some(position),
                    Some(false) => empty.push(position),
                    None => {}
                }
            }
        }
    }
    if empty.is_empty() {
        None
    } else {
        Some(empty[(seed % empty.len() as u64) as usize])
    }
}

fn replacement_container(
    world: World<'_>,
    origin: Pos,
    at: [f64; 3],
    owner: [u8; 16],
    seed: u64,
) -> Option<Pos> {
    let containers = CONTAINERS.get()?;
    find_supply_replacement(origin, seed, |pos| {
        if distance(at, center(pos)) > 10000.0
            || !native_container(world, pos)
            || !block_upkeep_allowed(world, owner, pos)
        {
            return None;
        }
        let container = containers.at(world, pos, NO_FACE)?;
        let slots = container.slots().filter(|slots| *slots != 0)?;
        Some((0..slots).any(|slot| {
            container
                .stack(slot)
                .is_some_and(|stack| item_id(&stack).is_some_and(|id| food_eligible(&stack, &id)))
        }))
    })
}

#[derive(Clone, Copy)]
enum Supply {
    Wages(u32),
    Equipment,
    Food(u32),
}

// AbstractInventoryEntity.wantsToPickUp checks for armor, an empty slot and
// absence of that item type in the reserve. A wearable head or elytra that
// the owner may place manually is not an automatic upkeep pickup.
fn accepts_armor(state: &Recruit, stack: &[u8], id: &str, slot: usize) -> bool {
    let (tag, suffix) = match slot {
        2 => ("minecraft:foot_armor", "_boots"),
        3 => ("minecraft:leg_armor", "_leggings"),
        4 => ("minecraft:chest_armor", "_chestplate"),
        5 => ("minecraft:head_armor", "_helmet"),
        _ => return false,
    };
    let armor = stacks::require()
        .ok()
        .and_then(|api| api.in_tag(stack, tag))
        .unwrap_or_else(|| id.ends_with(suffix));
    armor
        && !state
            .spare_equipment
            .iter()
            .chain(&state.food_reserve)
            .any(|held| item_id(held).as_deref() == Some(id))
}

fn credit(state: &mut Recruit, stack: &[u8], info: stacks::StackInfo, supply: Supply) -> u32 {
    let Some(id) = item_id(stack) else {
        return 0;
    };
    let count = info.count;
    match supply {
        Supply::Wages(remaining) if id == units::hire_currency() && plain(stack) => {
            state.prepay(remaining.min(count))
        }
        Supply::Food(remaining) if food_eligible(stack, &id) => {
            units::single_item_stack(stack, count)
                .map_or(0, |item| state.stock_food(item, remaining.min(count)))
        }
        Supply::Equipment
            if config::require_arrows()
                && state.is_ranged_weapon()
                && id == "minecraft:arrow"
                && plain(stack) =>
        {
            state.add_arrows(count)
        }
        Supply::Equipment => {
            if let Some(amount) = stock_specialty_supply(state, stack, &id, info) {
                return amount;
            }
            let Some(item) = units::single_item_stack(stack, count) else {
                return 0;
            };
            let Some(slot) = units::spare_slot(state.class, &item) else {
                return 0;
            };
            if state.equipment[slot].is_some()
                || (slot >= 2 && !accepts_armor(state, stack, &id, slot))
            {
                return 0;
            }
            state.equipment[slot] = Some(item);
            1
        }
        _ => 0,
    }
}

// AbstractRecruitEntity.upkeepReequip and AbstractInventoryEntity.canTake*:
// admit the next exact stack if the inventory is below the class threshold.
fn stock_specialty_supply(
    state: &mut Recruit,
    stack: &[u8],
    id: &str,
    info: stacks::StackInfo,
) -> Option<u32> {
    let stacks = stacks::require().ok()?;
    let category = |stack: &[u8], id: &str| {
        if state.class == crate::model::Class::Captain {
            match id {
                "smallships:cannon_ball" => return Some((0, 50)),
                "minecraft:iron_nugget" => return Some((1, 64)),
                _ if stacks.in_tag(stack, "minecraft:planks") == Some(true) => {
                    return Some((2, 64));
                }
                _ => {}
            }
        }
        if config::require_arrows()
            && state.is_ranged_weapon()
            && matches!(
                id,
                "minecraft:arrow" | "minecraft:tipped_arrow" | "minecraft:spectral_arrow"
            )
        {
            Some((3, 32))
        } else {
            None
        }
    };
    let (kind, threshold) = category(stack, id)?;
    let held: u32 = state
        .spare_equipment
        .iter()
        .chain(state.equipment.iter().flatten())
        .filter_map(|stack| {
            let id = item_id(stack)?;
            (category(stack, &id)?.0 == kind)
                .then(|| crate::model::stack_count(stack))
                .flatten()
        })
        .sum();
    let held = if kind == 3 {
        held + u32::from(state.arrows)
    } else {
        held
    };
    let accepted = held < threshold && state.stock_remainder(stack.to_vec(), info.max_count);
    Some(if accepted { info.count } else { 0 })
}

enum Source<'a> {
    Block(Pos, Container<'a>),
    Entity(Entity<'a>),
}

impl Source<'_> {
    fn slots(&self) -> Option<u32> {
        match self {
            Self::Block(_, container) => container.slots(),
            Self::Entity(entity) => Some(ENTITY_EXTRACT.get()?.slots(*entity)),
        }
    }

    fn stack(&self, slot: u32) -> Option<Vec<u8>> {
        match self {
            Self::Block(_, container) => container.stack(slot),
            Self::Entity(entity) => ENTITY_EXTRACT.get()?.stack(*entity, slot),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn extract(
        &self,
        mob: Entity<'_>,
        slot: u32,
        stack: &[u8],
        amount: u32,
        before: &[u8],
        after: &[u8],
    ) -> bool {
        match self {
            Self::Block(pos, _) => EXTRACT.get().is_some_and(|api| {
                api.extract(mob, *pos, NO_FACE, slot, stack, amount, before, after)
            }),
            Self::Entity(entity) => ENTITY_EXTRACT
                .get()
                .is_some_and(|api| api.extract(mob, *entity, slot, stack, amount, before, after)),
        }
    }
}

// Some(0) is an ineligible stack or a full reserve. None means the actor
// could accept it, but the guarded source+actor transaction did not commit.
fn debit(
    world: World<'_>,
    mob: Entity<'_>,
    source: &Source<'_>,
    slot: u32,
    stack: &[u8],
    supply: Supply,
) -> Option<u32> {
    let (Some(mobs), Ok(stacks)) = (MOBS.get(), stacks::require()) else {
        return Some(0);
    };
    let (Some(before), Some(info)) = (mobs.state(mob), stacks.info(stack)) else {
        return Some(0);
    };
    let Some(mut next) = Recruit::decode(&before) else {
        return Some(0);
    };
    let amount = credit(&mut next, stack, info, supply);
    if matches!(supply, Supply::Food(_))
        && !next
            .upkeep
            .as_mut()
            .is_some_and(|visit| visit.record_food(amount))
    {
        return Some(0);
    }
    if amount == 0 {
        return Some(0);
    }
    if !source.extract(mob, slot, stack, amount, &before, &next.encode()) {
        return None;
    }
    if matches!(supply, Supply::Equipment) {
        let _ = units::sync_equipment_attributes(mob, &next);
        units::play_equipment_sound(world, mob, stack);
    }
    Some(amount)
}

fn visit(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    source: &Source<'_>,
    resumed_food: bool,
) {
    let Some(mobs) = MOBS.get() else {
        return;
    };
    let Some(slots) = source.slots().filter(|slots| *slots != 0) else {
        // An unavailable inventory (for example a passenger-carrying source)
        // must not monopolize the movement goal indefinitely.
        if !resumed_food && wages_due(state) && units::tick_payment(world, mob, state.clone(), true)
        {
            return;
        }
        if let Some(mut current) = ai::state(mob)
            && let Some(upkeep) = &mut current.upkeep
        {
            upkeep.finish_visit();
            if mobs.set_state(mob, &current.encode()) {
                notify_owner(
                    world,
                    mob,
                    state.owner,
                    "Cannot access the upkeep inventory",
                );
            }
        }
        return;
    };
    if !resumed_food && wages_due(state) {
        // Each extraction journals its credit with the source debit. After
        // a crash or an interrupted visit, only collect the unpaid balance.
        let required = wage_shortfall(state, config::payment().amount);
        let mut remaining = required;
        let available = (0..slots)
            .filter_map(|slot| source.stack(slot))
            .filter(|stack| {
                item_id(stack).as_deref() == Some(units::hire_currency()) && plain(stack)
            })
            .filter_map(|stack| stacks::require().ok()?.info(&stack).map(|info| info.count))
            .fold(0u32, u32::saturating_add);
        if required != 0 && available >= required {
            for slot in 0..slots {
                if remaining == 0 {
                    break;
                }
                if let Some(stack) = source.stack(slot) {
                    remaining = remaining.saturating_sub(
                        debit(world, mob, source, slot, &stack, Supply::Wages(remaining))
                            .unwrap_or(0),
                    );
                }
            }
        }
        if let Some(current) = ai::state(mob)
            && units::tick_payment(world, mob, current, true)
        {
            return;
        }
    }
    if !resumed_food {
        for slot in 0..slots {
            if let Some(stack) = source.stack(slot) {
                let _ = debit(world, mob, source, slot, &stack, Supply::Equipment);
            }
        }
    }
    let Some(visit) = state.upkeep.as_ref() else {
        return;
    };
    let mut remaining = visit.remaining_food();
    let mut found_food = visit.food_collected != 0;
    let mut refused = false;
    for slot in 0..slots {
        if remaining == 0 {
            break;
        }
        if let Some(stack) = source.stack(slot) {
            if item_id(&stack).is_some_and(|id| food_eligible(&stack, &id)) {
                // The source opens the chest only when it finds edible food,
                // after the payment and re-equipment attempts.
                if !found_food
                    && let Source::Block(position, _) = source
                    && let Some(containers) = CONTAINERS.get()
                {
                    let _ = containers.open_chest_for(world, *position, 30);
                }
                found_food = true;
            }
            match debit(world, mob, source, slot, &stack, Supply::Food(remaining)) {
                Some(moved) => remaining = remaining.saturating_sub(moved),
                None => {
                    // Never replay a stack edit. Re-read both sides after this
                    // tick's fences release, for the unfilled quota only.
                    if let Some(pending) = visit.deferred_food(remaining, resumed_food) {
                        crate::maintenance::defer_food(world, mob, state, pending);
                        return;
                    }
                    refused = true;
                    break;
                }
            }
        }
    }
    if remaining != 0 {
        let message = if refused {
            "Could not complete the food transfer from the upkeep inventory".to_owned()
        } else if !found_food {
            "No edible food in the upkeep inventory".to_owned()
        } else if remaining == u32::from(FOOD_PER_VISIT) {
            "Could not store food from the upkeep inventory".to_owned()
        } else {
            format!(
                "Could only collect {} of 3 food items from the upkeep inventory",
                u32::from(FOOD_PER_VISIT) - remaining
            )
        };
        notify_owner(world, mob, state.owner, &message);
    }
    if let Some(mut current) = ai::state(mob)
        && let Some(upkeep) = &mut current.upkeep
    {
        upkeep.finish_visit();
        let _ = mobs.set_state(mob, &current.encode());
    }
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(api) = MOB_AI.get() else {
        return false;
    };
    if phase == goal_phase::STOP {
        api.stop(mob);
        return false;
    }
    if !needs_visit(world, mob, state) {
        return false;
    }
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return true;
    }
    let (Some(upkeep), Some(at)) = (&state.upkeep, mob.view().map(|v| v.position)) else {
        return false;
    };
    let Some(target) = target_position(world, upkeep, Some(mob)) else {
        return false;
    };
    if within_visit_radius(distance(at, target), upkeep.entity.is_some()) {
        api.stop(mob);
        let _ = api.look_at(mob, [target[0], target[1] + 1.0, target[2]]);
        if let Some(vehicle) = mob.vehicle() {
            if state
                .route
                .as_ref()
                .is_some_and(crate::routes::ActiveRoute::resupplying)
                && crate::captain::supply_station(world, mob, state)
                    .is_some_and(|(_, status)| status.speed.abs() >= 0.01)
            {
                return false;
            }
            // RecruitUpkeepEntityGoal.checkIfMounted also detaches the
            // intermediate mount when it is riding the supply entity.
            if let Some(source) = upkeep
                .entity
                .as_ref()
                .and_then(|uuid| mobile_id(world, uuid))
                && let Some(entities) = ENTITIES.get()
                && entities
                    .with_entity(world, vehicle, |mount| {
                        mount.vehicle() == Some(source) && !mount.stop_riding()
                    })
                    .unwrap_or(false)
            {
                return false;
            }
            // The host's inventory journal requires the recruit itself to
            // be dismounted too, even when its mount is unrelated to upkeep.
            let _ = mob.stop_riding();
            return false;
        }
        crate::maintenance::enqueue(world, mob, state, false);
    } else if phase == goal_phase::START || moddedmc_api::tick_count().is_multiple_of(10) {
        let _ = api.walk_to(mob, target, 1.15);
    }
    false
}

pub(crate) fn complete_visit(world: World<'_>, mob: Entity<'_>, deferred_food: Option<&Upkeep>) {
    let Some(mut state) = ai::state(mob).filter(|state| needs_visit(world, mob, state)) else {
        return;
    };
    let (Some(upkeep), Some(at)) = (&state.upkeep, mob.view().map(|view| view.position)) else {
        return;
    };
    if deferred_food.is_some_and(|pending| pending != upkeep)
        || mob.vehicle().is_some()
        || target_position(world, upkeep, Some(mob)).is_none_or(|target| {
            !within_visit_radius(distance(at, target), upkeep.entity.is_some())
        })
    {
        return;
    }
    if let Some(uuid) = &upkeep.entity {
        if let (Some(entities), Some(id)) = (ENTITIES.get(), mobile_id(world, uuid)) {
            let _ = entities.with_entity(world, id, |entity| {
                visit(
                    world,
                    mob,
                    &state,
                    &Source::Entity(entity),
                    deferred_food.is_some(),
                );
            });
        }
    } else if let Some(container) = CONTAINERS
        .get()
        .filter(|_| native_container(world, upkeep.position))
        .and_then(|api| api.at(world, upkeep.position, NO_FACE))
    {
        if !upkeep_lid_clear(world, upkeep.position) {
            return;
        }
        visit(
            world,
            mob,
            &state,
            &Source::Block(upkeep.position, container),
            deferred_food.is_some(),
        );
    } else if let (Some(mobs), Some(owner)) = (MOBS.get(), state.owner) {
        let seed = moddedmc_api::tick_count() ^ u64::from(mob.id().unsigned_abs());
        let replacement = replacement_container(world, upkeep.position, at, owner, seed);
        if let Some(position) = replacement {
            if let Some(upkeep) = &mut state.upkeep {
                upkeep.position = position;
            }
        } else {
            state.upkeep = None;
        }
        if mobs.set_state(mob, &state.encode()) && replacement.is_none() {
            notify_owner(world, mob, state.owner, "The upkeep container is missing");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_visit_excludes_the_exact_squared_boundary() {
        let origin = [0.0; 3];
        assert!(within_visit_radius(distance(origin, [7.0, 0.0, 0.0]), true));
        assert!(!within_visit_radius(
            distance(origin, [5.0, 0.0, 5.0]),
            true
        ));
        assert!(!within_visit_radius(
            distance(origin, [7.0, 1.0, 0.0]),
            true
        ));
        assert!(!within_visit_radius(
            distance(origin, [7.0, 1.0, 1.0]),
            true
        ));
        assert!(!within_visit_radius(f64::NAN, true));
        assert!(!within_visit_radius(f64::INFINITY, true));
        assert!(within_visit_radius(
            distance(origin, [3.0, 0.0, 0.0]),
            false
        ));
        assert!(!within_visit_radius(
            distance(origin, [3.0, 1.0, 0.0]),
            false
        ));
    }

    #[test]
    fn upkeep_skips_a_reserved_armor_type_but_not_the_next_eligible_stack() {
        use crate::model::{Class, stack};
        let mut guard = Recruit::new(Class::Recruit, [0.; 3]);
        let same_type = stack("minecraft:iron_chestplate").unwrap();
        let mut fields: std::collections::HashMap<String, fastnbt::Value> =
            fastnbt::from_bytes(&same_type).unwrap();
        fields.insert(
            "components".into(),
            fastnbt::Value::Compound(std::collections::HashMap::from([(
                "minecraft:damage".into(),
                fastnbt::Value::Int(17),
            )])),
        );
        let spare = fastnbt::to_bytes(&fields).unwrap();
        assert!(guard.stock_equipment(spare.clone()));
        let mut guard = Recruit::decode(&guard.encode()).unwrap();
        let offer = |guard: &mut Recruit, item: &[u8]| {
            credit(
                guard,
                item,
                stacks::StackInfo {
                    count: 1,
                    max_count: 1,
                    block: false,
                },
                Supply::Equipment,
            )
        };
        for id in [
            "minecraft:carved_pumpkin",
            "minecraft:elytra",
            "minecraft:skeleton_skull",
        ] {
            assert_eq!(offer(&mut guard, &stack(id).unwrap()), 0);
        }
        assert_eq!(offer(&mut guard, &same_type), 0);
        assert!(guard.equipment[4].is_none());
        let alternate = stack("minecraft:golden_chestplate").unwrap();
        assert_eq!(offer(&mut guard, &alternate), 1);
        assert_eq!(offer(&mut guard, &alternate), 0);
        assert_eq!(guard.spare_equipment, [spare]);
        assert_eq!(
            item_id(guard.equipment[4].as_ref().unwrap()).as_deref(),
            Some("minecraft:golden_chestplate")
        );
    }

    fn source(entity: Option<[u8; 16]>) -> Upkeep {
        Upkeep {
            position: Pos {
                x: -11,
                y: 65,
                z: 404,
            },
            dimension: "minecraft:overworld".to_owned(),
            cooldown: 0,
            forced: true,
            food_collected: 0,
            entity,
        }
    }

    fn encoded(visit: &Upkeep) -> Vec<u8> {
        let mut bytes = Vec::new();
        visit.encode(&mut bytes);
        bytes
    }

    #[test]
    fn partial_visit_resumes_its_quota_and_finishes_with_the_last_debit() {
        for entity in [None, Some([4; 16])] {
            for first in 1..=3 {
                let mut visit = source(entity);
                assert!(visit.record_food(first));
                let mut resumed = Upkeep::decode(&encoded(&visit)).unwrap();
                assert_eq!(resumed, visit);
                if first < 3 {
                    assert_eq!(resumed.remaining_food(), 3 - first);
                    assert!(!resumed.record_food(4 - first));
                    assert_eq!(resumed, visit);
                    assert!(resumed.record_food(3 - first));
                }
                let mut finished = source(entity);
                finished.finish_visit();
                assert_eq!(Upkeep::decode(&encoded(&resumed)), Some(finished));
                assert_eq!(resumed.remaining_food(), 3);
            }
        }
    }

    #[test]
    fn mobile_search_uses_overlapping_bodies_not_a_sphere_or_a_point() {
        let observer = EntityBody {
            min: [-0.3, 0., -0.3],
            max: [0.3, 1.8, 0.3],
            ..Default::default()
        };
        let mut source = EntityBody {
            min: [79., 0., 79.],
            max: [81., 2., 81.],
            ..Default::default()
        };
        assert!(mobile_in_range(observer, source));
        source.min[0] = 100.2;
        source.max[0] = 101.2;
        assert!(mobile_in_range(observer, source));
        // Touching a face without overlap does not count as an intersection.
        source.min[0] = 100.3;
        assert!(!mobile_in_range(observer, source));
        source.min[0] = -101.3;
        source.max[0] = -100.3;
        assert!(!mobile_in_range(observer, source));
        source.max[0] = -100.2;
        assert!(mobile_in_range(observer, source));
        source.min[1] = 102.;
        source.max[1] = 104.;
        assert!(!mobile_in_range(observer, source));
    }

    #[test]
    fn refused_food_can_defer_only_the_same_unfilled_quota_once() {
        for entity in [None, Some([41; 16])] {
            let mut visit = source(entity);
            assert_eq!(*visit.deferred_food(3, false).unwrap(), visit);
            // A split debit of one apple is already durable when the bread
            // compare fails. The next request must match that exact image.
            let pending = visit.deferred_food(2, false).unwrap();
            assert_ne!(*pending, visit);
            assert!(visit.record_food(1));
            assert_eq!(*pending, visit);
            assert!(visit.deferred_food(3, false).is_none());
            assert!(visit.deferred_food(2, true).is_none());
            assert!(visit.deferred_food(0, false).is_none());
            let mut changed = visit.clone();
            changed.position.x += 1;
            assert_ne!(*pending, changed);
            assert!(visit.record_food(2));
            assert_ne!(*pending, visit);
        }
    }

    #[test]
    fn legacy_upkeep_keeps_its_layout_and_invalid_progress_is_rejected() {
        let mut visit = source(None);
        visit.cooldown = COOLDOWN;
        let mut legacy = Vec::new();
        for value in [-11_i32, 65, 404] {
            legacy.extend_from_slice(&value.to_le_bytes());
        }
        legacy.extend_from_slice(&(3000_u16 | 0x8000).to_le_bytes());
        legacy.extend_from_slice(b"minecraft:overworld");
        assert_eq!(encoded(&visit), legacy);
        assert_eq!(Upkeep::decode(&legacy), Some(visit));
        for invalid in [COOLDOWN + 1, 1 << 12, FOOD_MASK, FOOD_MASK | FORCED_FLAG] {
            legacy[12..14].copy_from_slice(&invalid.to_le_bytes());
            assert!(Upkeep::decode(&legacy).is_none());
        }
    }
}

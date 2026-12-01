//! Survival conscription, owner controls and dismissal for native recruits.
//! Uses real loaded vanilla villagers as inputs to worksite recruitment.
//! The original entity NBT is embedded in recruit state for safe dismissal.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    interaction::{BlockUseResult, UseBlock, UseMob, UseResult},
    mobs::{self, MobStorage},
    stacks::{self, ItemStacks},
};

use crate::{
    CONTENT, ENTITIES, MOBS, ai,
    model::{Aggression, Class, Food, MAX_EQUIPMENT_ITEM_BYTES, Order, Recruit},
};

/// Stock Java command alternative to the original NeoForge army screen.
/// Resolves only currently loaded nearby recruits, and authorizes each
/// individual unit against the server-side UUID of the invoking player.
/// A banner group can be selected with `group <color> <order>`; no supplied
/// name, client NBT or location is trusted for ownership.
pub fn command(command: moddedmc_api::Command<'_>, requested: &str, color: Option<&str>) -> i32 {
    let Some(player) = command.player else {
        command.reply("Recruits army commands must be run by an online player");
        return 0;
    };
    let group = if color == Some("none") {
        Some(GroupFilter::Ungrouped)
    } else if let Some(color) = color {
        let Some(color) = banner_color(&format!("minecraft:{color}_banner")) else {
            command.reply("Usage: /recruits group <none|white|red|blue|...> <status|follow|hold|holdhere|return|wander|protect|passive|aggressive>");
            return 0;
        };
        Some(GroupFilter::Color(color))
    } else {
        None
    };
    let order = match requested {
        "follow" => Some(Order::Follow),
        "hold" => Some(Order::Hold),
        "holdhere" => Some(Order::HoldHere),
        "return" => Some(Order::Return),
        "wander" => Some(Order::Wander),
        "protect" => Some(Order::Protect),
        "work" => {
            command.reply("Worker jobs are not implemented for native recruits");
            return 0;
        }
        "status" | "neutral" | "aggressive" | "raid" | "passive" => None,
        _ => {
            command.reply("Unknown Recruits order. Use /recruits for help");
            return 0;
        }
    };
    let aggression = match requested {
        "neutral" => Some(Aggression::Neutral),
        "aggressive" => Some(Aggression::Aggressive),
        "raid" => Some(Aggression::Raid),
        "passive" => Some(Aggression::Passive),
        _ => None,
    };
    let result = player
        .with_entity_context(|world, owner_entity| {
            let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
                return None;
            };
            let owner = mobs.uuid(owner_entity)?;
            let center = owner_entity.view()?.position;
            let min = center.map(|value| value - 96.0);
            let max = center.map(|value| value + 96.0);
            let mut owned = 0usize;
            let mut updated = 0usize;
            let mut classes: HashMap<&'static str, usize> = HashMap::new();
            for id in entities.entities_matching(world, min, max, -1, 0) {
                let result = entities
                    .with_entity(world, id, |mob| {
                        let mut recruit = read_state(mob)?;
                        if recruit.owner != Some(owner)
                            || group.is_some_and(|group| !group.matches(&recruit, owner))
                        {
                            return None;
                        }
                        let class = recruit.class.profile().id;
                        if let Some(order) = order {
                            let at = if order == Order::HoldHere {
                                center
                            } else if order == Order::Hold {
                                mob.view()?.position
                            } else {
                                recruit.anchor
                            };
                            recruit.set_order(order, at);
                        }
                        if let Some(aggression) = aggression {
                            recruit.aggression = aggression;
                        }
                        let changed =
                            (order.is_some() || aggression.is_some()) && write_state(mob, &recruit);
                        Some((class, changed))
                    })
                    .flatten();
                if let Some((class, changed)) = result {
                    owned += 1;
                    if changed {
                        updated += 1;
                    }
                    *classes.entry(class).or_default() += 1;
                }
            }
            let counts = classes
                .into_iter()
                .map(|(class, count)| format!("{}: {count}", class.trim_start_matches("recruits:")))
                .collect::<Vec<_>>()
                .join(", ");
            Some((owned, updated, counts))
        })
        .flatten();
    let Some((owned, updated, counts)) = result else {
        command.reply("Cannot resolve your player UUID or current dimension");
        return 0;
    };
    if requested == "status" {
        command.reply(&format!(
            "Your {owned} loaded recruits within 96 blocks: {counts}"
        ));
    } else {
        command.reply(&format!(
            "Order {requested}: updated {updated}/{owned} of your loaded recruits within 96 blocks"
        ));
    }
    1
}

/// A stock-client promotion requires exactly one owned ordinary recruit
/// within sixteen blocks. Reject ambiguity and mounted targets.
pub fn promote_command(command: moddedmc_api::Command<'_>, job: Class) -> i32 {
    let Some(player) = command.player else {
        command.reply("Promotion requires an online owner");
        return 0;
    };
    let result = player.with_entity_context(|world, player| {
        let (Some(mobs), Some(entities), Some(health)) =
            (MOBS.get(), ENTITIES.get(), crate::MOB_HEALTH.get())
        else {
            return Err("Recruit services unavailable");
        };
        let owner = mobs.uuid(player).ok_or("Cannot resolve owner")?;
        let center = player.view().ok_or("Cannot resolve position")?.position;
        let mut candidates = Vec::new();
        for id in entities.entities_matching(
            world,
            center.map(|v| v - 16.),
            center.map(|v| v + 16.),
            player.id(),
            0,
        ) {
            if let Some(candidate) = entities
                .with_entity(world, id, |mob| {
                    let state = read_state(mob)?;
                    let position = mob.view()?.position;
                    let distance: f64 = position
                        .iter()
                        .zip(center)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum();
                    (state.owner == Some(owner)
                        && state.class.profile().worksite.is_some()
                        && mob.flags() & ENTITY_ALIVE != 0
                        && distance <= 256.)
                        .then_some((id, position, state))
                })
                .flatten()
            {
                candidates.push(candidate);
            }
        }
        if candidates.len() != 1 {
            return Err("Promotion requires exactly one nearby owned ordinary recruit");
        }
        let (id, position, state) = candidates.pop().unwrap();
        let next = state
            .promoted(owner, job)
            .ok_or("Recruit level is too low for this promotion")?;
        let eligible = entities
            .with_entity(world, id, |mob| {
                mobs.passengers(mob).is_empty() && mob.vehicle().is_none()
            })
            .unwrap_or(false);
        if !eligible {
            return Err("Dismount the recruit before promotion");
        }
        let new_id = mobs
            .spawn(world, job.profile().id, position)
            .ok_or("Could not spawn promoted recruit")?;
        let initialized = entities
            .with_entity(world, new_id, |mob| {
                write_state(mob, &next)
                    && sync_equipment_attributes(mob, &next)
                    && health.set(mob, job.profile().health as f32)
                    && mobs.make_persistent(mob)
            })
            .unwrap_or(false);
        if !initialized {
            let _ = entities.with_entity(world, new_id, |mob| mob.discard());
            return Err("Promotion initialization failed; original retained");
        }
        if !entities
            .with_entity(world, id, |mob| mob.discard())
            .unwrap_or(false)
        {
            let _ = entities.with_entity(world, new_id, |mob| mob.discard());
            return Err("Original recruit could not be removed; promotion rolled back");
        }
        ai::clear(id);
        Ok(())
    });
    match result {
        Some(Ok(())) => {
            command.reply(&format!("Promoted recruit to {}", job.profile().id));
            1
        }
        Some(Err(reason)) => {
            command.reply(reason);
            0
        }
        None => {
            command.reply("Cannot resolve current dimension");
            0
        }
    }
}

type Nbt = HashMap<String, Value>;

static STORAGE: OnceLock<MobStorage> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();

pub fn initialize() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    let _ = STORAGE.set(mobs::require_storage()?);
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    stacks.require_extension(stacks::StacksExtension::Component)?;
    let _ = STACKS.set(stacks);
    Ok(())
}

fn notify(player: Option<Entity<'_>>, message: &str) {
    if let (Some(player), Some(mobs)) = (player, MOBS.get()) {
        let _ = mobs.message(player, message, true);
    }
}

fn item_id(bytes: &[u8]) -> Option<String> {
    let fields: Nbt = fastnbt::from_bytes(bytes).ok()?;
    match fields.get("id") {
        Some(Value::String(id)) if id.contains(':') => Some(id.clone()),
        _ => None,
    }
}

fn equipment_slot(id: &str, bytes: &[u8]) -> Option<usize> {
    let fields: Nbt = fastnbt::from_bytes(bytes).ok()?;
    if let Some(Value::Compound(components)) = fields.get("components")
        && let Some(Value::Compound(equippable)) = components.get("minecraft:equippable")
        && let Some(Value::String(slot)) = equippable.get("slot")
    {
        return match slot.as_str() {
            "mainhand" => Some(0),
            "offhand" => Some(1),
            "feet" => Some(2),
            "legs" => Some(3),
            "chest" => Some(4),
            "head" => Some(5),
            _ => None,
        };
    }
    if id == "minecraft:shield" {
        Some(1)
    } else if id.ends_with("_boots") {
        Some(2)
    } else if id.ends_with("_leggings") {
        Some(3)
    } else if id.ends_with("_chestplate") || id == "minecraft:elytra" {
        Some(4)
    } else if id.ends_with("_helmet")
        || id.ends_with("_head")
        || id.ends_with("_skull")
        || id == "minecraft:carved_pumpkin"
    {
        Some(5)
    } else if id.ends_with("_sword")
        || id.ends_with("_axe")
        || matches!(
            id,
            "minecraft:bow" | "minecraft:crossbow" | "minecraft:trident" | "minecraft:mace"
        )
    {
        Some(0)
    } else {
        None
    }
}

fn single_item_stack(bytes: &[u8], count: u32) -> Option<Vec<u8>> {
    if count == 0 {
        return None;
    }
    let mut fields: Nbt = fastnbt::from_bytes(bytes).ok()?;
    if fields.contains_key("count") {
        fields.insert("count".into(), Value::Int(1));
    } else if fields.contains_key("Count") {
        fields.insert("Count".into(), Value::Byte(1));
    }
    let encoded = fastnbt::to_bytes(&fields).ok()?;
    (encoded.len() <= MAX_EQUIPMENT_ITEM_BYTES).then_some(encoded)
}

/// Apply the native stack wear operation, preserving all other components.
/// Empty output means the equipped single item broke.
pub(crate) fn wear_mainhand(state: &mut Recruit) -> bool {
    let Some(stack) = state.equipment[0].as_deref() else {
        return false;
    };
    let Some(worn) = STACKS.get().and_then(|stacks| stacks.damage(stack, 1)) else {
        return false;
    };
    if worn.len() > MAX_EQUIPMENT_ITEM_BYTES || worn.as_slice() == stack {
        return false;
    }
    state.equipment[0] = (!worn.is_empty()).then_some(worn);
    true
}

pub(crate) fn sync_equipment_attributes(mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(health) = crate::MOB_HEALTH.get() else {
        return false;
    };
    let (armor, toughness) = state.armor_attributes();
    health.set_attribute(mob, "minecraft:armor", armor)
        && health.set_attribute(mob, "minecraft:armor_toughness", toughness)
}

fn equip(
    ctx: &mut UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    mut state: Recruit,
) -> UseResult {
    let Some(bytes) = ctx.stack.read() else {
        return UseResult::Pass;
    };
    let Some(id) = item_id(&bytes) else {
        return UseResult::Pass;
    };
    let Some(slot) = equipment_slot(&id, &bytes) else {
        return UseResult::Pass;
    };
    if slot == 0 && !state.can_hold_mainhand(&id) {
        notify(Some(player), "This recruit class cannot equip that weapon");
        return UseResult::Success;
    }
    let Some(item) = single_item_stack(&bytes, ctx.stack.count()) else {
        notify(Some(player), "This item cannot be equipped safely");
        return UseResult::Fail;
    };
    let previous = state.equipment[slot].clone();
    state.equipment[slot] = Some(item);
    if !sync_equipment_attributes(mob, &state) {
        let mut rollback = state;
        rollback.equipment[slot] = previous;
        let _ = sync_equipment_attributes(mob, &rollback);
        return UseResult::Fail;
    }
    if !write_state(mob, &state) {
        let mut rollback = state;
        rollback.equipment[slot] = previous;
        let _ = sync_equipment_attributes(mob, &rollback);
        return UseResult::Fail;
    }
    if let Some(previous) = previous
        && !ctx.give(&previous)
    {
        let mut rollback = state;
        rollback.equipment[slot] = Some(previous);
        if !write_state(mob, &rollback) || !sync_equipment_attributes(mob, &rollback) {
            moddedmc_api::error("recruits: equipment rollback failed after inventory return");
        }
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    notify(Some(player), &format!("Equipped {id}"));
    UseResult::Success
}

fn held_id(stack: &moddedmc_api::interaction::Stack<'_>) -> Option<String> {
    item_id(&stack.read()?)
}

fn read_state(mob: Entity<'_>) -> Option<Recruit> {
    let mobs = MOBS.get()?;
    let class = Class::from_id(mobs.kind(mob)?)?;
    let encoded = mobs.state(mob)?;
    if encoded.is_empty() {
        return Some(Recruit::new(class, mob.view()?.position));
    }
    let state = Recruit::decode(&encoded)?;
    (class == state.class).then_some(state)
}

fn write_state(mob: Entity<'_>, state: &Recruit) -> bool {
    MOBS.get()
        .is_some_and(|mobs| mobs.set_state(mob, &state.encode()))
}

fn is_villager_type(id: &str) -> bool {
    // The host exposes Pumpkin's resource name, which omits the vanilla namespace.
    matches!(id, "villager" | "minecraft:villager")
}

fn is_adult_villager(data: &[u8]) -> bool {
    let Ok(fields) = fastnbt::from_bytes::<Nbt>(data) else {
        return false;
    };
    if !matches!(fields.get("id"), None | Some(Value::String(_))) {
        return false;
    }
    let adult = match fields.get("Age") {
        Some(Value::Int(age)) => *age >= 0,
        None => true,
        _ => false,
    };
    if !adult {
        return false;
    }
    let empty = |value: Option<&Value>| match value {
        None => true,
        Some(Value::List(list)) => list
            .iter()
            .all(|item| matches!(item, Value::Compound(fields) if fields.is_empty())),
        _ => false,
    };
    // A villager with passengers, custom containers or malformed item NBT
    // must never be deleted by a recruitment transaction.
    empty(fields.get("Passengers"))
        && (!fields.contains_key("Inventory")
            || matches!(fields.get("Inventory"), Some(Value::List(_))))
}

fn at(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 1.0,
        f64::from(pos.z) + 0.5,
    ]
}

fn nearby_villager(world: World<'_>, pos: [f64; 3], exclude: i32) -> Option<(i32, Vec<u8>)> {
    let (Some(entities), Some(storage), Some(mobs)) = (ENTITIES.get(), STORAGE.get(), MOBS.get())
    else {
        return None;
    };
    let min = [pos[0] - 4., pos[1] - 3., pos[2] - 4.];
    let max = [pos[0] + 4., pos[1] + 3., pos[2] + 4.];
    entities
        .entities_in(world, min, max, exclude)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |entity| {
                    if !is_villager_type(entity.type_id())
                        || entity.flags() & ENTITY_ALIVE == 0
                        || mobs.kind(entity).is_some()
                        || !mobs.passengers(entity).is_empty()
                        || entity.vehicle().is_some()
                    {
                        return None;
                    }
                    let data = storage.save(entity)?;
                    if data.len() > 60_000 || !is_adult_villager(&data) {
                        return None;
                    }
                    let position = entity.view()?.position;
                    let distance = position
                        .iter()
                        .zip(pos)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f64>();
                    (distance <= 16.).then_some((id, data, distance))
                })
                .flatten()
        })
        .min_by(|(_, _, a), (_, _, b)| a.total_cmp(b))
        .map(|(id, data, _)| (id, data))
}

fn disband(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(storage) = STORAGE.get() else {
        return false;
    };
    let Some(position) = mob.view().map(|view| view.position) else {
        return false;
    };
    let restored = if let Some(original) = state.original_villager.as_deref() {
        let Some(id) = storage.restore(world, "minecraft:villager", original, position) else {
            return false;
        };
        Some(id)
    } else {
        None
    };
    // A fresh NPC without an originating villager can be dismissed freely.
    if mob.discard() {
        ai::clear(mob.id());
        if let Some(stacks) = STACKS.get() {
            for item in state.equipment.iter().flatten() {
                if stacks
                    .spawn(world, position, [0., 0.18, 0.], item)
                    .is_none()
                {
                    moddedmc_api::error("recruits: equipped item failed to drop on dismissal");
                }
            }
        }
        return true;
    }
    // Roll back the restoration if the source soldier couldn't be discarded.
    if let (Some(id), Some(entities)) = (restored, ENTITIES.get()) {
        let _ = entities.with_entity(world, id, |entity| entity.discard());
    }
    moddedmc_api::error("recruits: restored source villager but failed to discard soldier");
    false
}

/// Convert one real nearby adult villager into a persistent owned soldier.
/// Cost and original NBT are transferred with the spawn state. All callbacks
/// are synchronous on the server; a future durable host journal is required
/// to close process-crash windows between entity and player saves.
pub fn used_worksite(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if !ctx.main_hand {
        return BlockUseResult::Pass;
    }
    let (Some(content), Some(mobs), Some(entities)) = (CONTENT.get(), MOBS.get(), ENTITIES.get())
    else {
        return BlockUseResult::Fail;
    };
    let class = crate::model::CLASSES
        .into_iter()
        .find(|class| class.profile().worksite.and_then(|id| content.state(id)) == Some(ctx.state));
    let Some(class) = class else {
        return BlockUseResult::Pass;
    };
    let Some(player) = ctx.player else {
        return BlockUseResult::Fail;
    };
    let Some(owner) = mobs.uuid(player) else {
        return BlockUseResult::Fail;
    };
    let price = u32::from(class.profile().hire_cost);
    if !ctx.creative
        && (ctx.stack.count() < price
            || held_id(&ctx.stack).as_deref() != Some("minecraft:emerald"))
    {
        notify(
            Some(player),
            &format!(
                "{}: needs {price} emeralds and an adult villager within 4 blocks",
                class.profile().id
            ),
        );
        return BlockUseResult::Success;
    }
    let Some((source_id, source)) = nearby_villager(ctx.world, at(ctx.position), player.id())
    else {
        notify(
            Some(player),
            "Need one loaded, adult, unmounted villager within 4 blocks",
        );
        return BlockUseResult::Success;
    };
    let location = entities
        .with_entity(ctx.world, source_id, |mob| {
            mob.view().map(|view| view.position)
        })
        .flatten()
        .unwrap_or_else(|| at(ctx.position));
    let Some(new_id) = mobs.spawn(ctx.world, class.profile().id, location) else {
        notify(Some(player), "No space to create recruit");
        return BlockUseResult::Fail;
    };
    let mut state = Recruit::new(class, location);
    state.original_villager = Some(source);
    if !state.hire(owner, location) {
        let _ = entities.with_entity(ctx.world, new_id, |mob| mob.discard());
        return BlockUseResult::Fail;
    }
    let initialized = entities
        .with_entity(ctx.world, new_id, |mob| {
            write_state(mob, &state)
                && sync_equipment_attributes(mob, &state)
                && mobs.make_persistent(mob)
        })
        .unwrap_or(false);
    if !initialized {
        let _ = entities.with_entity(ctx.world, new_id, |mob| mob.discard());
        notify(
            Some(player),
            "Recruit initialization failed; villager unchanged",
        );
        return BlockUseResult::Fail;
    }
    let removed = entities
        .with_entity(ctx.world, source_id, |villager| {
            is_villager_type(villager.type_id()) && villager.discard()
        })
        .unwrap_or(false);
    if !removed {
        let _ = entities.with_entity(ctx.world, new_id, |mob| mob.discard());
        notify(
            Some(player),
            "Villager became unavailable; recruit rolled back",
        );
        return BlockUseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(price);
    }
    notify(
        Some(player),
        &format!(
            "Recruited a {} for {price} emeralds; right-click to command",
            class.profile().id
        ),
    );
    BlockUseResult::Success
}

fn set_group(owner: [u8; 16], color: u8) -> [u8; 16] {
    // Every owner has independent banner formations, including same-color
    // groups. The owner UUID is preserved except for a domain-separated
    // deterministic color marker in the last two bytes.
    let mut group = owner;
    group[14] ^= 0xA7;
    group[15] ^= color;
    group
}

#[derive(Clone, Copy)]
enum GroupFilter {
    Ungrouped,
    Color(u8),
}

impl GroupFilter {
    fn matches(self, recruit: &Recruit, owner: [u8; 16]) -> bool {
        recruit.owner == Some(owner)
            && match self {
                // Earlier port records used the owner's UUID as the default group.
                Self::Ungrouped => recruit.group.is_none() || recruit.group == Some(owner),
                Self::Color(color) => recruit.group == Some(set_group(owner, color)),
            }
    }
}

fn banner_color(id: &str) -> Option<u8> {
    const COLORS: [&str; 16] = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    COLORS
        .iter()
        .position(|color| id == format!("minecraft:{color}_banner"))
        .map(|index| index as u8)
}

fn order_group(world: World<'_>, leader: Entity<'_>, state: &Recruit, command: Order) -> usize {
    let (Some(owner), Some(entities)) = (state.owner, ENTITIES.get()) else {
        return 0;
    };
    let Some(position) = leader.view().map(|view| view.position) else {
        return 0;
    };
    if GroupFilter::Ungrouped.matches(state, owner) {
        let mut unit = state.clone();
        unit.set_order(command, position);
        return write_state(leader, &unit) as usize;
    }
    let min = position.map(|n| n - 48.);
    let max = position.map(|n| n + 48.);
    let mut changed = 0;
    for entity_id in entities.entities_matching(world, min, max, -1, 0) {
        let updated = entities
            .with_entity(world, entity_id, |entity| {
                let Some(mut other) = read_state(entity) else {
                    return false;
                };
                if other.owner != Some(owner) || other.group != state.group {
                    return false;
                }
                let Some(location) = entity.view().map(|view| view.position) else {
                    return false;
                };
                other.set_order(command, location);
                write_state(entity, &other)
            })
            .unwrap_or(false);
        if updated {
            changed += 1;
        }
    }
    changed
}

/// Owner commands match the pinned FollowState and AggroState values.
/// Sneak+bare-hand cycles aggression, bare-hand cycles Follow/Hold/Wander.
/// Items add stock-client shortcuts without a custom command-menu GUI.
pub fn used(ctx: &mut UseMob<'_>) -> UseResult {
    if !ctx.main_hand {
        return UseResult::Pass;
    }
    let (Some(mob), Some(player), Some(mobs)) = (ctx.mob, ctx.player, MOBS.get()) else {
        return UseResult::Fail;
    };
    let Some(mut state) = read_state(mob) else {
        return UseResult::Fail;
    };
    let Some(uuid) = mobs.uuid(player) else {
        return UseResult::Fail;
    };
    let held = held_id(&ctx.stack);
    if state.owner.is_none() {
        if state.class == Class::Noble {
            notify(Some(player), "Noble villagers cannot be hired");
            return UseResult::Success;
        }
        let cost = u32::from(state.cost);
        if !ctx.creative
            && (held.as_deref() != Some("minecraft:emerald") || ctx.stack.count() < cost)
        {
            notify(
                Some(player),
                &format!("Unhired recruit: {cost} emeralds required"),
            );
            return UseResult::Success;
        }
        let home = mob.view().map_or(state.anchor, |view| view.position);
        let previous = state.clone();
        if !state.hire(uuid, home) {
            return UseResult::Fail;
        }
        if !write_state(mob, &state) || !sync_equipment_attributes(mob, &state) {
            let _ = write_state(mob, &previous);
            let _ = sync_equipment_attributes(mob, &previous);
            return UseResult::Fail;
        }
        if !mobs.make_persistent(mob) {
            if !write_state(mob, &previous) || !sync_equipment_attributes(mob, &previous) {
                moddedmc_api::error("recruits: failed to restore state after persistence refusal");
            }
            return UseResult::Fail;
        }
        if !ctx.creative {
            ctx.stack.shrink(cost);
        }
        notify(
            Some(player),
            "Recruit hired. Click to follow; sneak-click for aggression",
        );
        mobs.tame_effect(ctx.world, mob, true);
        return UseResult::Success;
    }
    if state.owner != Some(uuid) {
        notify(
            Some(player),
            "This soldier belongs to a different commander",
        );
        return UseResult::Success;
    }

    if let Some(bytes) = ctx.stack.read()
        && let Some(id) = item_id(&bytes)
        && equipment_slot(&id, &bytes).is_some()
    {
        return equip(ctx, mob, player, state);
    }

    if let Some(id) = held.as_deref() {
        if id == "minecraft:goat_horn" {
            let changed = order_group(ctx.world, mob, &state, Order::Follow);
            notify(
                Some(player),
                &format!("Ordered {changed} nearby formation members to follow"),
            );
            return UseResult::Success;
        }
        if id == "minecraft:bell" && !ctx.sneaking {
            let changed = order_group(ctx.world, mob, &state, Order::Hold);
            notify(
                Some(player),
                &format!("Ordered {changed} nearby formation members to hold"),
            );
            return UseResult::Success;
        }
        if let Some(color) = banner_color(id) {
            if ctx.sneaking {
                state.color = 0;
                state.group = None;
            } else {
                state.color = color;
                state.group = Some(set_group(uuid, color));
            }
            if !write_state(mob, &state) {
                return UseResult::Fail;
            }
            if ctx.sneaking {
                notify(Some(player), "Unit removed from banner group");
            } else {
                notify(
                    Some(player),
                    &format!("Unit assigned to banner group {color}"),
                );
            }
            return UseResult::Success;
        }
        if let Some(food) = ctx.stack.read().and_then(|bytes| {
            let component = STACKS.get()?.component(&bytes, "minecraft:food")?;
            Food::from_component(&component)
        }) {
            let Some((health, maximum)) = mobs.health(mob) else {
                return UseResult::Fail;
            };
            let fighting = crate::MOB_AI
                .get()
                .is_some_and(|ai| ai.target(mob).is_some());
            if !state.needs_to_eat(health, maximum, fighting) {
                notify(Some(player), "Soldier does not need food right now");
                return UseResult::Success;
            }
            let previous = state.clone();
            let healing = state.eat(food);
            if !write_state(mob, &state) {
                return UseResult::Fail;
            }
            let healing = healing.min((maximum - health).max(0.0));
            if healing > 0.0 && !mobs.heal(mob, healing) {
                if !write_state(mob, &previous) {
                    moddedmc_api::error("recruits: failed to roll back feeding");
                }
                return UseResult::Fail;
            }
            if !ctx.creative {
                ctx.stack.shrink(1);
            }
            notify(
                Some(player),
                if healing > 0.0 {
                    "Soldier fed and healed"
                } else {
                    "Soldier fed"
                },
            );
            return UseResult::Success;
        }
        if id == "minecraft:emerald" {
            state.upkeep_ticks = 0;
            state.add_morale(20);
            if !write_state(mob, &state) {
                return UseResult::Fail;
            }
            if !ctx.creative {
                ctx.stack.shrink(1);
            }
            notify(Some(player), "Upkeep paid; morale restored");
            return UseResult::Success;
        }
        if id == "minecraft:bell" && ctx.sneaking {
            if disband(ctx.world, mob, &state) {
                notify(Some(player), "Unit dismissed; original villager restored");
                return UseResult::Success;
            }
            notify(Some(player), "Cannot dismiss safely at this location");
            return UseResult::Fail;
        }
        if id == "minecraft:compass" {
            state.order = Order::Return;
            if !write_state(mob, &state) {
                return UseResult::Fail;
            }
            notify(Some(player), "Unit returning to its saved position");
            return UseResult::Success;
        }
        if id == "minecraft:map"
            && let Some(at) = player.view().map(|view| view.position)
        {
            state.set_order(Order::HoldHere, at);
            if !write_state(mob, &state) {
                return UseResult::Fail;
            }
            notify(Some(player), "Unit holding the new position");
            return UseResult::Success;
        }
    }
    if ctx.sneaking {
        state.aggression = state.aggression.cycle();
        if !write_state(mob, &state) {
            return UseResult::Fail;
        }
        notify(Some(player), &format!("Aggression: {:?}", state.aggression));
    } else {
        // The Java interaction's "hold my position" means the owner position.
        let here = player.view().map_or(state.anchor, |view| view.position);
        state.cycle_order(here);
        if !write_state(mob, &state) {
            return UseResult::Fail;
        }
        notify(Some(player), &format!("Order: {:?}", state.order));
    }
    UseResult::Success
}

/// Recover material inventories of a conscripted vanilla villager if the
/// recruit dies. The former villager is not restored alive after NPC death.
pub fn died(world: World<'_>, mob: Entity<'_>) {
    ai::clear(mob.id());
    let Some(state) = read_state(mob) else {
        return;
    };
    let Some(origin) = state.original_villager.as_deref() else {
        if let (Some(stacks), Some(view)) = (STACKS.get(), mob.view()) {
            for item in state.equipment.iter().flatten() {
                let _ = stacks.spawn(world, view.position, [0., 0.18, 0.], item);
            }
        }
        return;
    };
    let (Some(stacks), Some(view)) = (STACKS.get(), mob.view()) else {
        return;
    };
    let Ok(fields) = fastnbt::from_bytes::<Nbt>(origin) else {
        return;
    };
    for key in ["Inventory", "ArmorItems", "HandItems"] {
        let Some(Value::List(items)) = fields.get(key) else {
            continue;
        };
        for entry in items {
            let Value::Compound(fields) = entry else {
                continue;
            };
            if fields.is_empty() {
                continue;
            }
            let mut copy = fields.clone();
            copy.remove("Slot");
            if let Ok(stack) = fastnbt::to_bytes(&copy)
                && item_id(&stack).is_some()
                && stacks
                    .spawn(world, view.position, [0., 0.18, 0.], &stack)
                    .is_none()
            {
                moddedmc_api::error("recruits: original villager item failed to drop on death");
            }
        }
    }
    for item in state.equipment.iter().flatten() {
        if stacks
            .spawn(world, view.position, [0., 0.18, 0.], item)
            .is_none()
        {
            moddedmc_api::error("recruits: equipped item failed to drop on death");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CLASSES;

    fn item(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&Nbt::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ]))
        .unwrap()
    }

    #[test]
    fn banner_groups_are_stable_distinct_and_owner_scoped() {
        for first in 0..16 {
            for second in 0..16 {
                assert_eq!(set_group([0x15; 16], first), set_group([0x15; 16], first));
                if first != second {
                    assert_ne!(set_group([0x15; 16], first), set_group([0x15; 16], second));
                }
                assert_ne!(set_group([0x15; 16], first), set_group([0x16; 16], second));
            }
        }
        assert_eq!(banner_color("minecraft:red_banner"), Some(14));
        assert_eq!(banner_color("minecraft:cyan_banner"), Some(9));
        assert_eq!(banner_color("minecraft:written_book"), None);
    }

    #[test]
    fn group_filter_distinguishes_unassigned_and_foreign_members_after_reload() {
        let owner = [0x15; 16];
        let foreign = [0x16; 16];
        let mut unit = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(unit.hire(owner, [0., 64., 0.]));
        assert!(GroupFilter::Ungrouped.matches(&unit, owner));
        unit.group = Some(owner);
        assert!(GroupFilter::Ungrouped.matches(&unit, owner));
        unit.group = Some(set_group(owner, 14));
        unit.color = 14;
        let mut unit = Recruit::decode(&unit.encode()).unwrap();
        assert!(GroupFilter::Color(14).matches(&unit, owner));
        assert!(!GroupFilter::Ungrouped.matches(&unit, owner));
        assert!(!GroupFilter::Color(14).matches(&unit, foreign));
        unit.group = None;
        assert!(GroupFilter::Ungrouped.matches(&unit, owner));
    }

    #[test]
    fn vanilla_villager_resource_names_match_with_or_without_namespace() {
        assert!(is_villager_type("villager"));
        assert!(is_villager_type("minecraft:villager"));
        assert!(!is_villager_type("zombie_villager"));
        assert!(!is_villager_type("other:villager"));
    }

    #[test]
    fn adult_villager_readiness_rejects_babies_and_unsafe_passengers() {
        let make = |age, with_passenger| {
            let mut data = Nbt::from([
                ("id".into(), Value::String("minecraft:villager".into())),
                ("Age".into(), Value::Int(age)),
            ]);
            if with_passenger {
                data.insert(
                    "Passengers".into(),
                    Value::List(vec![Value::Compound(Nbt::from([(
                        "id".into(),
                        Value::String("minecraft:cat".into()),
                    )]))]),
                );
            }
            fastnbt::to_bytes(&data).unwrap()
        };
        assert!(is_adult_villager(&make(0, false)));
        assert!(!is_adult_villager(&make(-1, false)));
        assert!(!is_adult_villager(&make(0, true)));
    }

    #[test]
    fn six_survival_worksites_map_to_unique_mob_classes_and_costs() {
        let worksites: Vec<_> = CLASSES
            .iter()
            .filter_map(|class| class.profile().worksite)
            .collect();
        assert_eq!(worksites.len(), 6);
        for site in worksites {
            let profile = Class::from_worksite(site).unwrap().profile();
            assert!(profile.hire_cost > 0 && profile.hire_cost <= 64);
            assert!(profile.health >= 16. && profile.speed > 0.);
        }
    }

    #[test]
    fn equipment_accepts_vanilla_slots_and_explicit_modded_equippable_components() {
        for (id, slot) in [
            ("minecraft:shield", 1),
            ("minecraft:iron_boots", 2),
            ("minecraft:diamond_leggings", 3),
            ("minecraft:elytra", 4),
            ("minecraft:carved_pumpkin", 5),
            ("minecraft:bow", 0),
        ] {
            let bytes = item(id, 1);
            assert_eq!(equipment_slot(id, &bytes), Some(slot), "{id}");
        }
        let modded = fastnbt::to_bytes(&Nbt::from([
            ("id".into(), Value::String("example:hood".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Nbt::from([(
                    "minecraft:equippable".into(),
                    Value::Compound(Nbt::from([("slot".into(), Value::String("head".into()))])),
                )])),
            ),
        ]))
        .unwrap();
        assert_eq!(equipment_slot("example:hood", &modded), Some(5));
        assert_eq!(
            equipment_slot("minecraft:apple", &item("minecraft:apple", 1)),
            None
        );
    }

    #[test]
    fn equipment_transfer_preserves_components_and_reduces_the_held_stack_to_one() {
        let mut fields = Nbt::from([
            ("id".into(), Value::String("minecraft:iron_sword".into())),
            ("count".into(), Value::Int(16)),
        ]);
        fields.insert(
            "components".into(),
            Value::Compound(Nbt::from([("minecraft:damage".into(), Value::Int(7))])),
        );
        let original = fastnbt::to_bytes(&fields).unwrap();
        let single = single_item_stack(&original, 16).unwrap();
        let decoded: Nbt = fastnbt::from_bytes(&single).unwrap();
        assert_eq!(decoded.get("count"), Some(&Value::Int(1)));
        assert_eq!(decoded.get("components"), fields.get("components"));
        assert!(single_item_stack(&original, 0).is_none());

        fields.insert(
            "components".into(),
            Value::Compound(Nbt::from([(
                "example:oversized".into(),
                Value::ByteArray(fastnbt::ByteArray::new(vec![1i8; 1024])),
            )])),
        );
        let oversized = fastnbt::to_bytes(&fields).unwrap();
        assert!(single_item_stack(&oversized, 1).is_none());
    }
}

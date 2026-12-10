//! Survival conscription, owner controls and dismissal for native recruits.
//! Uses real loaded vanilla villagers as inputs to worksite recruitment.
//! The original entity NBT is embedded in recruit state for safe dismissal.

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    block_output::ArchiveEdit,
    commands::{Argument, Commands},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    fluid_world::{self, FluidGeometry},
    interaction::{
        self, BlockUseResult, MobHandEquipmentEdit, MobHandTransaction, UseBlock, UseMob, UseResult,
    },
    mob_replacement::{self, MobReplacement},
    mobs::{self, MobStorage},
    native_entity::PayloadEdit,
    player_transactions::StackEdit,
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};

use crate::{
    CONTENT, ENTITIES, MOB_AI, MOBS, ai,
    model::{Aggression, Class, Order, Recruit},
};

// MessageMovement.java:45 inflates the player's bounding box by 100 blocks.
const ARMY_COMMAND_RANGE: f64 = 100.0;

pub(crate) const ADMIN_TELEPORT: u64 = 1310;

pub(crate) fn admin_teleport(command: moddedmc_api::Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(entities)) = (command.player, MOBS.get(), ENTITIES.get())
    else {
        command.reply("Teleport requires an online operator");
        return 0;
    };
    let mut owners = HashMap::new();
    if !commands.select(&command, "Owner", Argument::Players, |world, entity, _| {
        if world.dimension_id() == Some(player.dimension())
            && let (Some(uuid), Some(view)) = (mobs.uuid(entity), entity.view())
        {
            owners.insert(uuid, view.position);
        }
    }) || owners.is_empty()
    {
        command.reply("Select an online owner in this dimension");
        return 0;
    }
    let count = player.with_entity_context(|world, _| {
        let mut count = 0;
        for id in entities.entities_matching(
            world,
            [-30_000_001.0; 3],
            [30_000_001.0; 3],
            -1,
            moddedmc_api::abi::ENTITY_HANGING | moddedmc_api::abi::ENTITY_PUSH_IGNORED,
        ) {
            let moved = entities
                .with_entity(world, id, |mob| {
                    let Some(destination) =
                        read_state(mob).and_then(|state| owners.get(&state.owner?).copied())
                    else {
                        return false;
                    };
                    if mob.flags() & ENTITY_ALIVE == 0 {
                        return false;
                    }
                    // Teleport the recruit itself. An attached mount stays behind.
                    if mob.vehicle().is_some() && (!mob.stop_riding() || mob.vehicle().is_some()) {
                        return false;
                    }
                    if mobs.passengers(mob).is_empty() {
                        mob.set_position(destination);
                    } else if !mob.teleport_with_passengers(destination, 0, |_| {}) {
                        return false;
                    }
                    if let Some(ai) = MOB_AI.get() {
                        ai.stop(mob);
                    }
                    true
                })
                .unwrap_or(false);
            count += usize::from(moved);
        }
        count
    });
    match count {
        Some(count) => {
            command.reply(&format!(
                "Teleported {count} loaded recruits to their owners"
            ));
            1
        }
        None => 0,
    }
}

/// Stock-client equivalent of MessageAssignRecruitToPlayer.java:37-46.
pub(crate) fn transfer(command: moddedmc_api::Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(entities), Some(ai)) =
        (command.player, MOBS.get(), ENTITIES.get(), MOB_AI.get())
    else {
        return 0;
    };
    let mut recruit_uuid = None;
    let mut recipient_uuid = None;
    if !commands.select(&command, "recruit", Argument::Entity, |_, entity, _| {
        recruit_uuid = mobs.uuid(entity);
    }) || !commands.select(&command, "recipient", Argument::Player, |_, entity, _| {
        recipient_uuid = mobs.uuid(entity);
    }) {
        return 0;
    }
    let (Some(recruit_uuid), Some(recipient_uuid)) = (recruit_uuid, recipient_uuid) else {
        return 0;
    };
    let transferred = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            let recipient_id = mobs.by_uuid(world, &recipient_uuid)?;
            let id = mobs.by_uuid(world, &recruit_uuid)?;
            let body = sender.body()?;
            let min = body.min.map(|v| v - 64.0);
            let max = body.max.map(|v| v + 64.0);
            if !entities
                .entities_matching(
                    world,
                    min,
                    max,
                    -1,
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                )
                .contains(&id)
            {
                return None;
            }
            let changed = entities.with_entity(world, id, |mob| {
                let Some((image, mut state)) = read_state_image(mob) else {
                    return false;
                };
                let previous = state.clone();
                if mob.flags() & ENTITY_ALIVE == 0
                    || !state.transfer(owner, recipient_uuid)
                    || !crate::unit_counts::commit_state_transition(
                        world, mob, &image, &previous, &state,
                    )
                {
                    return false;
                }
                clear_movement_target(world, mob);
                ai.stop(mob);
                true
            })?;
            if changed {
                let _ = entities.with_entity(world, recipient_id, |recipient| {
                    notify(Some(recipient), "A recruit has been transferred to you");
                });
            }
            Some(changed)
        })
        .flatten()
        .unwrap_or(false);
    if transferred {
        command.reply("Recruit transferred");
        1
    } else {
        command.reply(
            "Select your own loaded recruit within 64 blocks and another player in this dimension",
        );
        0
    }
}

fn army_command_bounds(min: [f64; 3], max: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (
        min.map(|value| value - ARMY_COMMAND_RANGE),
        max.map(|value| value + ARMY_COMMAND_RANGE),
    )
}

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
    if matches!(
        requested,
        "ungroup" | "assign" | "disband" | "disband-keep-team"
    ) && color.is_none()
    {
        command.reply(&format!("Usage: /recruits group <color> {requested}"));
        return 0;
    }
    let order = match requested {
        "face" => None,
        "follow" => Some(Order::Follow),
        "hold" => Some(Order::Hold),
        "hold-here" => Some(Order::HoldHere),
        "return" => Some(Order::Return),
        "wander" => Some(Order::Wander),
        "protect" => Some(Order::Protect),
        "work" => Some(Order::Work),
        "status" | "neutral" | "aggressive" | "raid" | "passive" | "forward" | "backward"
        | "move" | "ungroup" | "assign" | "disband" | "disband-keep-team" | "shields-up"
        | "shields-down" => None,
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
    let advance = match requested {
        "forward" => Some(10.0),
        "backward" => Some(-10.0),
        _ => None,
    };
    let result = player
        .with_entity_context(|world, owner_entity| {
            let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
                return None;
            };
            let owner = mobs.uuid(owner_entity)?;
            let group = match color {
                Some(name) => {
                    let Some(selection) = crate::groups::resolve(world, owner, name) else {
                        command.reply("Unknown owned group or banner color");
                        return None;
                    };
                    Some(selection)
                }
                None => None,
            };
            let owner_view = owner_entity.view()?;
            let center = owner_view.position;
            // CommandEvents.java:134-145 selects a block within 100 blocks of the owner.
            let move_target = if requested == "move" {
                owner_entity.eye_height().and_then(|height| {
                    let eye = [center[0], center[1] + height, center[2]];
                    let yaw = f64::from(owner_view.yaw).to_radians();
                    let pitch = f64::from(owner_view.pitch).to_radians();
                    let end = [
                        eye[0] - yaw.sin() * pitch.cos() * 100.0,
                        eye[1] - pitch.sin() * 100.0,
                        eye[2] + yaw.cos() * pitch.cos() * 100.0,
                    ];
                    let hit = world.outline_with_fluids(eye, end)?;
                    hit.hit.then_some([hit.block.x, hit.block.y, hit.block.z])
                })
            } else {
                None
            };
            let deferred = crate::groups::ArmyOrder::new(
                order,
                aggression,
                advance,
                move_target,
                requested,
                center,
                [owner_view.yaw, owner_view.pitch],
            );
            let mut nearby = Vec::new();
            let (body_min, body_max) = owner_entity
                .body()
                .map_or((center, center), |body| (body.min, body.max));
            let (min, max) = army_command_bounds(body_min, body_max);
            let mut owned = 0usize;
            let mut updated = 0usize;
            let mut classes: HashMap<&'static str, usize> = HashMap::new();
            let retained_faction = if requested == "disband-keep-team" {
                let Some(factions) = crate::factions::load(world) else {
                    command.reply("Faction storage unavailable");
                    return None;
                };
                factions.team_of(owner).map(str::to_owned)
            } else {
                None
            };
            for id in entities.entities_matching(
                world,
                min,
                max,
                -1,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                let result = entities
                    .with_entity(world, id, |mob| {
                        crate::groups::reconcile(world, mob);
                        if mob.flags() & ENTITY_ALIVE == 0 {
                            return None;
                        }
                        let mut recruit = read_state(mob)?;
                        if requested == "assign" {
                            let group = group.as_ref()?;
                            return group.assign(&mut recruit, owner).then(|| {
                                let changed = write_state(mob, &recruit);
                                if changed {
                                    crate::groups::observe(world, mob, &recruit);
                                }
                                (recruit.class.profile().id, changed)
                            });
                        }
                        if !matches_army_selection(&recruit, owner, group.as_ref()) {
                            return None;
                        }
                        if let Some(uuid) = mobs.uuid(mob) {
                            nearby.push(uuid);
                        }
                        let class = recruit.class.profile().id;
                        if requested != "status" && crate::special::delivering(&recruit) {
                            return Some((class, false));
                        }
                        // MessageDisbandGroup.java:44-55 and AbstractRecruitEntity.java:2046-2047
                        // dismiss group members. Apply the existing dismissal to loaded units.
                        if matches!(requested, "disband" | "disband-keep-team") {
                            let changed = disband_with_faction(
                                world,
                                mob,
                                &recruit,
                                retained_faction.clone(),
                            );
                            if changed {
                                crate::groups::forget(world, mob);
                            }
                            return Some((class, changed));
                        }
                        if requested == "ungroup" {
                            clear_banner_group(&mut recruit);
                            let changed = write_state(mob, &recruit);
                            if changed {
                                crate::groups::observe(world, mob, &recruit);
                            }
                            return Some((class, changed));
                        }
                        let changed =
                            deferred.is_some_and(|order| order.apply(world, mob, &mut recruit));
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
            let queued = match (group, deferred) {
                (Some(group), Some(order)) => {
                    crate::groups::queue_order(world, owner, &group, order, &nearby)?
                }
                _ => 0,
            };
            let counts = classes
                .into_iter()
                .map(|(class, count)| format!("{}: {count}", class.trim_start_matches("recruits:")))
                .collect::<Vec<_>>()
                .join(", ");
            Some((owned, updated, counts, queued))
        })
        .flatten();
    let Some((owned, updated, counts, queued)) = result else {
        command.reply("Cannot resolve your player UUID or current dimension");
        return 0;
    };
    if requested == "status" {
        command.reply(&format!(
            "Your {owned} loaded recruits within {ARMY_COMMAND_RANGE} blocks: {counts}"
        ));
    } else {
        command.reply(&format!(
            "Order {requested}: updated {updated}/{owned} of your loaded recruits within {ARMY_COMMAND_RANGE} blocks"
        ));
    }
    if queued != 0 {
        command.reply(&format!("Queued for {queued} additional group members"));
    }
    1
}

type Nbt = HashMap<String, Value>;

static STORAGE: OnceLock<MobStorage> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static MOB_REPLACEMENT: OnceLock<MobReplacement> = OnceLock::new();
static MOB_HAND: OnceLock<MobHandTransaction> = OnceLock::new();
static FLUID_GEOMETRY: OnceLock<FluidGeometry> = OnceLock::new();

pub fn initialize() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    let _ = STORAGE.set(mobs::require_storage()?);
    let hands = interaction::require_mob_hand_transaction()?;
    hands.require_entity_edits()?;
    let _ = MOB_HAND.set(hands);
    let _ = MOB_REPLACEMENT.set(mob_replacement::require()?);
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    stacks.require_extension(stacks::StacksExtension::Component)?;
    let _ = STACKS.set(stacks);
    let _ = TAGS.set(tags::require()?);
    let _ = FLUID_GEOMETRY.set(fluid_world::require_geometry()?);
    Ok(())
}

pub(crate) fn pick_fluid_source(
    world: World<'_>,
    eye: [f64; 3],
    end: [f64; 3],
    block: Option<Pos>,
) -> Option<Pos> {
    let geometry = FLUID_GEOMETRY.get()?;
    let fluids = fluid_world::require().ok()?;
    move_pick(eye, end, block, |pos| {
        fluids.inspect(world, pos).is_some_and(|fluid| fluid.source)
            && geometry.clip(world, pos, eye, end).is_some()
    })
}

// CommandEvents.java:134-145 uses player.pick(100, 1F, true).
// Traverse the ray's cells in order, clipping actual fluid shapes until the
// host's first solid hit. Both shapes in the same cell select that cell.
fn move_pick(
    from: [f64; 3],
    to: [f64; 3],
    solid: Option<Pos>,
    mut fluid_hit: impl FnMut(Pos) -> bool,
) -> Option<Pos> {
    let delta: [f64; 3] = std::array::from_fn(|i| to[i] - from[i]);
    let mut cell = from.map(|v| v.floor() as i32);
    let end = to.map(|v| v.floor() as i32);
    let step = delta.map(|d| {
        if d > 0.0 {
            1
        } else if d < 0.0 {
            -1
        } else {
            0
        }
    });
    let stride = delta.map(|d| {
        if d == 0.0 {
            f64::INFINITY
        } else {
            1.0 / d.abs()
        }
    });
    let mut next: [f64; 3] = std::array::from_fn(|i| match step[i] {
        1 => (f64::from(cell[i]) + 1.0 - from[i]) * stride[i],
        -1 => (from[i] - f64::from(cell[i])) * stride[i],
        _ => f64::INFINITY,
    });
    loop {
        let pos = Pos {
            x: cell[0],
            y: cell[1],
            z: cell[2],
        };
        if solid == Some(pos) || fluid_hit(pos) {
            return Some(pos);
        }
        if cell == end {
            return solid;
        }
        let axis = if next[0] < next[1] && next[0] < next[2] {
            0
        } else if next[1] < next[2] {
            1
        } else {
            2
        };
        if next[axis] > 1.0 {
            return solid;
        }
        cell[axis] += step[axis];
        next[axis] += stride[axis];
    }
}

// The host applies vanilla durability and Unbreaking to the complete stack.
// Empty returned bytes mean breakage; a failed or oversized result must not
// erase the player's equipment.
fn wear_slot(
    slot: &mut Option<Vec<u8>>,
    damage: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Option<bool> {
    let Some(before) = slot.as_deref() else {
        return Some(false);
    };
    let after = damage(before)?;
    if after.len() > 512 {
        return None;
    }
    if after == before {
        return Some(false);
    }
    *slot = (!after.is_empty()).then_some(after);
    Some(true)
}

// AbstractRecruitEntity.java:1747-1760; BowmanEntity.java:195;
// CrossbowWeapon.java:159. One durability point per attack.
pub(crate) fn wear_main_hand(state: &mut Recruit) -> Option<(bool, bool)> {
    let stacks = STACKS.get()?;
    wear_and_reequip(state, 0, |bytes| stacks.damage(bytes, 1))
}

/// A broken item releases its slot before selecting a compatible spare.
/// Keep the full saved stack and remove exactly the one that was equipped.
fn wear_and_reequip(
    state: &mut Recruit,
    slot: usize,
    damage: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Option<(bool, bool)> {
    let changed = wear_slot(&mut state.equipment[slot], damage)?;
    let broken = changed && state.equipment[slot].is_none();
    if broken {
        reequip_spare(state, slot);
    }
    Some((changed, broken))
}

pub(crate) fn reequip_spare(state: &mut Recruit, slot: usize) -> bool {
    if state.equipment[slot].is_some() {
        return false;
    }
    let mut best: Option<usize> = None;
    for (index, item) in state.spare_equipment.iter().enumerate() {
        if spare_slot(state.class, item) == Some(slot)
            && best.is_none_or(|old| preferred_spare(slot, item, &state.spare_equipment[old]))
        {
            best = Some(index);
        }
    }
    let Some(index) = best else {
        return false;
    };
    let item = &state.spare_equipment[index];
    let Some(count) = crate::model::stack_count(item) else {
        return false;
    };
    let Some(equipped) = crate::model::with_stack_count(item, 1) else {
        return false;
    };
    if count == 1 {
        if crate::inventory::take_supply_stack(state, index).is_none() {
            return false;
        }
    } else {
        let Some(left) = crate::model::with_stack_count(item, count - 1) else {
            return false;
        };
        state.spare_equipment[index] = left;
    }
    state.equipment[slot] = Some(equipped);
    true
}

// AbstractInventoryEntity.canReplaceCurrentItem: prefer armor defense then
// toughness, compare melee weapons by attack damage, and use the less worn
// stack for identical items. Do not discard the other candidates.
fn preferred_spare(slot: usize, candidate: &[u8], current: &[u8]) -> bool {
    let (Some(next), Some(old)) = (item_id(candidate), item_id(current)) else {
        return false;
    };
    let damage = |bytes: &[u8]| {
        fastnbt::from_bytes::<Nbt>(bytes)
            .ok()
            .and_then(|fields| match fields.get("components") {
                Some(Value::Compound(components)) => match components.get("minecraft:damage") {
                    Some(Value::Int(damage)) => Some(*damage),
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or(0)
    };
    if slot >= 2 {
        let next_stats = ai::spare_armor_attributes(candidate, slot)
            .unwrap_or_else(|| crate::model::armor_piece(&next, slot));
        let old_stats = ai::spare_armor_attributes(current, slot)
            .unwrap_or_else(|| crate::model::armor_piece(&old, slot));
        if next_stats != old_stats {
            return next_stats > old_stats;
        }
    } else if slot == 0 {
        let next_sword = next.ends_with("_sword");
        let old_sword = old.ends_with("_sword");
        let next_axe = next.ends_with("_axe");
        let old_axe = old.ends_with("_axe");
        if next_sword && !old_sword && !old_axe {
            return true;
        }
        if (next_sword && (old_sword || old_axe)) || (next_axe && old_axe) {
            let next_damage = ai::spare_attack_damage(candidate)
                .unwrap_or_else(|| f64::from(Recruit::weapon_damage_for(&next)));
            let old_damage = ai::spare_attack_damage(current)
                .unwrap_or_else(|| f64::from(Recruit::weapon_damage_for(&old)));
            if next_damage != old_damage {
                return next_damage > old_damage;
            }
        }
    }
    next == old && damage(candidate) < damage(current)
}

// AbstractRecruitEntity.java:1685-1744 overrides the vanilla amount with one
// durability point for each armor piece, regardless of damage magnitude.
pub(crate) fn wear_armor(
    world: World<'_>,
    mob: Entity<'_>,
    damage_type: &str,
    amount: f32,
    _health_damage: f32,
    _absorbed_damage: f32,
) {
    let Some(mut state) = ai::state(mob) else {
        return;
    };
    if amount <= 0. {
        return;
    }
    // AbstractRecruitEntity.java:1364-1372: morale loss is independent of armor.
    // The accepted-damage callback excludes refused hits.
    let morale_changed = state.record_hurt();
    let mut armor_changed = false;
    let mut armor_broken = [false; 4];
    if let (Some(tags), Some(stacks)) = (TAGS.get(), STACKS.get())
        && !tags.contains("damage_type", "minecraft:bypasses_armor", damage_type)
    {
        for (index, tag) in ["foot_armor", "leg_armor", "chest_armor", "head_armor"]
            .into_iter()
            .enumerate()
        {
            if !state.equipment[index + 2]
                .as_deref()
                .and_then(item_id)
                .is_some_and(|id| tags.contains("item", &format!("minecraft:{tag}"), &id))
            {
                continue;
            }
            if let Some((changed, broken)) =
                wear_and_reequip(&mut state, index + 2, |bytes| stacks.damage(bytes, 1))
            {
                armor_changed |= changed;
                armor_broken[index] = broken;
            }
        }
    }
    if (morale_changed || armor_changed) && write_state(mob, &state) {
        if armor_changed {
            let _ = sync_equipment_attributes(mob, &state);
        }
        for (index, broken) in armor_broken.into_iter().enumerate() {
            if broken {
                play_break_and_reequip_sound(world, mob, &state, index + 2);
            }
        }
        if morale_changed {
            ai::apply_morale_effects(mob, &state);
        }
    }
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

pub(crate) fn equipment_slot(id: &str, bytes: &[u8]) -> Option<usize> {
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

pub(crate) fn recruit_equipment_slot(class: Class, id: &str, bytes: &[u8]) -> Option<usize> {
    if crate::ammo::accepts_special_arrow(class, id) {
        Some(1)
    } else {
        equipment_slot(id, bytes)
    }
}

// RecruitEntity.java:94-95, RecruitShieldmanEntity.java:84-85,
// MessengerEntity, ScoutEntity, VillagerNobleEntity and SiegeEngineerEntity.
pub(crate) fn mainhand_allowed(class: Class, id: &str) -> bool {
    match class {
        Class::Recruit | Class::Shieldman | Class::Noble | Class::SiegeEngineer => {
            !matches!(id, "minecraft:bow" | "minecraft:crossbow")
        }
        Class::Messenger | Class::Scout => id != "minecraft:crossbow",
        _ => true,
    }
}

pub(crate) fn spare_slot(class: Class, item: &[u8]) -> Option<usize> {
    let id = item_id(item)?;
    let slot = equipment_slot(&id, item)?;
    if (slot == 0 && !mainhand_allowed(class, &id))
        || (slot == 1 && id != "minecraft:shield")
        || (matches!(class, Class::Bowman | Class::Crossbowman)
            && (id.ends_with("_sword") || id == "minecraft:shield"))
        || (class == Class::Bowman && id == "minecraft:crossbow")
        || (matches!(class, Class::Captain | Class::PatrolLeader)
            && matches!(id.as_str(), "minecraft:bow" | "minecraft:crossbow"))
    {
        return None;
    }
    Some(slot)
}

fn equipment_sound(id: &str, bytes: &[u8]) -> Option<String> {
    if let Ok(fields) = fastnbt::from_bytes::<Nbt>(bytes)
        && let Some(Value::Compound(components)) = fields.get("components")
        && let Some(Value::Compound(equippable)) = components.get("minecraft:equippable")
    {
        if let Some(Value::String(sound)) = equippable.get("equip_sound") {
            return Some(sound.clone());
        }
        if let Some(Value::Compound(sound)) = equippable.get("equip_sound")
            && let Some(Value::String(id)) = sound.get("sound_id")
        {
            return Some(id.clone());
        }
        return Some("minecraft:item.armor.equip_generic".into());
    }
    if equipment_slot(id, bytes)? < 2 {
        return None;
    }
    let material = match id.strip_prefix("minecraft:") {
        Some("elytra") => "elytra",
        Some("turtle_helmet") => "turtle",
        Some(name) if name.starts_with("chainmail_") => "chain",
        Some(name) if name.starts_with("golden_") => "gold",
        Some(name) => match name.split('_').next()? {
            material @ ("leather" | "iron" | "diamond" | "netherite" | "copper") => material,
            _ => "generic",
        },
        None => "generic",
    };
    Some(format!("minecraft:item.armor.equip_{material}"))
}

pub(crate) fn play_equipment_sound(world: World<'_>, mob: Entity<'_>, bytes: &[u8]) {
    if let (Some(effects), Some(view), Some(id)) =
        (crate::EFFECTS.get(), mob.view(), item_id(bytes))
        && let Some(sound) = equipment_sound(&id, bytes)
    {
        let _ = effects.play_sound(
            world,
            view.position,
            &sound,
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.0,
            1.0,
        );
    }
}

pub(crate) fn play_break_sound(world: World<'_>, mob: Entity<'_>) {
    play_recruit_sound(world, mob, "minecraft:entity.item.break", 0.8);
}

/// Only call after successfully saving the replacement equipment.
pub(crate) fn play_break_and_reequip_sound(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    slot: usize,
) {
    play_break_sound(world, mob);
    if let Some(stack) = state.equipment[slot].as_deref() {
        play_equipment_sound(world, mob, stack);
    }
}

pub(crate) fn play_recruit_sound(world: World<'_>, mob: Entity<'_>, sound: &str, volume: f32) {
    if let (Some(effects), Some(view)) = (crate::EFFECTS.get(), mob.view()) {
        let seed = moddedmc_api::tick_count() ^ (mob.id() as u64);
        let pitch = 0.8 + (seed % 401) as f32 / 1000.0;
        let _ = effects.play_sound(
            world,
            view.position,
            sound,
            moddedmc_api::effects::SOUND_NEUTRAL,
            volume,
            pitch,
        );
    }
}

pub(crate) fn single_item_stack(bytes: &[u8], count: u32) -> Option<Vec<u8>> {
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
    (encoded.len() <= 512).then_some(encoded)
}

// Effective use_remainder is an ItemStackTemplate, whose count defaults to one.
// This is distinct from a crafting remainder and preserves the complete patch.
fn decode_food_remainder(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut wrapper: Nbt = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(mut item) = wrapper.remove("value")? else {
        return None;
    };
    if !item.contains_key("count") && !item.contains_key("Count") {
        item.insert("count".into(), Value::Int(1));
    }
    let bytes = fastnbt::to_bytes(&item).ok()?;
    let id = item_id(&bytes)?;
    (id != "minecraft:air"
        && crate::model::stack_count(&bytes).is_some()
        && bytes.len() <= crate::model::MAX_EQUIPMENT_ITEM_BYTES)
        .then_some(bytes)
}

fn food_remainder(item: &[u8]) -> Option<Option<(Vec<u8>, u32)>> {
    let stacks = STACKS.get()?;
    let Some(component) = stacks.component(item, "minecraft:use_remainder") else {
        return Some(None);
    };
    let remainder = decode_food_remainder(&component)?;
    let limit = stacks.info(&remainder)?.max_count;
    Some(Some((remainder, limit)))
}

fn consume_reserved(
    state: &mut Recruit,
    slot: usize,
    remainder: Option<(Vec<u8>, u32)>,
) -> Option<()> {
    let mut next = state.clone();
    let item = next.food_reserve.get(slot)?;
    let count = crate::model::stack_count(item)?;
    if count == 1 {
        next.food_reserve.remove(slot);
    } else {
        next.food_reserve[slot] = crate::model::with_stack_count(item, count - 1)?;
    }
    if let Some((item, limit)) = remainder
        && !next.stock_remainder(item, limit)
    {
        return None;
    }
    *state = next;
    Some(())
}

/// Consume one reserved food item as part of the next persisted needs update.
pub(crate) fn eat_reserved(state: &mut Recruit) -> Option<f32> {
    let inspection = stacks::require_inspection().ok()?;
    let (slot, food) = state
        .food_reserve
        .iter()
        .enumerate()
        .find_map(|(slot, item)| {
            let id = item_id(item)?;
            if crate::config::food_blacklisted(&id) {
                return None;
            }
            let food = inspection.food(item)?;
            (food.nutrition >= 0 && food.saturation.is_finite() && food.saturation >= 0.0)
                .then_some((slot, food))
        })?;
    let remainder = food_remainder(&state.food_reserve[slot])?;
    consume_reserved(state, slot, remainder)?;
    state.eat(food.nutrition, food.saturation);
    Some(food.saturation)
}

pub(crate) fn sync_equipment_attributes(mob: Entity<'_>, state: &Recruit) -> bool {
    let Some(health) = crate::MOB_HEALTH.get() else {
        return false;
    };
    let (armor, toughness) = state.armor_attributes();
    health.set_attribute(mob, "minecraft:armor", armor)
        && health.set_attribute(mob, "minecraft:armor_toughness", toughness)
}

fn reduced_stack(bytes: &[u8], count: u32, amount: u32) -> Option<Vec<u8>> {
    let remaining = count.checked_sub(amount)?;
    if amount == 0 {
        return Some(bytes.to_vec());
    }
    if remaining == 0 {
        return Some(Vec::new());
    }
    let mut fields: Nbt = fastnbt::from_bytes(bytes).ok()?;
    if fields.contains_key("Count") {
        fields.insert("Count".into(), Value::Byte(i8::try_from(remaining).ok()?));
    } else {
        fields.insert("count".into(), Value::Int(i32::try_from(remaining).ok()?));
    }
    fastnbt::to_bytes(&fields).ok()
}

pub(crate) fn commit_hand(
    ctx: &UseMob<'_>,
    expected: &[u8],
    state: &Recruit,
    amount: u32,
    credit: Option<&[u8]>,
    archive: Option<ArchiveEdit<'_>>,
) -> bool {
    commit_hand_inner(ctx, expected, state, amount, credit, archive, false)
}

fn commit_hand_inner(
    ctx: &UseMob<'_>,
    expected: &[u8],
    state: &Recruit,
    amount: u32,
    credit: Option<&[u8]>,
    archive: Option<ArchiveEdit<'_>>,
    use_inventory: bool,
) -> bool {
    let hand = ctx.stack.read().unwrap_or_default();
    let debit = if ctx.creative { 0 } else { amount };
    let available = ctx.stack.count();
    if !use_inventory && debit > available {
        return false;
    }
    let additional = debit.saturating_sub(available);
    let Some(after) = reduced_stack(&hand, available, debit.min(available)) else {
        return false;
    };
    MOB_HAND.get().is_some_and(|transaction| {
        transaction.compare(
            ctx,
            StackEdit {
                expected: &hand,
                replacement: &after,
            },
            PayloadEdit {
                expected,
                replacement: &state.encode(),
            },
            credit,
            additional,
            archive,
        )
    })
}

fn equip(
    ctx: &UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    expected: &[u8],
    mut state: Recruit,
) -> UseResult {
    let Some(bytes) = ctx.stack.read() else {
        return UseResult::Pass;
    };
    let Some(id) = item_id(&bytes) else {
        return UseResult::Pass;
    };
    let Some(slot) = recruit_equipment_slot(state.class, &id, &bytes) else {
        return UseResult::Pass;
    };
    if slot == 0 && !mainhand_allowed(state.class, &id) {
        notify(Some(player), "This recruit class cannot equip that weapon");
        return UseResult::Success;
    }
    let Some(item) = single_item_stack(&bytes, ctx.stack.count()) else {
        notify(Some(player), "This item cannot be equipped safely");
        return UseResult::Fail;
    };
    // Sneak-use gear already occupying its intended slot to supply a spare.
    if ctx.sneaking
        && state.equipment[slot].is_some()
        && spare_slot(state.class, &item) == Some(slot)
    {
        if !state.stock_equipment(item) {
            notify(Some(player), "Recruit equipment reserve is full");
            return UseResult::Success;
        }
        if !commit_hand(ctx, expected, &state, 1, None, None) {
            return UseResult::Fail;
        }
        notify(Some(player), &format!("Stored spare {id}"));
        return UseResult::Success;
    }
    if state.equipment[slot].as_ref() == Some(&item) {
        return UseResult::Success;
    }
    let previous = state.equipment[slot].replace(item);
    let equipped = if slot < 2 {
        let main_hand = slot == 0;
        let native_before = crate::shield::held_stack(mob, main_hand).unwrap_or_default();
        let Some(after) = reduced_stack(&bytes, ctx.stack.count(), u32::from(!ctx.creative)) else {
            return UseResult::Fail;
        };
        MOB_HAND.get().is_some_and(|transaction| {
            transaction.compare_entity(
                ctx,
                StackEdit {
                    expected: &bytes,
                    replacement: &after,
                },
                PayloadEdit {
                    expected,
                    replacement: &state.encode(),
                },
                previous.as_deref(),
                Some(MobHandEquipmentEdit {
                    main_hand,
                    suppress_drop: true,
                    stack: StackEdit {
                        expected: &native_before,
                        replacement: state.equipment[slot].as_deref().unwrap_or_default(),
                    },
                }),
            )
        })
    } else {
        commit_hand(ctx, expected, &state, 1, previous.as_deref(), None)
    };
    if !equipped {
        return UseResult::Fail;
    }
    let _ = sync_equipment_attributes(mob, &state);
    play_equipment_sound(ctx.world, mob, &bytes);
    notify(Some(player), &format!("Equipped {id}"));
    UseResult::Success
}

fn held_id(stack: &moddedmc_api::interaction::Stack<'_>) -> Option<String> {
    item_id(&stack.read()?)
}

pub(crate) fn read_state(mob: Entity<'_>) -> Option<Recruit> {
    read_state_image(mob).map(|(_, state)| state)
}

fn read_state_image(mob: Entity<'_>) -> Option<(Vec<u8>, Recruit)> {
    let mobs = MOBS.get()?;
    let class = Class::from_id(mobs.kind(mob)?)?;
    let encoded = mobs.state(mob)?;
    let state = if encoded.is_empty() {
        Recruit::new(class, mob.view()?.position)
    } else {
        Recruit::decode(&encoded)?
    };
    (class == state.class).then_some((encoded, state))
}

pub(crate) fn write_state(mob: Entity<'_>, state: &Recruit) -> bool {
    MOBS.get()
        .is_some_and(|mobs| mobs.set_state(mob, &state.encode()))
}

pub(crate) fn is_villager_type(id: &str) -> bool {
    // The host exposes Pumpkin's resource name, which omits the vanilla namespace.
    matches!(id, "villager" | "minecraft:villager")
}

// VillagerEvents.java:242–244 copies only a nonempty custom name.
fn inherited_villager_name(
    data: &[u8],
    display_name: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let fields: Nbt = fastnbt::from_bytes(data).ok()?;
    fields.get("CustomName")?;
    let name = display_name()?;
    if name.is_empty() {
        return None;
    }
    Some(serde_json::json!({ "text": name }).to_string())
}

pub(crate) fn is_adult_villager(data: &[u8]) -> bool {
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
    eligible_villager(world, pos, exclude, 4., 1)
}

pub(crate) fn eligible_villager(
    world: World<'_>,
    pos: [f64; 3],
    exclude: i32,
    radius: f64,
    minimum: usize,
) -> Option<(i32, Vec<u8>)> {
    let (Some(entities), Some(storage), Some(mobs)) = (ENTITIES.get(), STORAGE.get(), MOBS.get())
    else {
        return None;
    };
    let min = [
        pos[0] - radius,
        pos[1] - radius.min(3. + (radius - 4.).max(0.)),
        pos[2] - radius,
    ];
    let max = [
        pos[0] + radius,
        pos[1] + radius.min(3. + (radius - 4.).max(0.)),
        pos[2] + radius,
    ];
    let candidates: Vec<_> = entities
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
                    (distance <= radius * radius).then_some((id, data, distance))
                })
                .flatten()
        })
        .collect();
    if candidates.len() < minimum {
        return None;
    }
    candidates
        .into_iter()
        .min_by(|(_, _, a), (_, _, b)| a.total_cmp(b))
        .map(|(id, data, _)| (id, data))
}

fn disband(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    if !disband_with_faction(world, mob, state, None) {
        return false;
    }
    crate::groups::forget(world, mob);
    true
}

pub(crate) fn disband_with_faction(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    faction: Option<String>,
) -> bool {
    if state.original_villager.is_none() || faction.is_some() {
        let Some((image, current)) = read_state_image(mob).filter(|(_, current)| current == state)
        else {
            return false;
        };
        let mut dismissed = state.clone();
        let released = if faction.is_some() {
            dismissed.release(faction)
        } else {
            dismissed.dismiss()
        };
        if !released
            || !crate::unit_counts::commit_state_transition(
                world, mob, &image, &current, &dismissed,
            )
        {
            return false;
        }
        crate::factions::sync_recruit_team(world, mob, &dismissed);
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        clear_movement_target(world, mob);
        ai::clear(mob.id());
        return true;
    }
    let Some((storage, replacement, mobs)) = STORAGE
        .get()
        .zip(MOB_REPLACEMENT.get())
        .zip(MOBS.get())
        .map(|((storage, replacement), mobs)| (storage, replacement, mobs))
    else {
        return false;
    };
    let (Some(uuid), Some(expected), Some(original)) = (
        mobs.uuid(mob),
        storage.save(mob),
        state.original_villager.as_deref(),
    ) else {
        return false;
    };
    // Only use the original snapshot if this is still the same recruit state.
    if read_state(mob).as_ref() != Some(state) {
        return false;
    }
    let arrows = state.arrow_stack();
    let drops: Vec<_> = state
        .equipment
        .iter()
        .flatten()
        .chain(arrows.iter())
        .chain(&state.food_reserve)
        .chain(&state.spare_equipment)
        .map(Vec::as_slice)
        .collect();
    if !crate::unit_counts::commit_removal(world, uuid, |archive| {
        replacement.restore_villager(world, mob, &expected, original, &drops, archive)
    }) {
        return false;
    }
    crate::factions::remove_recruit_holder(world, mob);
    ai::clear(mob.id());
    true
}

/// Returns true if payroll removed the entity or its owner.
pub(crate) fn tick_payment(
    world: World<'_>,
    mob: Entity<'_>,
    mut state: Recruit,
    visiting_upkeep: bool,
) -> bool {
    let rules = crate::config::payment();
    let Some(owner) = state.owner.filter(|_| rules.enabled) else {
        return false;
    };
    if !visiting_upkeep
        && state.upkeep.is_some()
        && state.payment_ticks.saturating_add(20) >= rules.interval_ticks
    {
        if state.payment_ticks != rules.interval_ticks {
            state.payment_ticks = rules.interval_ticks;
            let _ = write_state(mob, &state);
        }
        return false;
    }
    let result = state.advance_payment(rules);
    let mut removed = false;
    let saved = if result == Some(false) {
        match rules.action {
            crate::config::NoPaymentAction::MoraleLoss => {
                state.unpaid_morale_loss();
                let saved = write_state(mob, &state);
                if saved {
                    ai::apply_morale_effects(mob, &state);
                }
                saved
            }
            crate::config::NoPaymentAction::Disband => {
                removed = read_state(mob)
                    .filter(|current| current.owner == Some(owner))
                    .is_some_and(|current| disband(world, mob, &current));
                removed
            }
            crate::config::NoPaymentAction::DisbandKeepTeam => {
                let faction = crate::factions::faction_of(world, owner);
                removed = if faction.is_some() {
                    read_state(mob)
                        .filter(|current| current.owner == Some(owner))
                        .is_some_and(|current| disband_with_faction(world, mob, &current, faction))
                } else {
                    read_state(mob)
                        .filter(|current| current.owner == Some(owner))
                        .is_some_and(|current| disband(world, mob, &current))
                };
                removed
            }
            crate::config::NoPaymentAction::Despawn => {
                removed = mob.discard();
                if removed {
                    crate::unit_counts::forget(world, mob);
                    crate::factions::remove_recruit_holder(world, mob);
                    ai::clear(mob.id());
                }
                removed
            }
        }
    } else {
        write_state(mob, &state)
    };
    if saved
        && result == Some(false)
        && let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get())
        && let Some(id) = mobs.by_uuid(world, &owner)
    {
        let _ = entities.with_entity(world, id, |player| {
            notify(Some(player), "Recruit did not receive its wages");
        });
    }
    removed
}

/// Convert one real nearby adult villager into a persistent owned soldier.
/// Cost and original NBT are transferred with the spawn state. All callbacks
/// are synchronous on the server; a future durable host journal is required
/// to close process-crash windows between entity and player saves.
pub fn used_worksite(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if !ctx.main_hand {
        return BlockUseResult::Pass;
    }
    let (Some(content), Some(mobs)) = (CONTENT.get(), MOBS.get()) else {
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
    let price = u32::from(crate::config::hire_cost(class));
    let currency = hire_currency();
    if !ctx.creative && price != 0 && held_id(&ctx.stack).as_deref() != Some(currency) {
        show_hire_screen(player, class, price, true);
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
    if !crate::unit_counts::can_hire(ctx.world, owner) {
        notify(Some(player), "Recruit limit reached");
        return BlockUseResult::Success;
    }
    if !journal_worksite_hire(ctx, player, class, owner, source_id, &source, price) {
        notify(
            Some(player),
            "Recruit conversion failed; villager unchanged",
        );
        return BlockUseResult::Fail;
    }
    notify(
        Some(player),
        &format!(
            "Recruited a {} for {price} {currency}; right-click to command",
            class.profile().id
        ),
    );
    BlockUseResult::Success
}

fn show_hire_screen(player: Entity<'_>, class: Class, price: u32, worksite: bool) {
    let Some(player) = player.as_player() else {
        return;
    };
    let class = class.profile().id.trim_start_matches("recruits:");
    let currency = hire_currency().trim_start_matches("minecraft:");
    let destination = if worksite {
        "the table while an adult, unmounted villager is within four blocks"
    } else {
        "this recruit"
    };
    player.show_menu(&moddedmc_api::Menu {
        title: "Recruitment".into(),
        body: format!(
            "Hire {class} for {price} {currency}. Hold payment and right-click {destination}."
        ),
        buttons: vec![moddedmc_api::MenuButton {
            label: "Close".into(),
            tooltip: String::new(),
            action: "recruits:close".into(),
        }],
    });
}

fn journal_worksite_hire(
    ctx: &mut UseBlock<'_>,
    player: Entity<'_>,
    class: Class,
    owner: [u8; 16],
    source_id: i32,
    snapshot: &[u8],
    price: u32,
) -> bool {
    let (Some(entities), Some(replacement)) = (ENTITIES.get(), MOB_REPLACEMENT.get()) else {
        return false;
    };
    let Some(uuid) = publication_uuid(ctx.world) else {
        return false;
    };
    let payment = if ctx.creative || price == 0 {
        None
    } else {
        let Some(hand) = ctx.stack.read() else {
            return false;
        };
        let held = ctx.stack.count();
        let Some(after) = reduced_stack(&hand, held, price.min(held)) else {
            return false;
        };
        Some((hand, after, price.saturating_sub(held)))
    };
    let world = ctx.world;
    entities
        .with_entity(world, source_id, |villager| {
            let Some(view) = villager.view() else {
                return false;
            };
            let position = view.position;
            let name = inherited_villager_name(snapshot, || villager.display_name());
            let mut state = Recruit::new_in_world(class, position, world);
            state.original_villager = Some(snapshot.to_vec());
            if !state.hire(owner, position) {
                return false;
            }
            state.group = Some(owner);
            crate::unit_counts::commit_hire(world, uuid, owner, |archive| {
                replacement.replace_villager(
                    world,
                    villager,
                    snapshot,
                    mob_replacement::Spawn {
                        uuid,
                        kind: class.profile().id,
                        position,
                        state: &state.encode(),
                        name: name.as_deref(),
                    },
                    crate::config::release_job_site(),
                    payment.as_ref().map(|(expected, replacement, additional)| {
                        (
                            player,
                            &mut ctx.stack,
                            StackEdit {
                                expected,
                                replacement,
                            },
                            *additional,
                        )
                    }),
                    archive,
                )
            })
        })
        .unwrap_or(false)
}

fn publication_uuid(world: World<'_>) -> Option<[u8; 16]> {
    let mut uuid = [0; 16];
    for pair in uuid.as_chunks_mut::<2>().0 {
        pair.copy_from_slice(&u16::try_from(world.random_int(65536)?).ok()?.to_be_bytes());
    }
    uuid[6] = (uuid[6] & 0x0f) | 0x40;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    Some(uuid)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn journal_noble_hire(
    ctx: &UseMob<'_>,
    player: Entity<'_>,
    class: Class,
    owner: [u8; 16],
    source: Option<(i32, Vec<u8>)>,
    group: NobleGroup,
    cost: u32,
    stock: PayloadEdit<'_>,
) -> bool {
    let (Some(entities), Some(replacement), Some(uuid)) = (
        ENTITIES.get(),
        MOB_REPLACEMENT.get(),
        publication_uuid(ctx.world),
    ) else {
        return false;
    };
    let hand = ctx.stack.read().unwrap_or_default();
    let debit = if ctx.creative { 0 } else { cost };
    let held = ctx.stack.count();
    let Some(after) = reduced_stack(&hand, held, debit.min(held)) else {
        return false;
    };
    let hire = |source: Option<(Entity<'_>, &[u8])>| {
        let location = source.map_or(player, |(villager, _)| villager);
        let Some(position) = location.view().map(|view| view.position) else {
            return false;
        };
        let mut recruit = Recruit::new_in_world(class, position, ctx.world);
        if !recruit.hire(owner, position) {
            return false;
        }
        recruit.original_villager = source.map(|(_, snapshot)| snapshot.to_vec());
        let name = source.and_then(|(villager, snapshot)| {
            inherited_villager_name(snapshot, || villager.display_name())
        });
        prepare_noble_hire(&mut recruit, owner, group);
        crate::unit_counts::commit_hire(ctx.world, uuid, owner, |archive| {
            replacement.purchase(
                ctx,
                PayloadEdit {
                    expected: stock.expected,
                    replacement: stock.replacement,
                },
                StackEdit {
                    expected: &hand,
                    replacement: &after,
                },
                debit.saturating_sub(held),
                source,
                mob_replacement::Spawn {
                    uuid,
                    kind: class.profile().id,
                    position,
                    state: &recruit.encode(),
                    name: name.as_deref(),
                },
                crate::config::release_job_site(),
                archive,
            )
        })
    };
    if let Some((id, snapshot)) = source {
        entities
            .with_entity(ctx.world, id, |villager| hire(Some((villager, &snapshot))))
            .unwrap_or(false)
    } else {
        hire(None)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct NobleGroup(pub Option<u8>);

fn prepare_noble_hire(state: &mut Recruit, owner: [u8; 16], group: NobleGroup) {
    state.order = Order::Follow;
    state.group = Some(owner);
    if let Some(color) = group.0 {
        assign_banner_group(state, owner, color);
    }
    if matches!(
        state.class,
        Class::Captain
            | Class::PatrolLeader
            | Class::Scout
            | Class::Messenger
            | Class::SiegeEngineer
    ) {
        for _ in 0..4 {
            state.gain_xp(
                crate::config::xp_threshold(),
                crate::config::xp_threshold(),
                None,
            );
        }
    }
}

pub(crate) fn spawn_hired(
    world: World<'_>,
    state: &Recruit,
    custom_name: Option<&str>,
) -> Option<i32> {
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let id = mobs.spawn(world, state.class.profile().id, state.anchor)?;
    let initialized = entities
        .with_entity(world, id, |mob| {
            write_state(mob, state)
                && sync_equipment_attributes(mob, state)
                && mobs.make_persistent(mob)
                && custom_name.is_none_or(|name| mob.set_custom_name(name) == Some(true))
                && crate::unit_counts::transition(world, mob, state)
        })
        .unwrap_or(false);
    if !initialized {
        let _ = entities.with_entity(world, id, |mob| mob.discard());
        return None;
    }
    Some(id)
}

pub(crate) fn natural_snapshot(mob: Entity<'_>) -> Option<Vec<u8>> {
    let mobs = MOBS.get()?;
    if mobs.kind(mob).is_some()
        || mob.flags() & ENTITY_ALIVE == 0
        || !mobs.passengers(mob).is_empty()
        || mob.vehicle().is_some()
    {
        return None;
    }
    let snapshot = STORAGE.get()?.save(mob)?;
    (snapshot.len() <= 60_000).then_some(snapshot)
}

/// Preserve the original villager inventory when a noble replaces it.
pub(crate) fn spawn_natural_replacement(
    world: World<'_>,
    source_id: i32,
    source_uuid: [u8; 16],
    mut state: Recruit,
    snapshot: Vec<u8>,
    villager: bool,
) -> bool {
    let (Some(entities), Some(mobs), Some(replacement), Some(uuid)) = (
        ENTITIES.get(),
        MOBS.get(),
        MOB_REPLACEMENT.get(),
        publication_uuid(world),
    ) else {
        return false;
    };
    if villager {
        state.original_villager = Some(snapshot.clone());
    }
    entities
        .with_entity(world, source_id, |source| {
            if mobs.uuid(source) != Some(source_uuid) {
                return false;
            }
            let position = state.anchor;
            if villager && state.class == Class::Noble {
                use moddedmc_api::mobs::VillagerPoi;
                if let Some(meeting) = mobs.villager_poi(source, VillagerPoi::MeetingPoint) {
                    state.anchor =
                        [meeting.x, meeting.y, meeting.z].map(|coord| f64::from(coord) + 0.5);
                }
                if let Some(home_bed) = mobs.villager_poi(source, VillagerPoi::Home)
                    && let Some(mut trader) = crate::noble::new_trader(world)
                {
                    trader.home_bed = Some(home_bed);
                    state.noble = Some(trader);
                }
            }
            let name = villager
                .then(|| inherited_villager_name(&snapshot, || source.display_name()))
                .flatten();
            replacement.replace_root(
                world,
                source,
                &snapshot,
                mob_replacement::Spawn {
                    uuid,
                    kind: state.class.profile().id,
                    position,
                    state: &state.encode(),
                    name: name.as_deref(),
                },
                villager && crate::config::release_job_site(),
                None,
                None,
            )
        })
        .unwrap_or(false)
}

pub(crate) fn hire_currency() -> &'static str {
    crate::config::hire_currency(registered_item)
}

pub(crate) fn registered_item(id: &str) -> bool {
    STACKS
        .get()
        .is_some_and(|stacks| stacks.registry_id(id).is_some())
}

pub(crate) fn set_group(owner: [u8; 16], color: u8) -> [u8; 16] {
    // Every owner has independent banner formations, including same-color
    // groups. The owner UUID is preserved except for a domain-separated
    // deterministic color marker in the last two bytes.
    let mut group = owner;
    group[14] ^= 0xA7;
    group[15] ^= color;
    group
}

fn matches_army_selection(
    recruit: &Recruit,
    owner: [u8; 16],
    group: Option<&crate::groups::Selection>,
) -> bool {
    recruit.owner == Some(owner) && group.is_none_or(|group| group.matches(recruit, owner))
}

// MessageApplyNoGroup.java:41-48 clears group membership without disbanding.
fn clear_banner_group(recruit: &mut Recruit) {
    recruit.group = None;
    recruit.color = 0;
}

// MessageAssignNearbyRecruitsInGroup.java:39-43,50-60 assigns nearby
// commandable units to the destination group regardless of their old group.
fn assign_banner_group(recruit: &mut Recruit, owner: [u8; 16], color: u8) -> bool {
    if recruit.owner != Some(owner) {
        return false;
    }
    recruit.group = Some(set_group(owner, color));
    recruit.color = color;
    true
}

pub(crate) fn banner_color(id: &str) -> Option<u8> {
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

// CommandEvents.java:103-129 skips an already active movement state.
// A move uses state 0 (137-141), so repeating Wander preserves its destination.
// AbstractRecruitEntity.java:1005-1012 converts state 4 to 3, so hold-here can refresh.
pub(crate) fn apply_movement(recruit: &mut Recruit, order: Order, unit: [f64; 3], owner: [f64; 3]) {
    if let Some(upkeep) = &mut recruit.upkeep {
        upkeep.finish_visit();
    }
    recruit.route = None;
    recruit.clear_formation();
    recruit.target_order = None;
    if order == recruit.order && order != Order::HoldHere {
        return;
    }
    recruit.move_target = None;
    recruit.order = order;
    match order {
        Order::Hold => recruit.anchor = unit,
        Order::HoldHere => recruit.anchor = owner,
        _ => {}
    }
}

// CommandEvents.java:246-250, FormationUtils.java:114-116 and
// AbstractRecruitEntity.java:999-1003:
// assigning a new hold post also cancels the previous move destination.
pub(crate) fn set_hold_post(recruit: &mut Recruit, anchor: [f64; 3]) {
    if let Some(upkeep) = &mut recruit.upkeep {
        upkeep.finish_visit();
    }
    recruit.route = None;
    recruit.clear_formation();
    recruit.target_order = None;
    // The explicit destination uses Java follow state 3, not state 2
    // (which captures the recruit's own current position).
    recruit.order = Order::HoldHere;
    recruit.anchor = anchor;
    recruit.move_target = None;
}

// CommandEvents.java:147-175,201-205; FormationUtils.java:681-694.
// Unmounted units advance relative to their own position and the owner's look.
pub(crate) fn advance_post(
    unit: [f64; 3],
    yaw: f32,
    pitch: f32,
    distance: f64,
    mut air: impl FnMut(Pos) -> bool,
    mut clear: impl FnMut(Pos) -> bool,
    surface: impl FnOnce(i32, i32) -> Option<i32>,
) -> Option<[f64; 3]> {
    let [x, y, z] = offset_along_look(unit, yaw, pitch, distance);
    if !valid_formation_point([x, y, z]) {
        return None;
    }
    let pos = Pos {
        x: x as i32,
        y: y as i32,
        z: z as i32,
    };
    let clear_column = |clear: &mut dyn FnMut(Pos) -> bool, feet: Pos| {
        (0..3).all(|dy| {
            clear(Pos {
                y: feet.y + dy,
                ..feet
            })
        })
    };
    let height = if clear_column(&mut air, pos) {
        pos.y
    } else {
        let y = surface(pos.x, pos.z)?;
        if !clear_column(&mut clear, Pos { y, ..pos }) {
            return None;
        }
        y
    };
    Some([x, f64::from(height), z])
}

fn offset_along_look(unit: [f64; 3], yaw: f32, pitch: f32, distance: f64) -> [f64; 3] {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    [
        unit[0] - yaw.sin() * pitch.cos() * distance,
        unit[1] - pitch.sin() * distance,
        unit[2] + yaw.cos() * pitch.cos() * distance,
    ]
}

pub(crate) fn advance_distance(world: World<'_>, mob: Entity<'_>, state: &Recruit) -> f64 {
    if crate::captain::mounted(world, mob, state) {
        25.
    } else if crate::siege::mounted(world, mob, state) {
        20.
    } else {
        10.
    }
}

// CommandEvents.java:183-190: army movement orders clear the current target.
pub(crate) fn clear_movement_target(world: World<'_>, mob: Entity<'_>) {
    if let Some(ai) = MOB_AI.get() {
        let _ = ai.set_target(world, mob, None);
        let _ = ai.clear_retaliation(mob);
    }
}

fn order_group(world: World<'_>, leader: Entity<'_>, state: &Recruit, command: Order) -> usize {
    let (Some(owner), Some(group), Some(entities)) = (state.owner, state.group, ENTITIES.get())
    else {
        return 0;
    };
    let Some(position) = leader.view().map(|view| view.position) else {
        return 0;
    };
    let min = position.map(|n| n - 48.);
    let max = position.map(|n| n + 48.);
    let selection = crate::groups::resolve_id(world, owner, group);
    let mut changed = 0;
    for entity_id in entities.entities_matching(
        world,
        min,
        max,
        -1,
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    ) {
        let updated = entities
            .with_entity(world, entity_id, |entity| {
                let Some(mut other) = read_state(entity) else {
                    return false;
                };
                if other.owner != Some(owner)
                    || !selection.matches(&other, owner)
                    || other.army_leader.is_some()
                    || crate::special::delivering(&other)
                {
                    return false;
                }
                let Some(location) = entity.view().map(|view| view.position) else {
                    return false;
                };
                apply_movement(&mut other, command, location, position);
                other.move_target = None;
                if !write_state(entity, &other) {
                    return false;
                }
                clear_movement_target(world, entity);
                true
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
    let Some((expected, mut state)) = read_state_image(mob) else {
        return UseResult::Fail;
    };
    let Some(uuid) = mobs.uuid(player) else {
        return UseResult::Fail;
    };
    let held = held_id(&ctx.stack);
    if let Some(result) = crate::special::answer(ctx, &expected, player, &state, uuid) {
        return result;
    }
    if state.owner.is_none() {
        if state.class == Class::Noble {
            return crate::noble::interact(ctx, mob, player, state, held.as_deref());
        }
        let cost = u32::from(state.cost);
        let currency = hire_currency();
        if !ctx.creative && cost != 0 && held.as_deref() != Some(currency) {
            show_hire_screen(player, state.class, cost, false);
            return UseResult::Success;
        }
        let home = mob.view().map_or(state.anchor, |view| view.position);
        if !state.hire(uuid, home) {
            return UseResult::Fail;
        }
        state.group = Some(uuid);
        if !mobs.make_persistent(mob) {
            return UseResult::Fail;
        }
        let Some(recruit_uuid) = mobs.uuid(mob) else {
            return UseResult::Fail;
        };
        let hired = crate::unit_counts::commit_hire(ctx.world, recruit_uuid, uuid, |archive| {
            commit_hand_inner(ctx, &expected, &state, cost, None, archive, true)
        });
        if !hired {
            notify(
                Some(player),
                "Hire could not be committed or recruit limit reached",
            );
            return UseResult::Success;
        }
        let _ = sync_equipment_attributes(mob, &state);
        notify(
            Some(player),
            "Recruit hired. Click to follow; sneak-click for aggression",
        );
        mobs.tame_effect(ctx.world, mob, true);
        play_recruit_sound(ctx.world, mob, "minecraft:entity.villager.ambient", 1.0);
        return UseResult::Success;
    }
    if state.owner != Some(uuid) {
        notify(
            Some(player),
            "This soldier belongs to a different commander",
        );
        return UseResult::Success;
    }

    if crate::special::delivering(&state) {
        notify(
            Some(player),
            "Messenger is on a mission; use /recruits messenger <recruit> cancel",
        );
        return UseResult::Success;
    }

    // Prepay from the held configured currency. Do not erase custom item
    // components while converting the stack into a payroll balance.
    if crate::config::payment().enabled
        && ctx.sneaking
        && held.as_deref() == Some(hire_currency())
        && let Some(bytes) = ctx.stack.read()
        && let Ok(fields) = fastnbt::from_bytes::<Nbt>(&bytes)
        && fields.get("components").is_none_or(
            |value| matches!(value, Value::Compound(components) if components.is_empty()),
        )
    {
        let accepted = state.prepay(ctx.stack.count());
        if accepted == 0 {
            notify(Some(player), "Recruit wage balance is full");
            return UseResult::Success;
        }
        if !commit_hand(ctx, &expected, &state, accepted, None, None) {
            return UseResult::Fail;
        }
        notify(
            Some(player),
            &format!("Recruit wage balance: {}", state.payment_credit),
        );
        return UseResult::Success;
    }

    if state.class == Class::Messenger
        && ctx.sneaking
        && held.as_deref().is_some_and(|id| {
            id != "minecraft:bell" && id != "minecraft:goat_horn" && !id.ends_with("_banner")
        })
    {
        return crate::special::load_parcel(ctx, mob, player, state);
    }

    if ctx.sneaking
        && held
            .as_deref()
            .is_some_and(|id| crate::ammo::can_reserve(state.class, id))
    {
        let Some(stack) = ctx.stack.read() else {
            return UseResult::Fail;
        };
        let limit = STACKS
            .get()
            .and_then(|api| api.info(&stack))
            .map_or(0, |info| info.max_count);
        if !state.stock_remainder(stack, limit) {
            notify(Some(player), "Recruit ammunition reserve is full");
            return UseResult::Success;
        }
        return if commit_hand(ctx, &expected, &state, ctx.stack.count(), None, None) {
            notify(Some(player), "Stored ammunition");
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }

    // Ordinary plain-arrow handoff retains the legacy count reserve.
    if crate::config::require_arrows()
        && matches!(
            state.class,
            Class::Bowman | Class::Crossbowman | Class::Nomad | Class::Scout | Class::Messenger
        )
        && held.as_deref() == Some("minecraft:arrow")
        && let Some(bytes) = ctx.stack.read()
        && let Ok(fields) = fastnbt::from_bytes::<Nbt>(&bytes)
        && fields.get("components").is_none_or(
            |value| matches!(value, Value::Compound(components) if components.is_empty()),
        )
    {
        let accepted = state.add_arrows(ctx.stack.count());
        if accepted == 0 {
            notify(Some(player), "Recruit arrow reserve is full");
            return UseResult::Success;
        }
        if !commit_hand(ctx, &expected, &state, accepted, None, None) {
            return UseResult::Fail;
        }
        notify(
            Some(player),
            &format!("Recruit has {} arrows", state.arrows),
        );
        return UseResult::Success;
    }

    if let Some(bytes) = ctx.stack.read()
        && let Some(id) = item_id(&bytes)
        && recruit_equipment_slot(state.class, &id, &bytes).is_some()
    {
        return equip(ctx, mob, player, &expected, state);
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
            state.color = color;
            state.group = Some(set_group(uuid, color));
            if !write_state(mob, &state) {
                return UseResult::Fail;
            }
            notify(
                Some(player),
                &format!("Unit assigned to banner group {color}"),
            );
            return UseResult::Success;
        }
        // AbstractRecruitEntity.java:2292–2298 and RecruitsServerConfig.java:180–186.
        if !crate::config::food_blacklisted(id)
            && let Some(food) = ctx
                .stack
                .read()
                .and_then(|bytes| stacks::require_inspection().ok()?.food(&bytes))
            && food.nutrition >= 0
            && food.saturation.is_finite()
            && food.saturation >= 0.0
        {
            if ctx.sneaking {
                let Some(item) = ctx
                    .stack
                    .read()
                    .and_then(|bytes| single_item_stack(&bytes, ctx.stack.count()))
                else {
                    return UseResult::Fail;
                };
                let accepted = state.stock_food(item, ctx.stack.count());
                if accepted == 0 {
                    notify(Some(player), "Recruit food reserve is full");
                    return UseResult::Success;
                }
                if !commit_hand(ctx, &expected, &state, accepted, None, None) {
                    return UseResult::Fail;
                }
                notify(
                    Some(player),
                    &format!("Stored {accepted} food in recruit reserve"),
                );
                return UseResult::Success;
            }
            let (Some((health, maximum)), Some(ai)) = (mobs.health(mob), MOB_AI.get()) else {
                return UseResult::Fail;
            };
            if !state.needs_to_eat(health, maximum, ai.target(mob).is_some()) {
                notify(Some(player), "Soldier does not need to eat right now");
                return UseResult::Success;
            }
            // The immediate feed fallback must not silently destroy the
            // container. Refuse before the debit if the remainder cannot fit.
            if !ctx.creative {
                let Some(remainder) = ctx.stack.read().and_then(|item| food_remainder(&item))
                else {
                    return UseResult::Fail;
                };
                if let Some((item, limit)) = remainder
                    && !state.stock_remainder(item, limit)
                {
                    notify(Some(player), "Recruit has no room for the food container");
                    return UseResult::Success;
                }
            }
            state.eat(food.nutrition, food.saturation);
            if !commit_hand(ctx, &expected, &state, 1, None, None) {
                return UseResult::Fail;
            }
            crate::ai::apply_morale_effects(mob, &state);
            let _ = mobs.heal(mob, food.saturation);
            notify(Some(player), "Soldier fed and healed");
            return UseResult::Success;
        }
        if !crate::config::payment().enabled && id == "minecraft:emerald" {
            state.upkeep_ticks = 0;
            state.adjust_morale(80);
            if !commit_hand(ctx, &expected, &state, 1, None, None) {
                return UseResult::Fail;
            }
            crate::ai::apply_morale_effects(mob, &state);
            notify(Some(player), "Upkeep paid; morale restored");
            return UseResult::Success;
        }
        if id == "minecraft:bell" && ctx.sneaking {
            if disband(ctx.world, mob, &state) {
                let message = if state.original_villager.is_some() {
                    "Unit dismissed; original villager restored"
                } else {
                    "Unit dismissed; available for hire"
                };
                notify(Some(player), message);
                return UseResult::Success;
            }
            notify(Some(player), "Cannot dismiss safely at this location");
            return UseResult::Fail;
        }
        if id == "minecraft:compass" {
            if state.army_leader.is_some() {
                notify(
                    Some(player),
                    "Release the recruit from its patrol army before issuing movement orders",
                );
                return UseResult::Success;
            }
            state.route = None;
            state.clear_formation();
            state.target_order = None;
            state.order = Order::Return;
            state.move_target = None;
            if !write_state(mob, &state) {
                return UseResult::Fail;
            }
            notify(Some(player), "Unit returning to its saved position");
            return UseResult::Success;
        }
        if id == "minecraft:map"
            && let Some(at) = player.view().map(|view| view.position)
        {
            if state.army_leader.is_some() {
                notify(
                    Some(player),
                    "Release the recruit from its patrol army before issuing movement orders",
                );
                return UseResult::Success;
            }
            state.route = None;
            state.clear_formation();
            state.target_order = None;
            state.anchor = at;
            state.order = Order::HoldHere;
            state.move_target = None;
            if !write_state(mob, &state) {
                return UseResult::Fail;
            }
            notify(Some(player), "Unit holding the new position");
            return UseResult::Success;
        }
    }
    if state.army_leader.is_some() {
        notify(Some(player), "Recruit follows its assigned patrol leader");
        return UseResult::Success;
    }
    if ctx.sneaking {
        let clear_target = state.set_aggression(state.aggression.cycle());
        if !write_state(mob, &state) {
            return UseResult::Fail;
        }
        if clear_target {
            clear_movement_target(ctx.world, mob);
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

// AbstractInventoryEntity.java:253-265: inventory drops respect RULE_DOENTITYDROPS.
fn death_inventory_drops_enabled(entity_drops: Option<bool>) -> bool {
    entity_drops == Some(true)
}

fn corpse_accepts<T>(provider: Option<T>, offer: impl FnOnce(T) -> bool) -> bool {
    provider.is_some_and(offer)
}

fn death_inventory(state: &Recruit) -> Vec<(i32, Vec<u8>)> {
    let mut drops = Vec::new();
    for (slot, stack) in [0, 40, 36, 37, 38, 39].into_iter().zip(&state.equipment) {
        if let Some(stack) = stack {
            drops.push((slot, stack.clone()));
        }
    }
    for (slot, stack) in (1..=35).zip(
        state
            .arrow_stack()
            .iter()
            .chain(&state.food_reserve)
            .chain(&state.spare_equipment),
    ) {
        drops.push((slot, stack.clone()));
    }
    if let Some(fields) = state
        .original_villager
        .as_deref()
        .and_then(|origin| fastnbt::from_bytes::<Nbt>(origin).ok())
    {
        let mut append = |entry: &Value| {
            let Value::Compound(fields) = entry else {
                return;
            };
            let mut copy = fields.clone();
            copy.remove("Slot");
            if let Ok(stack) = fastnbt::to_bytes(&copy)
                && item_id(&stack).is_some_and(|id| id != "minecraft:air" && id != "air")
                && crate::model::stack_count(&stack).is_some()
            {
                drops.push((-1, stack));
            }
        };
        if let Some(Value::List(items)) = fields.get("Inventory") {
            items.iter().for_each(&mut append);
        }
        // Current carrier snapshots use a named equipment compound, whereas
        // historical snapshots use the armor/hand lists. Prefer the current
        // representation when both are present to avoid duplicating items.
        if let Some(Value::Compound(equipment)) = fields.get("equipment") {
            for item in equipment.values() {
                append(item);
            }
        } else {
            for key in ["ArmorItems", "HandItems"] {
                if let Some(Value::List(items)) = fields.get(key) {
                    items.iter().for_each(&mut append);
                }
            }
        }
    }
    drops
}

/// Recover material inventories of a conscripted vanilla villager if the
/// recruit dies. The former villager is not restored alive after NPC death.
pub fn died(world: World<'_>, mob: Entity<'_>) {
    crate::unit_counts::forget(world, mob);
    crate::groups::forget(world, mob);
    crate::factions::remove_recruit_holder(world, mob);
    crate::chunk_loading::release(mob);
    if mob.vehicle().is_some() {
        if let Some(ai) = crate::MOB_AI.get() {
            ai.stop(mob);
        }
        let _ = mob.stop_riding();
    }
    ai::clear(mob.id());
    let state = read_state(mob).map(|mut state| {
        crate::shield::death_inventory(mob, &mut state);
        state
    });
    let Some(state) = state else {
        return;
    };
    let drops = death_inventory(&state);
    if crate::config::corpse_compat()
        && corpse_accepts(moddedmc_api::services::corpse::require().ok(), |provider| {
            provider.offer(world, mob, &drops)
        })
    {
        return;
    }
    if !death_inventory_drops_enabled(
        crate::MOBS
            .get()
            .and_then(|mobs| mobs.boolean_gamerule(world, "minecraft:entity_drops")),
    ) {
        return;
    }
    let (Some(stacks), Some(view)) = (STACKS.get(), mob.view()) else {
        return;
    };
    for (_, item) in drops {
        if stacks
            .spawn(world, view.position, [0., 0.18, 0.], &item)
            .is_none()
        {
            moddedmc_api::error("recruits: equipped item failed to drop on death");
        }
    }
}

// FormationUtils.java:37-554 (Recruits 1.15.2).
#[derive(Clone, Copy)]
enum Formation {
    Line,
    Square,
    Triangle,
    HollowCircle,
    HollowSquare,
    V,
    Circle,
    Movement,
}

impl Formation {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "line" => Self::Line,
            "square" => Self::Square,
            "triangle" | "wedge" => Self::Triangle,
            "hollow-circle" => Self::HollowCircle,
            "hollow-square" => Self::HollowSquare,
            "v" => Self::V,
            "circle" => Self::Circle,
            "column" => Self::Movement,
            _ => return None,
        })
    }

    fn slots(self, center: [f64; 3], yaw: f32, count: usize, tight: bool) -> Vec<[f64; 3]> {
        if count == 0 {
            return Vec::new();
        }
        let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
        // CommandEvents.java:207-234 passes half spacing to every layout.
        let spacing_multiplier = if tight { 0.5 } else { 1.0 };
        let point = |forward: f64, left: f64| {
            let forward_offset = forward * spacing_multiplier;
            let left_offset = left * spacing_multiplier;
            [
                center[0] - sin * forward_offset - cos * left_offset,
                center[1],
                center[2] + cos * forward_offset - sin * left_offset,
            ]
        };
        let mut slots = Vec::with_capacity(count);
        match self {
            Self::Line | Self::Movement => {
                let (width, spacing) = match self {
                    Self::Movement => (3, 2.0),
                    _ => (
                        if count <= 20 {
                            count
                        } else {
                            count.div_ceil(2)
                        },
                        1.75,
                    ),
                };
                for i in 0..count {
                    let row = i / width;
                    let row_size = width.min(count - row * width);
                    slots.push(point(
                        -(row as f64) * spacing * 1.75,
                        ((i % width) as f64 - (row_size - 1) as f64 / 2.0) * spacing,
                    ));
                }
            }
            Self::Square => {
                let side = (count as f64).sqrt().ceil() as usize;
                for i in 0..count {
                    slots.push(point(
                        -((i / side) as f64) * 2.5,
                        ((i % side) as f64 - side as f64 / 2.0) * 2.5,
                    ));
                }
            }
            Self::Triangle => {
                let mut row = 1;
                while slots.len() < count {
                    for i in 0..row.min(count - slots.len()) {
                        slots.push(point(
                            -((row - 1) as f64) * 3.75,
                            (i as f64 - (row - 1) as f64 / 2.0) * 2.5,
                        ));
                    }
                    row += 1;
                }
            }
            Self::HollowCircle | Self::Circle => {
                let inner = count.min(5);
                let middle = (count - inner).min(10);
                let rings = match self {
                    Self::HollowCircle => [count, 0, 0],
                    _ => [inner, middle, count - inner - middle],
                };
                for size in rings {
                    let radius = 2.5 * spacing_multiplier * size as f64 / std::f64::consts::TAU;
                    for i in 0..size {
                        let angle = std::f64::consts::TAU * i as f64 / size as f64;
                        slots.push([
                            center[0] + radius * angle.cos(),
                            center[1],
                            center[2] + radius * angle.sin(),
                        ]);
                    }
                }
            }
            Self::HollowSquare => {
                let side = count / 4;
                let offset = 2.5 * side as f64 / 2.0;
                for row in 0..2 {
                    let edge = offset + row as f64 * 2.5;
                    for i in 0..side {
                        let along = i as f64 * 2.5 - offset;
                        slots.extend([
                            point(-edge, along),
                            point(edge, along),
                            point(along, -edge),
                            point(along, edge),
                        ]);
                    }
                }
                slots.truncate(count);
            }
            Self::V => {
                for i in 0..count / 2 {
                    let offset = i as f64 * 2.5;
                    slots.extend([point(offset, offset), point(offset, -offset)]);
                }
                if !count.is_multiple_of(2) {
                    slots.push(center);
                }
            }
        }
        slots
    }

    fn block_aligned(self) -> bool {
        matches!(self, Self::Line | Self::Square | Self::Movement)
    }
}

fn formation_column_is_air(states: [u32; 3], air_states: [u32; 3]) -> bool {
    states.iter().all(|state| air_states.contains(state))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormationMode {
    Player,
    Follow,
    Hold,
    Face,
    Forward,
    Backward,
    Move,
}

fn valid_formation_point(point: [f64; 3]) -> bool {
    point
        .iter()
        .all(|coordinate| coordinate.is_finite() && coordinate.abs() < 30_000_000.0)
}

fn formation_height(world: World<'_>, air: [u32; 3], pos: Pos) -> Option<i32> {
    let column = [
        pos,
        Pos {
            y: pos.y + 1,
            ..pos
        },
        Pos {
            y: pos.y + 2,
            ..pos
        },
    ];
    let mut states = [0; 3];
    if !world.read(&column, &mut states) {
        return None;
    }
    if formation_column_is_air(states, air) {
        return Some(pos.y);
    }
    let y = world.surface_height(pos.x, pos.z, moddedmc_api::abi::heightmap::WORLD_SURFACE)?;
    (0..3)
        .all(|dy| {
            world
                .collision_shape(Pos { y: y + dy, ..pos })
                .is_some_and(|shape| shape.is_empty())
        })
        .then_some(y)
}

fn geometric_median(points: &[[f64; 3]]) -> [f64; 3] {
    let distance = |a: [f64; 3], b: [f64; 3]| {
        (0..3)
            .map(|axis| (a[axis] - b[axis]).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let mut position = std::array::from_fn(|axis| {
        points.iter().map(|point| point[axis]).sum::<f64>() / points.len() as f64
    });
    for _ in 0..100 {
        let mut sum = [0.; 3];
        let mut weights = 0.;
        for point in points {
            let distance = distance(position, *point);
            if distance < 0.0001 {
                continue;
            }
            let weight = 1. / distance;
            for axis in 0..3 {
                sum[axis] += point[axis] * weight;
            }
            weights += weight;
        }
        if weights == 0. {
            break;
        }
        let next = sum.map(|coordinate| coordinate / weights);
        if distance(position, next) < 0.0001 {
            break;
        }
        position = next;
    }
    position
}

// FormationUtils.java:89-105: prefer a remembered free index, otherwise
// assign the first free slot. V formation uses list order and does not
// change the remembered index (539-553).
fn take_formation_slot(remembered: Option<u16>, free: &mut [bool]) -> Option<usize> {
    let index = remembered
        .map(usize::from)
        .filter(|&index| free.get(index) == Some(&true))
        .or_else(|| free.iter().position(|&available| available))?;
    free[index] = false;
    Some(index)
}

fn formation_member(
    state: &Recruit,
    owner: [u8; 16],
    group: Option<&crate::groups::Selection>,
) -> bool {
    matches_army_selection(state, owner, group)
        && !crate::special::delivering(state)
        && state.army_leader.is_none()
}

pub(crate) fn set_formation_post(
    state: &mut Recruit,
    anchor: [f64; 3],
    follow: bool,
    index: Option<u16>,
    hold: bool,
) {
    if follow {
        state.clear_formation();
        state.route = None;
        state.move_target = None;
        state.order = Order::Follow;
        state.formation = Some([anchor[0], anchor[2]]);
        state.target_order = None;
    } else {
        set_hold_post(state, anchor);
        state.hold_formation = hold;
    }
    if index.is_some() {
        state.formation_index = index;
    }
}

pub(crate) fn formation_command(
    command: moddedmc_api::Command<'_>,
    name: &str,
    color: Option<&str>,
    tight: bool,
    mode: FormationMode,
) -> i32 {
    let (Some(player), Some(formation)) = (command.player, Formation::parse(name)) else {
        command.reply("Formation orders require an online player and a named layout");
        return 0;
    };
    let result = player
        .with_entity_context(|world, owner_entity| {
            let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
            let owner = mobs.uuid(owner_entity)?;
            let group = match color {
                Some(name) => {
                    let Some(selection) = crate::groups::resolve(world, owner, name) else {
                        command.reply("Unknown owned group or banner color");
                        return None;
                    };
                    Some(selection)
                }
                None => None,
            };
            let view = owner_entity.view()?;
            let follow = mode == FormationMode::Follow;
            let player_position = view.position;
            let (body_min, body_max) = owner_entity
                .body()
                .map_or((player_position, player_position), |body| {
                    (body.min, body.max)
                });
            let (min, max) = army_command_bounds(body_min, body_max);
            let content = moddedmc_api::content::require().ok()?;
            let air_states = [
                content.state("minecraft:air")?,
                content.state("minecraft:cave_air")?,
                content.state("minecraft:void_air")?,
            ];
            let mut members = Vec::new();
            let mut forward_distance = 10_f64;
            for id in entities.entities_matching(
                world,
                min,
                max,
                -1,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                if let Some((uuid, remembered, position, advance)) = entities
                    .with_entity(world, id, |mob| {
                        crate::groups::reconcile(world, mob);
                        let state = read_state(mob)?;
                        if mob.flags() & ENTITY_ALIVE == 0
                            || !formation_member(&state, owner, group.as_ref())
                        {
                            return None;
                        }
                        let position = mob.view()?.position;
                        if !valid_formation_point(position) {
                            return None;
                        }
                        Some((
                            mobs.uuid(mob)?,
                            state.formation_index,
                            position,
                            if matches!(mode, FormationMode::Forward | FormationMode::Backward) {
                                advance_distance(world, mob, &state)
                            } else {
                                10.
                            },
                        ))
                    })
                    .flatten()
                {
                    members.push((uuid, Some(id), remembered, Some(position)));
                    forward_distance = forward_distance.max(advance);
                }
            }
            if let Some(group) = &group {
                members.extend(
                    crate::groups::formation_members(world, owner, group)?
                        .into_iter()
                        .map(|(uuid, remembered)| (uuid, None, remembered, None)),
                );
            }
            // Use deterministic UUID order for the source's greedy free-slot
            // assignment; the remembered index survives changes to the roster.
            members.sort_unstable_by_key(|member| member.0);
            let count = members.len();
            if count == 0 {
                return Some((0, 0, 0));
            }
            let median = || {
                let positions: Vec<_> = members.iter().filter_map(|member| member.3).collect();
                if positions.is_empty() {
                    crate::groups::formation_center(world, owner).unwrap_or(player_position)
                } else {
                    geometric_median(&positions)
                }
            };
            let saved = || crate::groups::formation_center(world, owner).unwrap_or_else(median);
            let mut center = match mode {
                FormationMode::Follow => [0.; 3],
                FormationMode::Player => player_position,
                FormationMode::Hold => median(),
                FormationMode::Face => saved(),
                FormationMode::Forward => {
                    offset_along_look(saved(), view.yaw, view.pitch, forward_distance)
                }
                FormationMode::Backward => {
                    offset_along_look(saved(), view.yaw, view.pitch, -forward_distance)
                }
                FormationMode::Move => {
                    let [x, y, z] = player_position;
                    let eye = [x, y + owner_entity.eye_height()?, z];
                    let end = offset_along_look(eye, view.yaw, view.pitch, 200.);
                    world
                        .raycast(eye, end, Some(owner_entity.id()))?
                        .0
                        .map_or(end, |block| {
                            [
                                f64::from(block.x) + 0.5,
                                f64::from(block.y),
                                f64::from(block.z) + 0.5,
                            ]
                        })
                }
            };
            if !valid_formation_point(center) {
                return None;
            }
            if matches!(
                mode,
                FormationMode::Hold | FormationMode::Forward | FormationMode::Backward
            ) {
                center[1] = f64::from(formation_height(
                    world,
                    air_states,
                    Pos {
                        x: center[0] as i32,
                        y: center[1] as i32,
                        z: center[2] as i32,
                    },
                )?);
            }
            if !follow && !crate::groups::save_formation_center(world, owner, center) {
                return None;
            }
            let mut updated = 0;
            let mut deferred = Vec::new();
            let slots = formation.slots(center, if follow { 0. } else { view.yaw }, count, tight);
            let remembers = !matches!(formation, Formation::V);
            let mut free = vec![true; slots.len()];
            for (uuid, id, remembered, _) in members {
                let Some(index) = take_formation_slot(remembered.filter(|_| remembers), &mut free)
                else {
                    break;
                };
                let slot = slots[index];
                if !valid_formation_point(slot) {
                    continue;
                }
                let anchor = if follow {
                    slot
                } else {
                    // FormationUtils.java:681-694 checks three air blocks, then surface height.
                    let pos = Pos {
                        x: slot[0] as i32,
                        y: slot[1] as i32,
                        z: slot[2] as i32,
                    };
                    let Some(y) = formation_height(world, air_states, pos) else {
                        continue;
                    };
                    if formation.block_aligned() {
                        [f64::from(pos.x), f64::from(y), f64::from(pos.z)]
                    } else {
                        [slot[0], f64::from(y), slot[2]]
                    }
                };
                let order = crate::groups::ArmyOrder::Formation {
                    anchor,
                    follow,
                    index: remembers.then(|| u16::try_from(index).ok()).flatten(),
                    face: (mode == FormationMode::Face).then_some(view.yaw),
                    hold: mode == FormationMode::Hold,
                };
                let Some(id) = id else {
                    deferred.push((uuid, order));
                    continue;
                };
                if entities
                    .with_entity(world, id, |mob| {
                        let Some(mut state) = read_state(mob) else {
                            return false;
                        };
                        if mob.flags() & ENTITY_ALIVE == 0
                            || mobs.uuid(mob) != Some(uuid)
                            || !formation_member(&state, owner, group.as_ref())
                        {
                            return false;
                        }
                        order.apply(world, mob, &mut state)
                    })
                    .unwrap_or(false)
                {
                    updated += 1;
                }
            }
            let queued = match group.as_ref() {
                Some(group) => crate::groups::queue_formation(world, owner, group, &deferred)?,
                None => 0,
            };
            Some((updated, queued, count))
        })
        .flatten();
    let Some((updated, queued, count)) = result else {
        command.reply("Cannot resolve your player UUID or current dimension");
        return 0;
    };
    if color.is_some() {
        command.reply(&format!(
            "Formation {name}: updated {updated}, queued {queued} for unloaded recruits ({count} selected)"
        ));
    } else {
        command.reply(&format!(
            "Formation {name}: updated {updated}/{count} of your loaded recruits"
        ));
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn death_inventory_drops_require_enabled_entity_drops() {
        assert!(death_inventory_drops_enabled(Some(true)));
        assert!(!death_inventory_drops_enabled(Some(false)));
        assert!(!death_inventory_drops_enabled(None));
    }

    #[test]
    fn corpse_provider_accepts() {
        assert!(corpse_accepts(Some(true), |accepted| accepted));
    }

    #[test]
    fn corpse_provider_declines() {
        assert!(!corpse_accepts(Some(false), |accepted| accepted));
    }

    #[test]
    fn corpse_provider_missing() {
        assert!(!corpse_accepts(None::<bool>, |_| panic!(
            "missing provider called"
        )));
    }

    #[test]
    fn corpse_inventory_preserves_equipment_and_valid_original_overflow() {
        let mut state = Recruit::new(Class::Recruit, [0.; 3]);
        state.equipment = [
            Some(item("minecraft:iron_sword", 1)),
            Some(item("minecraft:shield", 1)),
            Some(item("minecraft:iron_boots", 1)),
            None,
            None,
            None,
        ];
        state.add_arrows(4);
        state.food_reserve = vec![item("minecraft:bread", 2)];
        let entry = |id, count| Value::Compound(fastnbt::from_bytes(&item(id, count)).unwrap());
        state.original_villager = Some(
            fastnbt::to_bytes(&Nbt::from([
                (
                    "Inventory".into(),
                    Value::List(vec![
                        entry("minecraft:carrot", 7),
                        entry("minecraft:air", 1),
                        entry("minecraft:bread", 0),
                        Value::Compound(Nbt::new()),
                    ]),
                ),
                (
                    "equipment".into(),
                    Value::Compound(Nbt::from([(
                        "head".into(),
                        entry("minecraft:golden_helmet", 1),
                    )])),
                ),
                (
                    "ArmorItems".into(),
                    Value::List(vec![entry("minecraft:golden_helmet", 1)]),
                ),
            ]))
            .unwrap(),
        );
        let drops = death_inventory(&state);
        let items = drops
            .iter()
            .map(|(slot, raw)| {
                (
                    *slot,
                    item_id(raw).unwrap(),
                    crate::model::stack_count(raw).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            items,
            [
                (0, "minecraft:iron_sword".into(), 1),
                (40, "minecraft:shield".into(), 1),
                (36, "minecraft:iron_boots".into(), 1),
                (1, "minecraft:arrow".into(), 4),
                (2, "minecraft:bread".into(), 2),
                (-1, "minecraft:carrot".into(), 7),
                (-1, "minecraft:golden_helmet".into(), 1),
            ]
        );
    }

    #[test]
    fn formation_columns_require_actual_air_before_surface_fallback() {
        let air = [0, 10, 20];
        assert!(formation_column_is_air([0, 10, 20], air));
        for column in [[30, 0, 0], [0, 30, 0], [0, 0, 30]] {
            assert!(!formation_column_is_air(column, air));
        }
    }

    #[test]
    fn formation_median_keeps_coincident_units_and_resists_an_outlier() {
        let post = [12., 65., -4.];
        assert_eq!(geometric_median(&[post]), post);
        assert_eq!(geometric_median(&[post, post]), post);
        let median = geometric_median(&[post, post, [42., 65., -4.]]);
        assert!((median[0] - post[0]).abs() < 0.001);
    }

    #[test]
    fn formation_assignment_reuses_free_indices_and_repairs_collisions() {
        let mut free = [true; 4];
        assert_eq!(take_formation_slot(Some(2), &mut free), Some(2));
        assert_eq!(take_formation_slot(Some(2), &mut free), Some(0));
        assert_eq!(take_formation_slot(Some(9), &mut free), Some(1));
        assert_eq!(take_formation_slot(None, &mut free), Some(3));
        assert_eq!(take_formation_slot(None, &mut free), None);
        let mut smaller = [true; 2];
        assert_eq!(take_formation_slot(Some(1), &mut smaller), Some(1));
        assert_eq!(take_formation_slot(Some(3), &mut smaller), Some(0));
    }

    #[test]
    fn named_formations_match_release_slot_geometry() {
        let center = [10.0, 64.0, 20.0];
        let check = |actual: [f64; 3], expected: [f64; 3]| {
            for (a, e) in actual.into_iter().zip(expected) {
                assert!((a - e).abs() < 1e-9, "{actual:?} != {expected:?}");
            }
        };
        let line = Formation::Line.slots(center, 0.0, 3, false);
        check(line[0], [11.75, 64.0, 20.0]);
        check(line[2], [8.25, 64.0, 20.0]);
        let column = Formation::Movement.slots(center, 90.0, 4, false);
        check(column[3], [13.5, 64.0, 20.0]);
        let square = Formation::Square.slots(center, 0.0, 4, false);
        check(square[0], [12.5, 64.0, 20.0]);
        check(square[3], [10.0, 64.0, 17.5]);
        let wedge = Formation::Triangle.slots(center, 0.0, 4, false);
        check(wedge[0], center);
        check(wedge[1], [11.25, 64.0, 16.25]);
        check(wedge[3], [12.5, 64.0, 12.5]);
        let circle = Formation::HollowCircle.slots(center, 0.0, 4, false);
        check(circle[0], [10.0 + 10.0 / std::f64::consts::TAU, 64.0, 20.0]);
        let rings = Formation::Circle.slots(center, 0.0, 16, false);
        assert_eq!(rings.len(), 16);
        check(rings[5], [10.0 + 25.0 / std::f64::consts::TAU, 64.0, 20.0]);
        let hollow = Formation::HollowSquare.slots(center, 0.0, 8, false);
        check(hollow[0], [12.5, 64.0, 17.5]);
        assert_eq!(hollow.len(), 8);
        let v = Formation::V.slots(center, 0.0, 5, false);
        check(v[2], [7.5, 64.0, 22.5]);
        check(v[4], center);
        assert!(Formation::Line.slots(center, 0.0, 0, false).is_empty());
    }

    #[test]
    fn tight_formations_halve_offsets_from_the_command_center() {
        let center = [10.0, 64.0, -20.0];
        for layout in [
            Formation::Line,
            Formation::Square,
            Formation::Triangle,
            Formation::HollowCircle,
            Formation::HollowSquare,
            Formation::V,
            Formation::Circle,
            Formation::Movement,
        ] {
            let normal = layout.slots(center, 37.0, 24, false);
            let tight = layout.slots(center, 37.0, 24, true);
            assert_eq!(normal.len(), tight.len());
            assert!(!tight.is_empty());
            for (normal_slot, tight_slot) in normal.into_iter().zip(tight) {
                for axis in 0..3 {
                    let expected = center[axis] + (normal_slot[axis] - center[axis]) * 0.5;
                    assert!((tight_slot[axis] - expected).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn move_pick_selects_fluid_before_collider_but_not_behind_it() {
        let from = [0.5, 2.5, -0.5];
        let to = [-5.5, 2.5, -0.5];
        let cell = |x| Pos { x, y: 2, z: -1 };
        let solid = Some(cell(-4));
        // A fluid shape missed by the ray is skipped; the first intersected
        // shape wins even if no collider is present.
        assert_eq!(
            move_pick(from, to, solid, |p| p == cell(-2)),
            Some(cell(-2))
        );
        assert_eq!(move_pick(from, to, None, |p| p == cell(-2)), Some(cell(-2)));
        assert_eq!(move_pick(from, to, solid, |p| p == cell(-5)), solid);
        assert_eq!(move_pick(from, to, None, |_| false), None);
    }

    #[test]
    fn wear_preserves_stack_on_failure_and_removes_only_broken_items() {
        let original = vec![1, 2, 3];
        let mut slot = Some(original.clone());
        assert_eq!(wear_slot(&mut slot, |_| None), None);
        assert_eq!(slot, Some(original.clone()));
        assert_eq!(wear_slot(&mut slot, |_| Some(vec![0; 513])), None);
        assert_eq!(slot, Some(original.clone()));
        assert_eq!(
            wear_slot(&mut slot, |bytes| Some(bytes.to_vec())),
            Some(false)
        );
        assert_eq!(wear_slot(&mut slot, |_| Some(vec![4, 5])), Some(true));
        assert_eq!(slot, Some(vec![4, 5]));
        assert_eq!(wear_slot(&mut slot, |_| Some(Vec::new())), Some(true));
        assert_eq!(slot, None);
        assert_eq!(wear_slot(&mut slot, |_| panic!("empty slot")), Some(false));
    }

    #[test]
    fn food_remainder_preserves_template_components_and_default_count() {
        let component = fastnbt::to_bytes(&Nbt::from([(
            "value".into(),
            Value::Compound(Nbt::from([
                ("id".into(), Value::String("minecraft:bowl".into())),
                (
                    "components".into(),
                    Value::Compound(Nbt::from([(
                        "minecraft:custom_name".into(),
                        Value::String("Dinner".into()),
                    )])),
                ),
            ])),
        )]))
        .unwrap();
        let result = decode_food_remainder(&component).unwrap();
        assert_eq!(item_id(&result).as_deref(), Some("minecraft:bowl"));
        assert_eq!(crate::model::stack_count(&result), Some(1));
        let fields: Nbt = fastnbt::from_bytes(&result).unwrap();
        assert!(fields.contains_key("components"));
        assert!(decode_food_remainder(&[0, 1]).is_none());
    }

    #[test]
    fn food_remainder_never_loses_food_when_reserve_is_full() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        recruit.food_reserve.push(item("minecraft:honey_bottle", 2));
        for _ in 0..8 {
            assert!(recruit.stock_equipment(item("minecraft:stone", 1)));
        }
        let before = recruit.clone();
        let bottle = item("minecraft:glass_bottle", 1);
        assert_eq!(
            consume_reserved(&mut recruit, 0, Some((bottle.clone(), 64))),
            None
        );
        assert_eq!(recruit, before);
        recruit.food_reserve[0] = item("minecraft:honey_bottle", 1);
        assert_eq!(
            consume_reserved(&mut recruit, 0, Some((bottle.clone(), 64))),
            Some(())
        );
        assert!(recruit.food_reserve.is_empty());
        assert_eq!(recruit.spare_equipment.last(), Some(&bottle));
        recruit.spare_equipment.remove(0);
        recruit.food_reserve.push(item("minecraft:honey_bottle", 2));
        assert_eq!(
            consume_reserved(&mut recruit, 0, Some((bottle, 64))),
            Some(())
        );
        assert_eq!(crate::model::stack_count(&recruit.food_reserve[0]), Some(1));
        assert_eq!(
            crate::model::stack_count(recruit.spare_equipment.last().unwrap()),
            Some(2)
        );
        assert_eq!(Recruit::decode(&recruit.encode()), Some(recruit));
    }

    #[test]
    fn spare_equipment_survives_reload_and_is_only_consumed_on_matching_break() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        let sword = item("minecraft:iron_sword", 1);
        let weaker = item("minecraft:wooden_sword", 1);
        let boots = item("minecraft:iron_boots", 1);
        assert!(unit.stock_equipment(boots.clone()));
        assert!(unit.stock_equipment(weaker.clone()));
        assert!(unit.stock_equipment(sword.clone()));
        assert_eq!(unit.stock_food(item("minecraft:bread", 1), 9), 6);
        assert!(!unit.stock_equipment(sword.clone()));
        let mut unit = Recruit::decode(&unit.encode()).unwrap();
        assert_eq!(wear_and_reequip(&mut unit, 0, |_| None), None);
        assert_eq!(
            unit.spare_equipment,
            [boots.clone(), weaker.clone(), sword.clone()]
        );
        assert_eq!(
            wear_and_reequip(&mut unit, 0, |_| Some(Vec::new())),
            Some((true, true))
        );
        assert_eq!(unit.equipment[0], Some(sword));
        assert_eq!(unit.spare_equipment, [boots.clone(), weaker.clone()]);
        assert!(reequip_spare(&mut unit, 2));
        assert_eq!(unit.equipment[2], Some(boots));
        assert_eq!(unit.spare_equipment, [weaker]);
        assert_eq!(Recruit::decode(&unit.encode()), Some(unit));
    }
    use crate::model::CLASSES;

    fn item(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&Nbt::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ]))
        .unwrap()
    }

    #[test]
    fn army_hold_orders_distinguish_unit_and_owner_posts() {
        // CommandEvents.java:61-67, 115-127: movement states 2 and 4.
        let mut recruit = Recruit::new(Class::Recruit, [0.0; 3]);
        let unit = [10.0, 64.0, 12.0];
        let owner = [20.0, 65.0, 22.0];
        apply_movement(&mut recruit, Order::Hold, unit, owner);
        assert_eq!((recruit.order, recruit.anchor), (Order::Hold, unit));
        apply_movement(&mut recruit, Order::HoldHere, unit, owner);
        assert_eq!((recruit.order, recruit.anchor), (Order::HoldHere, owner));
        apply_movement(&mut recruit, Order::Follow, unit, owner);
        apply_movement(&mut recruit, Order::Return, unit, owner);
        assert_eq!((recruit.order, recruit.anchor), (Order::Return, owner));
    }

    #[test]
    fn repeated_army_hold_orders_preserve_the_saved_post() {
        let mut recruit = Recruit::new(Class::Recruit, [0.0; 3]);
        let unit = [10.0, 64.0, 12.0];
        let owner = [20.0, 65.0, 22.0];
        let displaced = [30.0, 64.0, 32.0];
        let moved_owner = [40.0, 65.0, 42.0];
        apply_movement(&mut recruit, Order::Follow, unit, owner);
        apply_movement(&mut recruit, Order::Hold, unit, owner);
        apply_movement(&mut recruit, Order::Hold, displaced, moved_owner);
        assert_eq!((recruit.order, recruit.anchor), (Order::Hold, unit));
        apply_movement(&mut recruit, Order::HoldHere, displaced, owner);
        apply_movement(&mut recruit, Order::HoldHere, displaced, moved_owner);
        assert_eq!(
            (recruit.order, recruit.anchor),
            (Order::HoldHere, moved_owner)
        );
        apply_movement(&mut recruit, Order::Hold, displaced, moved_owner);
        assert_eq!((recruit.order, recruit.anchor), (Order::Hold, displaced));
    }

    #[test]
    fn repeated_wander_preserves_active_move_but_follow_cancels_it() {
        let mut recruit = Recruit::new(Class::Recruit, [0.0; 3]);
        let destination = [20, 64, 30];
        recruit.move_to(destination);

        apply_movement(&mut recruit, Order::Wander, [0.0; 3], [0.0; 3]);
        assert_eq!(recruit.order, Order::Wander);
        assert_eq!(recruit.move_target, Some(destination));

        apply_movement(&mut recruit, Order::Follow, [0.0; 3], [0.0; 3]);
        assert_eq!(recruit.order, Order::Follow);
        assert_eq!(recruit.move_target, None);
    }

    #[test]
    fn explicit_hold_posts_cancel_active_move_destinations() {
        let mut recruit = Recruit::new(Class::Recruit, [0.0; 3]);
        recruit.move_to([20, 64, 30]);
        assert!(recruit.move_target.is_some());
        recruit.upkeep = Some(crate::upkeep::Upkeep {
            position: Pos { x: 1, y: 64, z: 1 },
            dimension: "minecraft:overworld".to_owned(),
            cooldown: 0,
            forced: true,
            entity: None,
        });

        let post = [4.5, 64.0, 8.5];
        set_hold_post(&mut recruit, post);

        assert_eq!(recruit.order, Order::HoldHere);
        recruit.hunger = 50;
        for _ in 0..30 {
            recruit.needs_interval();
        }
        assert_eq!(recruit.hunger, 49);
        assert!(recruit.move_target.is_none());
        let upkeep = recruit.upkeep.as_ref().unwrap();
        assert!(!upkeep.forced);
        assert!(upkeep.cooldown > 0);
        for (actual, expected) in recruit.anchor.iter().zip(post) {
            assert!((actual - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn army_advance_uses_individual_posts_and_falls_back_to_surface() {
        // CommandEvents.java:147-175,201-205; FormationUtils.java:681-694.
        let unit = [4.5, 64.0, 8.5];
        let forward = advance_post(unit, 0.0, 0.0, 10.0, |_| true, |_| true, |_, _| None);
        assert_eq!(forward, Some([4.5, 64.0, 18.5]));
        let backward = advance_post(unit, 0.0, 0.0, -10.0, |_| true, |_| true, |_, _| None);
        assert_eq!(backward, Some([4.5, 64.0, -1.5]));
        let raised = advance_post(
            unit,
            90.0,
            0.0,
            10.0,
            |_| false,
            |pos| pos.y >= 70,
            |x, z| {
                assert_eq!((x, z), (-5, 8));
                Some(70)
            },
        )
        .unwrap();
        assert!((raised[0] + 5.5).abs() < 1e-9);
        assert_eq!(raised[1], 70.0);
        assert!((raised[2] - 8.5).abs() < 1e-9);
        assert!(advance_post(unit, 0.0, 0.0, 10.0, |_| false, |_| true, |_, _| None).is_none());
        assert!(
            advance_post(unit, 0.0, 0.0, 10.0, |_| false, |_| false, |_, _| Some(70)).is_none()
        );
    }

    #[test]
    fn army_command_search_inflates_the_entire_player_box() {
        let (min, max) = army_command_bounds([9.7, 64.0, -5.3], [10.3, 65.8, -4.7]);
        for (actual, expected) in min.into_iter().zip([-90.3, -36.0, -105.3]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        for (actual, expected) in max.into_iter().zip([110.3, 165.8, 95.3]) {
            assert!((actual - expected).abs() < 1e-9);
        }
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
    fn noble_hire_joins_selected_group_and_trains_companions() {
        let owner = [7; 16];
        let mut scout = Recruit::new(Class::Scout, [0.; 3]);
        assert!(scout.hire(owner, [0.; 3]));
        let level = scout.level;
        prepare_noble_hire(&mut scout, owner, NobleGroup(Some(14)));
        assert_eq!(scout.group, Some(set_group(owner, 14)));
        assert_eq!(scout.color, 14);
        assert_eq!(scout.order, Order::Follow);
        assert_eq!(scout.level, level + 4);
    }

    #[test]
    fn clearing_banner_group_preserves_owner_and_order_across_reload() {
        let owner = [7; 16];
        let mut recruit = Recruit::new(Class::Recruit, [1.0, 2.0, 3.0]);
        assert!(recruit.hire(owner, [1.0, 2.0, 3.0]));
        recruit.group = Some(set_group(owner, 14));
        recruit.color = 14;
        recruit.move_to([4, 5, 6]);
        let order = recruit.order;
        clear_banner_group(&mut recruit);
        let restored = Recruit::decode(&recruit.encode()).expect("valid ungrouped recruit");
        assert_eq!(restored.owner, Some(owner));
        assert_eq!(restored.group, None);
        assert_eq!(restored.color, 0);
        assert_eq!(restored.order, order);
        assert_eq!(restored.move_target, Some([4, 5, 6]));
    }

    #[test]
    fn bulk_group_assignment_replaces_old_group_and_preserves_orders() {
        let owner = [7; 16];
        let mut recruit = Recruit::new(Class::Recruit, [1.0, 2.0, 3.0]);
        assert!(!assign_banner_group(&mut recruit, owner, 14));
        assert!(recruit.hire(owner, [1.0, 2.0, 3.0]));
        assert!(assign_banner_group(&mut recruit, owner, 11));
        recruit.move_to([4, 5, 6]);
        let order = recruit.order;
        assert!(!assign_banner_group(&mut recruit, [8; 16], 14));
        assert_eq!(recruit.group, Some(set_group(owner, 11)));
        assert!(assign_banner_group(&mut recruit, owner, 14));
        let restored = Recruit::decode(&recruit.encode()).expect("valid reassigned recruit");
        assert_eq!(restored.owner, Some(owner));
        assert_eq!(restored.group, Some(set_group(owner, 14)));
        assert_eq!(restored.color, 14);
        assert_eq!(restored.order, order);
        assert_eq!(restored.move_target, Some([4, 5, 6]));
    }

    #[test]
    fn group_disband_selects_only_owned_members_of_the_requested_group() {
        let owner = [7; 16];
        let red = crate::groups::Selection::banner(owner, 14);
        let blue = crate::groups::Selection::banner(owner, 11);
        let mut recruit = Recruit::new(Class::Recruit, [1.0, 2.0, 3.0]);
        assert!(!matches_army_selection(&recruit, owner, Some(&red)));
        assert!(recruit.hire(owner, [1.0, 2.0, 3.0]));
        assert!(!matches_army_selection(&recruit, owner, Some(&red)));
        assert!(assign_banner_group(&mut recruit, owner, 14));
        assert!(matches_army_selection(&recruit, owner, Some(&red)));
        assert!(!matches_army_selection(&recruit, owner, Some(&blue)));
        assert!(!matches_army_selection(&recruit, [8; 16], Some(&red)));
        assert!(recruit.dismiss());
        assert!(!matches_army_selection(&recruit, owner, Some(&red)));
    }

    #[test]
    fn vanilla_villager_resource_names_match_with_or_without_namespace() {
        assert!(is_villager_type("villager"));
        assert!(is_villager_type("minecraft:villager"));
        assert!(!is_villager_type("zombie_villager"));
        assert!(!is_villager_type("other:villager"));
    }

    #[test]
    fn conversion_inherits_only_nonempty_custom_villager_names() {
        let unnamed = fastnbt::to_bytes(&Nbt::new()).unwrap();
        assert_eq!(
            inherited_villager_name(&unnamed, || panic!("default name")),
            None
        );
        let name = "Scout \"Alex\"";
        let named = fastnbt::to_bytes(&Nbt::from([(
            "CustomName".into(),
            Value::String(name.into()),
        )]))
        .unwrap();
        let json = inherited_villager_name(&named, || Some(name.into())).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap(),
            serde_json::json!({"text": name})
        );
        assert_eq!(
            inherited_villager_name(&named, || Some(String::new())),
            None
        );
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
    fn equipment_sounds_match_vanilla_materials_and_ignore_weapons() {
        for (id, sound) in [
            ("minecraft:chainmail_boots", "chain"),
            ("minecraft:golden_helmet", "gold"),
            ("minecraft:diamond_leggings", "diamond"),
            ("minecraft:turtle_helmet", "turtle"),
            ("minecraft:elytra", "elytra"),
            ("minecraft:carved_pumpkin", "generic"),
        ] {
            assert_eq!(
                equipment_sound(id, &item(id, 1)),
                Some(format!("minecraft:item.armor.equip_{sound}"))
            );
        }
        assert_eq!(
            equipment_sound("minecraft:bow", &item("minecraft:bow", 1)),
            None
        );
    }

    #[test]
    fn reequip_sound_resolves_explicit_sound_event_compounds() {
        let raw = fastnbt::to_bytes(&Nbt::from([
            ("id".into(), Value::String("minecraft:iron_boots".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Nbt::from([(
                    "minecraft:equippable".into(),
                    Value::Compound(Nbt::from([
                        ("slot".into(), Value::String("feet".into())),
                        (
                            "equip_sound".into(),
                            Value::Compound(Nbt::from([(
                                "sound_id".into(),
                                Value::String("minecraft:item.armor.equip_diamond".into()),
                            )])),
                        ),
                    ])),
                )])),
            ),
        ]))
        .unwrap();
        let mut state = Recruit::new(Class::Recruit, [0.; 3]);
        state.equipment[2] = Some(item("minecraft:leather_boots", 1));
        assert!(state.stock_equipment(raw));
        assert_eq!(
            wear_and_reequip(&mut state, 2, |_| Some(Vec::new())),
            Some((true, true))
        );
        let replacement = state.equipment[2].as_deref().unwrap();
        assert_eq!(
            equipment_sound("minecraft:iron_boots", replacement).as_deref(),
            Some("minecraft:item.armor.equip_diamond")
        );
        assert!(state.spare_equipment.is_empty());
    }

    #[test]
    fn infantry_reject_bows_and_crossbows_in_the_main_hand() {
        for class in [
            Class::Recruit,
            Class::Shieldman,
            Class::Noble,
            Class::SiegeEngineer,
        ] {
            assert!(!mainhand_allowed(class, "minecraft:bow"));
            assert!(!mainhand_allowed(class, "minecraft:crossbow"));
            assert!(mainhand_allowed(class, "minecraft:iron_sword"));
            assert!(mainhand_allowed(class, "minecraft:iron_axe"));
        }
        assert!(mainhand_allowed(Class::Bowman, "minecraft:bow"));
        assert!(mainhand_allowed(Class::Crossbowman, "minecraft:crossbow"));
        for class in [Class::Messenger, Class::Scout] {
            assert!(mainhand_allowed(class, "minecraft:bow"));
            assert!(!mainhand_allowed(class, "minecraft:crossbow"));
        }
    }

    #[test]
    fn partial_hand_debit_preserves_exact_components() {
        let before = item("minecraft:arrow", 32);
        let mut fields: Nbt = fastnbt::from_bytes(&before).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(Nbt::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Nbt::from([(
                    "mark".into(),
                    Value::String("recruit supplies".into()),
                )])),
            )])),
        );
        let before = fastnbt::to_bytes(&fields).unwrap();
        let after = reduced_stack(&before, 32, 7).unwrap();
        fields.insert("count".into(), Value::Int(25));
        assert_eq!(fastnbt::from_bytes::<Nbt>(&after).unwrap(), fields);
        assert_eq!(reduced_stack(&before, 32, 0).unwrap(), before);
        assert!(reduced_stack(&before, 32, 32).unwrap().is_empty());
        assert!(reduced_stack(&before, 32, 33).is_none());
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

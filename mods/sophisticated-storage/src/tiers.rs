use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_output::CellEdit,
    content::{EntitySnapshot, World},
    entities::{self, Entity},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu,
    items::{self, Item},
    multi_entity_cas,
    player_transactions::SlotEdit,
};

use crate::{
    API, MENU,
    blocks::{Family, STORAGE, Storage},
    double_chests::{self, Container},
    inventory::{Compound, Inventory},
    wood,
};

const TIERS: &[&str] = &["basic", "copper", "iron", "gold", "diamond", "netherite"];
const NAME: &[&str] = &["Basic", "Copper", "Iron", "Gold", "Diamond", "Netherite"];
const MATERIAL: &[&str] = &[
    "minecraft:item/lever",
    "minecraft:item/copper_ingot",
    "minecraft:item/iron_ingot",
    "minecraft:item/gold_ingot",
    "minecraft:item/diamond",
    "minecraft:item/netherite_ingot",
];

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (source, source_name) in TIERS.iter().enumerate() {
        for (target, (target_name, model)) in
            TIERS.iter().zip(MATERIAL).enumerate().skip(source + 1)
        {
            items.add_item(
                reg,
                &Item {
                    id: &format!(
                        "sophisticatedstorage:{source_name}_to_{target_name}_tier_upgrade"
                    ),
                    display_name: &format!("{} to {} Tier Upgrade", NAME[source], NAME[target]),
                    carrier: "minecraft:paper",
                    model,
                },
            )?;
        }
    }
    Ok(())
}

pub(crate) fn apply(
    event: &UseBlock<'_>,
    storage: &Storage,
    snapshot: &EntitySnapshot,
) -> Option<BlockUseResult> {
    if !event.with_item {
        return None;
    }
    let hand = event.stack.read()?;
    let stack: Compound = fastnbt::from_bytes(&hand).ok()?;
    let next_storage = target(storage, &stack)?;
    if !event.player.is_some_and(|actor| {
        actor.may_build()
            && actor
                .as_player()
                .is_some_and(|player| crate::within_storage_reach(&player, event.position))
    }) {
        return Some(BlockUseResult::Fail);
    }
    let container = Container::load(event.world, event.position)?;
    let clicked = if container.position == event.position {
        &container.snapshot
    } else {
        &container.other.as_ref()?.1
    };
    if clicked.incarnation != snapshot.incarnation || clicked.state != snapshot.state {
        return Some(BlockUseResult::Fail);
    }
    if snapshot.state != event.state {
        return Some(BlockUseResult::Fail);
    }
    let result = apply_to(event, &container, storage, next_storage, &hand, stack, true);
    if let Attempt::Refused(reason) = &result {
        feedback(event, reason);
    }
    Some(if matches!(result, Attempt::Applied) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) enum Attempt {
    Applied,
    Refused(String),
    NotApplied,
}

pub(crate) const OPEN_STORAGE: &str = "Close the storage before upgrading its tier";
pub(crate) const LINKED_PRIMARY_ONLY: &str = "Only Main linked storage can have its tier upgraded";
pub(crate) const DOES_NOT_FIT: &str =
    "The new tier cannot hold this storage's contents and upgrades";

pub(crate) fn feedback(event: &UseBlock<'_>, message: &str) {
    if let Some(actor) = event.player {
        feedback_to(actor, message);
    }
}

pub(crate) fn feedback_to(actor: Entity<'_>, message: &str) {
    if let Some(player) = actor.as_player() {
        player.action_bar(message);
        let Ok(effects) = moddedmc_api::effects::require() else {
            return;
        };
        let p = player.position();
        effects.play_player_sound(
            actor,
            [p.x, p.y, p.z],
            "minecraft:block.note_block.bass",
            moddedmc_api::effects::SOUND_PLAYERS,
            1.0,
            0.7,
        );
    }
}

pub(crate) fn record_refusal(failures: &mut Vec<String>, result: Attempt) {
    if let Attempt::Refused(reason) = result
        && !failures.contains(&reason)
    {
        failures.push(reason);
    }
}

pub(crate) fn insufficient(stack: &Compound, cost: i32) -> Attempt {
    let name = crate::names::player_item_name(stack)
        .or_else(|| {
            let (src, dst) = upgrade_path(crate::filters::item_id(stack)?)?;
            let name = |tier| TIERS.iter().position(|t| *t == tier).map(|i| NAME[i]);
            Some(format!("{} to {} Tier Upgrade", name(src)?, name(dst)?))
        })
        .unwrap_or_else(|| "Tier Upgrade".into());
    Attempt::Refused(format!("Upgrading requires {cost} {name}s"))
}

struct Replacement<'a> {
    pos: Pos,
    old: &'a EntitySnapshot,
    state: u32,
    data: Vec<u8>,
}

impl Replacement<'_> {
    fn cell(&self) -> CellEdit<'_> {
        CellEdit {
            position: self.pos,
            state: self.old.state,
            incarnation: self.old.incarnation,
            expected: Some(&self.old.nbt),
            replacement_state: self.state,
            replacement: Some(&self.data),
        }
    }
}

fn replacements<'a>(
    world: World<'_>,
    container: &'a Container,
    storage: &Storage,
    target: &Storage,
) -> Option<Vec<Replacement<'a>>> {
    // A linked bank owns its cargo in the archive, not in these shells.
    if container.shared_bank().is_some() {
        return None;
    }
    let mut inventory = container.inventory()?;
    let partition = if crate::compression::has_mode(inventory.entity_data()) {
        if !crate::compression::active(storage, inventory.entity_data()) {
            return None;
        }
        Some(crate::stack_upgrades::base_limit(
            storage,
            inventory.entity_data(),
        ))
    } else {
        None
    };
    let slots = resize_inventory(
        &mut inventory,
        storage,
        target,
        1 + usize::from(container.other.is_some()),
    )?;
    if let Some(previous_limit) = partition {
        if !crate::compression::active(target, inventory.entity_data()) {
            return None;
        }
        let next_limit = crate::stack_upgrades::base_limit(target, inventory.entity_data());
        // Retier actual denomination piles, never their virtual menu quantities.
        crate::compression::resize(world, &mut inventory, previous_limit, next_limit)?;
    }
    let mut cells = Vec::with_capacity(2);
    if let Some((pos, old)) = &container.other {
        let mut tail = Inventory::read_storage(&old.nbt, storage)?;
        crate::upgrade_slots::retier(storage, target, tail.entity_data_mut())?;
        tail.take_tail(&mut inventory, slots);
        crate::upgrade_slots::save_inventory(target, tail.entity_data_mut(), slots);
        cells.push(Replacement {
            pos: *pos,
            old,
            state: upgrade_state(old.state, storage, target)?,
            data: tail.encode_at(target.id, *pos)?,
        });
    }
    cells.push(Replacement {
        pos: container.position,
        old: &container.snapshot,
        state: upgrade_state(container.snapshot.state, storage, target)?,
        data: inventory.encode_at(target.id, container.position)?,
    });
    Some(cells)
}

fn apply_to(
    event: &UseBlock<'_>,
    container: &Container,
    storage: &Storage,
    next: &Storage,
    hand: &[u8],
    stack: Compound,
    direct: bool,
) -> Attempt {
    if next.slots <= storage.slots && next.multiplier <= storage.multiplier {
        return Attempt::NotApplied;
    }
    if has_viewer(event.world, container) {
        return Attempt::Refused(OPEN_STORAGE.into());
    }
    let paired =
        storage.family == Family::Chest && double_chests::is_double(container.snapshot.state);
    if paired && container.other.is_none() {
        return Attempt::NotApplied;
    }
    let cost = if paired { 2 } else { 1 };
    let Some(remainder) = paid_hand(hand, stack.clone(), cost, event.creative) else {
        return insufficient(&stack, cost);
    };
    let Some(cells) = replacements(event.world, container, storage, next) else {
        return Attempt::Refused(DOES_NOT_FIT.into());
    };
    let committed = if direct && cells.len() == 1 {
        let cell = &cells[0];
        if event.creative {
            event
                .world
                .compare_replace_entity(cell.pos, cell.old, cell.state, Some(&cell.data))
        } else {
            event.compare_hand_block_state(hand, &remainder, cell.old, cell.state, &cell.data)
        }
    } else {
        let Some(player) = event.player else {
            return Attempt::NotApplied;
        };
        let Some(slot) = (if event.main_hand {
            player.player_selected_slot()
        } else {
            Some(40)
        }) else {
            return Attempt::NotApplied;
        };
        let Ok(operation) = multi_entity_cas::require_player_replacement() else {
            return Attempt::NotApplied;
        };
        operation.replace(
            event.world,
            player,
            &[SlotEdit {
                slot,
                expected: hand,
                replacement: &remainder,
            }],
            &cells.iter().map(Replacement::cell).collect::<Vec<_>>(),
            None,
        )
    };
    if !committed {
        return Attempt::NotApplied;
    }
    container.update_comparators(event.world);
    for cell in &cells {
        crate::upgrade_visual::refresh(event.world, cell.pos);
        if storage.is_limited() {
            crate::limited_visual::changed(event.world, cell.pos);
        }
    }
    Attempt::Applied
}

/// A controller use is never an ordinary deposit, even when no tier matches.
/// Each member is a distinct purchase from the same physical hand, as upstream.
pub(crate) fn controller(event: &UseBlock<'_>, clicked: &EntitySnapshot) -> Option<BlockUseResult> {
    if !event.with_item {
        return None;
    }
    let initial: Compound = fastnbt::from_bytes(&event.stack.read()?).ok()?;
    let id = crate::filters::item_id(&initial)?;
    upgrade_path(id)?;
    let player = event.player?;
    if !player.may_build()
        || !player
            .as_player()
            .is_some_and(|actor| crate::within_storage_reach(&actor, event.position))
    {
        return Some(BlockUseResult::Fail);
    }
    let slot = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let mut failures = Vec::new();
    let mut linked = Vec::new();
    let mut offered = std::collections::HashSet::new();
    for pos in crate::controller::network(event.world, event.position, &clicked.nbt) {
        let Some(raw) = player.player_inventory_stack(slot) else {
            break;
        };
        let Some(stack) = crate::inventory::decode_stack(&raw) else {
            break;
        };
        if crate::filters::item_id(&stack) != Some(id) {
            break;
        }
        let result = if let Some(container) = Container::load(event.world, pos) {
            if !offered.insert(container.position) {
                continue;
            }
            let storage = container.storage;
            if let Some(bank) = container.shared_bank() {
                // Secondary endpoints are not upgrade targets in the release's
                // getStorageTierUpgradePositions filter. Normalize the two
                // physical halves into one purchase; only the primary owns stock.
                if !bank.is_primary() {
                    continue;
                }
                let Some(current) = crate::storage(container.snapshot.state) else {
                    continue;
                };
                if target(current, &stack).is_none() {
                    continue;
                }
                if let Some(key) = crate::linked_storage::TierTarget::from(&container) {
                    linked.push(key);
                }
                continue;
            } else {
                let Some(next) = target(storage, &stack) else {
                    continue;
                };
                apply_to(event, &container, storage, next, &raw, stack, false)
            }
        } else if let Some(result) = crate::tanks::controller_tier(event, pos, &raw, &stack) {
            result
        } else {
            continue;
        };
        record_refusal(&mut failures, result);
    }
    if !linked.is_empty()
        && let Some(remaining) = player.player_inventory_stack(slot)
        && crate::inventory::decode_stack(&remaining)
            .is_some_and(|s| crate::filters::item_id(&s) == Some(id))
        && crate::linked_storage::queue_controller(
            event,
            clicked,
            remaining,
            linked,
            failures.clone(),
        )
        .is_some()
    {
        return Some(BlockUseResult::Success);
    }
    if !failures.is_empty() {
        feedback(event, &failures.join("; "));
    }
    Some(BlockUseResult::Success)
}

pub(crate) fn target(storage: &Storage, stack: &Compound) -> Option<&'static Storage> {
    let (source, target) = upgrade_path(crate::filters::item_id(stack)?)?;
    if block_id(source, storage)? != storage.id {
        return None;
    }
    let id = block_id(target, storage)?;
    STORAGE.iter().find(|candidate| candidate.id == id)
}

pub(crate) fn paid_hand(
    before: &[u8],
    mut stack: Compound,
    cost: i32,
    creative: bool,
) -> Option<Vec<u8>> {
    let count = match stack.get("count") {
        None => 1,
        Some(Value::Int(count)) => *count,
        _ => return None,
    };
    if count < cost {
        return None;
    }
    if creative {
        Some(before.to_vec())
    } else if count == cost {
        Some(Vec::new())
    } else {
        stack.insert("count".into(), Value::Int(count - cost));
        fastnbt::to_bytes(&stack).ok()
    }
}

pub(crate) fn resize_inventory(
    inventory: &mut Inventory,
    storage: &Storage,
    target: &Storage,
    cells: usize,
) -> Option<usize> {
    crate::upgrade_slots::retier(storage, target, inventory.entity_data_mut())?;
    let per_cell = crate::upgrade_slots::configured_inventory(target);
    inventory
        .resize(per_cell.checked_mul(cells)?)
        .then_some(())?;
    crate::upgrade_slots::save_inventory(target, inventory.entity_data_mut(), per_cell);
    Some(per_cell)
}

pub(crate) fn upgrade_state(state: u32, storage: &Storage, target: &Storage) -> Option<u32> {
    let api = API.get()?;
    let description = api.content.describe_state(state)?;
    let properties = description.strip_prefix(storage.id)?;
    api.content.state(&format!("{}{properties}", target.id))
}

pub(crate) fn upgrade_path(item: &str) -> Option<(&str, &str)> {
    item.strip_prefix("sophisticatedstorage:")?
        .strip_suffix("_tier_upgrade")?
        .split_once("_to_")
}

fn block_id(tier: &str, storage: &Storage) -> Option<String> {
    if !TIERS.contains(&tier) {
        return None;
    }
    let tier = if tier == "basic" {
        String::new()
    } else {
        format!("{tier}_")
    };
    Some(if storage.is_limited() {
        format!(
            "sophisticatedstorage:limited_{tier}barrel_{}",
            storage.slots
        )
    } else {
        format!(
            "sophisticatedstorage:{tier}{}",
            wood::family(storage.family)
        )
    })
}

pub(crate) fn has_viewer(world: World<'_>, container: &Container) -> bool {
    let (Ok(entities), Ok(cursor), Some(&menu)) = (
        entities::require(),
        inventory_menu::require_cursor(),
        MENU.get(),
    ) else {
        return false;
    };
    entities.players(world).into_iter().any(|id| {
        entities
            .with_entity(world, id, |entity| {
                let Some(player) = entity.as_player() else {
                    return false;
                };
                (0..).map_while(|page| container.page(page)).any(|page| {
                    cursor
                        .get(&player, menu, container.view(page).menu_id())
                        .is_some()
                })
            })
            .unwrap_or(false)
    })
}

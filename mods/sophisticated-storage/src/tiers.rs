use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    block_output::CellEdit,
    content::{EntitySnapshot, World},
    entities,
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
    let container = Container::load(event.world, event.position)?;
    let clicked = if container.position == event.position {
        &container.snapshot
    } else {
        &container.other.as_ref()?.1
    };
    if clicked.incarnation != snapshot.incarnation || clicked.state != snapshot.state {
        return Some(BlockUseResult::Fail);
    }
    if (next_storage.slots <= storage.slots && next_storage.multiplier <= storage.multiplier)
        || snapshot.state != event.state
        || has_viewer(event.world, &container)
    {
        return None;
    }
    let paired = storage.family == Family::Chest && double_chests::is_double(snapshot.state);
    if paired && container.other.is_none() {
        return Some(BlockUseResult::Fail);
    }
    let Some(next_hand) = paid_hand(&hand, stack, if paired { 2 } else { 1 }, event.creative)
    else {
        return Some(BlockUseResult::Fail);
    };
    let destination = upgrade_state(snapshot.state, storage, next_storage)?;
    let mut inventory = container.inventory()?;
    let Some(target_slots) = resize_inventory(
        &mut inventory,
        storage,
        next_storage,
        if container.other.is_some() { 2 } else { 1 },
    ) else {
        return Some(BlockUseResult::Fail);
    };
    let committed = if let Some((other_pos, other)) = &container.other {
        // Keep the Java menu's slot indices across the capacity increase.
        let mut left = Inventory::read_storage(&other.nbt, storage)?;
        if crate::upgrade_slots::retier(storage, next_storage, left.entity_data_mut()).is_none() {
            return Some(BlockUseResult::Fail);
        }
        left.take_tail(&mut inventory, target_slots);
        crate::upgrade_slots::save_inventory(next_storage, left.entity_data_mut(), target_slots);
        let left_saved = left.encode_at(next_storage.id, *other_pos)?;
        let right_saved = inventory.encode_at(next_storage.id, container.position)?;
        let player = event.player?;
        let slot = player.player_selected_slot()?;
        let cells = [
            CellEdit {
                position: container.position,
                state: container.snapshot.state,
                incarnation: container.snapshot.incarnation,
                expected: Some(&container.snapshot.nbt),
                replacement_state: upgrade_state(container.snapshot.state, storage, next_storage)?,
                replacement: Some(&right_saved),
            },
            CellEdit {
                position: *other_pos,
                state: other.state,
                incarnation: other.incarnation,
                expected: Some(&other.nbt),
                replacement_state: upgrade_state(other.state, storage, next_storage)?,
                replacement: Some(&left_saved),
            },
        ];
        multi_entity_cas::require_player_replacement()
            .ok()?
            .replace(
                event.world,
                player,
                &[SlotEdit {
                    slot,
                    expected: &hand,
                    replacement: &next_hand,
                }],
                &cells,
                None,
            )
    } else {
        let next = inventory.encode_at(next_storage.id, event.position)?;
        if event.creative {
            event
                .world
                .compare_replace_entity(event.position, snapshot, destination, Some(&next))
        } else {
            event.compare_hand_block_state(&hand, &next_hand, snapshot, destination, &next)
        }
    };
    if committed {
        container.update_comparators(event.world);
        if storage.is_limited() {
            crate::limited_visual::changed(event.world, event.position);
        }
        Some(BlockUseResult::Success)
    } else {
        Some(BlockUseResult::Fail)
    }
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

fn has_viewer(world: World<'_>, container: &Container) -> bool {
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

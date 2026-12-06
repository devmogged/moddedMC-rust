use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{EntitySnapshot, World},
    entities,
    interaction::{BlockUseResult, UseBlock},
    inventory_menu,
    items::{self, Item},
};

use crate::{
    API, MENU, View,
    blocks::{STORAGE, Storage},
    inventory::{Compound, Inventory},
    pages::Page,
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
    let mut stack: Compound = fastnbt::from_bytes(&hand).ok()?;
    let Value::String(held) = stack.get("id")? else {
        return None;
    };
    let (source, target) = held
        .strip_prefix("sophisticatedstorage:")?
        .strip_suffix("_tier_upgrade")?
        .split_once("_to_")?;
    let expected = block_id(source, storage)?;
    if expected != storage.id {
        return None;
    }
    let target = block_id(target, storage)?;
    let next_storage = STORAGE.iter().find(|candidate| candidate.id == target)?;
    if (next_storage.slots <= storage.slots && next_storage.multiplier <= storage.multiplier)
        || snapshot.state != event.state
        || has_viewer(event.world, event.position, snapshot.incarnation, storage)
    {
        return None;
    }
    let api = API.get()?;
    let description = api.content.describe_state(event.state)?;
    let suffix = description.strip_prefix(storage.id)?;
    let destination = api.content.state(&format!("{target}{suffix}"))?;
    if Inventory::read(&snapshot.nbt, storage.slots).is_none() {
        return Some(BlockUseResult::Fail);
    }

    let mut entity: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let Pos { x, y, z } = event.position;
    entity.insert("id".into(), Value::String(target));
    entity.insert("x".into(), Value::Int(x));
    entity.insert("y".into(), Value::Int(y));
    entity.insert("z".into(), Value::Int(z));
    let next = fastnbt::to_bytes(&entity).ok()?;
    let committed = if event.creative {
        event
            .world
            .compare_replace_entity(event.position, snapshot, destination, Some(&next))
    } else {
        let next_hand = match stack.get("count") {
            None | Some(Value::Int(1)) => Vec::new(),
            Some(Value::Int(count)) if *count > 1 => {
                stack.insert("count".into(), Value::Int(count - 1));
                fastnbt::to_bytes(&stack).ok()?
            }
            _ => return Some(BlockUseResult::Fail),
        };
        event.compare_hand_block_state(&hand, &next_hand, snapshot, destination, &next)
    };
    if committed {
        event.world.update_comparator_output(event.position);
        if storage.is_limited() {
            crate::limited_visual::changed(event.world, event.position);
        }
        Some(BlockUseResult::Success)
    } else {
        Some(BlockUseResult::Fail)
    }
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

fn has_viewer(world: World<'_>, position: Pos, incarnation: u64, storage: &Storage) -> bool {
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
                let views = (0..).map_while(|page| {
                    Page::new(storage.slots, page).map(|_| View {
                        position,
                        incarnation,
                        partner: 0,
                        page,
                        reject_shulkers: false,
                        multiplier: storage.multiplier,
                    })
                });
                views
                    .into_iter()
                    .any(|view| cursor.get(&player, menu, view.menu_id()).is_some())
            })
            .unwrap_or(false)
    })
}

//! ItemGhostlyPickaxe from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{self, Entity},
    interaction::{self, InteractionExtension, PlayerMinedLoot},
    items::{self, Item},
    player_transactions::{self, SlotEdit},
    stacks,
};

pub const ID: &str = "alexsmobs:ghostly_pickaxe";
const MAIN_SLOTS: usize = 36;
const GHOST_SLOTS: usize = 9;
pub(crate) const CONTENTS: &str = "minecraft:container";

pub fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require()?.require_extension(InteractionExtension::PlayerMinedLoot)?;
    player_transactions::require_archive_transfers()?;
    player_transactions::require()?;
    stacks::require()?;
    Ok(())
}

fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn defaults() -> Result<Vec<u8>, RegistrationError> {
    // Keep the iron tier's harvest restrictions, but use the release's speed.
    let tool = compound([
        (
            "rules",
            Value::List(vec![
                compound([
                    ("blocks", text("#minecraft:incorrect_for_iron_tool")),
                    ("correct_for_drops", Value::Byte(0)),
                ]),
                compound([
                    ("blocks", text("#minecraft:mineable/pickaxe")),
                    ("speed", Value::Float(20.)),
                    ("correct_for_drops", Value::Byte(1)),
                ]),
            ]),
        ),
        ("default_mining_speed", Value::Float(1.)),
        ("damage_per_block", Value::Int(1)),
    ]);
    let data = super::MobNbt::from([
        ("id".into(), text("minecraft:iron_pickaxe")),
        (
            "components".into(),
            compound([
                ("minecraft:max_damage", Value::Int(700)),
                ("minecraft:max_stack_size", Value::Int(1)),
                ("minecraft:damage", Value::Int(0)),
                ("minecraft:tool", tool),
                (
                    "minecraft:repairable",
                    compound([("items", text("minecraft:phantom_membrane"))]),
                ),
            ]),
        ),
    ]);
    fastnbt::to_bytes(&data).map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_player_mined_loot(reg, ID, collect_loot)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: ID,
                display_name: "Ghostly Pickaxe",
                carrier: "minecraft:iron_pickaxe",
                model: "minecraft:item/iron_pickaxe",
            },
            &defaults()?,
        )?;
    items::require_mining_overflow()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, ID, 9)
}

type Stack = super::MobNbt;

fn read_slots(saved: &[Vec<u8>]) -> Option<Vec<Option<Stack>>> {
    saved
        .iter()
        .map(|raw| {
            if raw.is_empty() {
                Some(None)
            } else {
                fastnbt::from_bytes(raw).ok().map(Some)
            }
        })
        .collect()
}

fn stack_count(stack: &Stack) -> Option<u8> {
    let Value::Int(count) = stack.get("count")? else {
        return None;
    };
    u8::try_from(*count).ok().filter(|&count| count != 0)
}

fn set_count(stack: &mut Stack, count: u8) {
    stack.insert("count".into(), Value::Int(i32::from(count)));
}

fn read_contents(tool: &Stack) -> Option<[Option<Stack>; GHOST_SLOTS]> {
    let mut slots = std::array::from_fn(|_| None);
    let Some(Value::Compound(components)) = tool.get("components") else {
        return Some(slots);
    };
    let Some(contents) = components.get(CONTENTS) else {
        return Some(slots);
    };
    let Value::List(entries) = contents else {
        return None;
    };
    for entry in entries {
        let Value::Compound(entry) = entry else {
            return None;
        };
        let (Some(Value::Int(slot)), Some(Value::Compound(item))) =
            (entry.get("slot"), entry.get("item"))
        else {
            return None;
        };
        let target = slots.get_mut(usize::try_from(*slot).ok()?)?;
        stack_count(item)?;
        if target.replace(item.clone()).is_some() {
            return None;
        }
    }
    Some(slots)
}

fn write_contents(tool: &mut Stack, contents: [Option<Stack>; GHOST_SLOTS]) -> Option<()> {
    let Value::Compound(components) = tool
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Stack::new()))
    else {
        return None;
    };
    let entries: Vec<_> = contents
        .into_iter()
        .enumerate()
        .filter_map(|(slot, item)| {
            Some(compound([
                ("slot", Value::Int(i32::try_from(slot).ok()?)),
                ("item", Value::Compound(item?)),
            ]))
        })
        .collect();
    if entries.is_empty() {
        components.remove(CONTENTS);
        if components.is_empty() {
            tool.remove("components");
        }
    } else {
        components.insert(CONTENTS.into(), Value::List(entries));
    }
    Some(())
}

fn insert(slots: &mut [Option<Stack>], item: &Stack, count: u8, max: u8, allow_empty: bool) -> u8 {
    let mut remaining = count;
    for stack in slots.iter_mut().flatten() {
        let Some(old_count) = stack_count(stack) else {
            continue;
        };
        if stack.len() != item.len()
            || stack
                .iter()
                .any(|(key, value)| key != "count" && item.get(key) != Some(value))
        {
            continue;
        }
        let added = max.saturating_sub(old_count).min(remaining);
        if added > 0 {
            set_count(stack, old_count + added);
            remaining -= added;
        }
    }
    if allow_empty {
        for slot in slots.iter_mut().filter(|slot| slot.is_none()) {
            if remaining == 0 {
                break;
            }
            let added = remaining.min(max);
            let mut stack = item.clone();
            set_count(&mut stack, added);
            *slot = Some(stack);
            remaining -= added;
        }
    }
    remaining
}

fn compare_slots(
    world: World<'_>,
    player: Entity<'_>,
    before: &[Vec<u8>],
    slots: &[Option<Stack>],
    offhand: bool,
) -> Option<bool> {
    let indices = (0..MAIN_SLOTS).chain(offhand.then_some(40));
    let saved: Vec<_> = indices
        .clone()
        .map(|slot| {
            slots[slot]
                .as_ref()
                .map_or_else(|| Ok(Vec::new()), fastnbt::to_bytes)
        })
        .collect::<Result<_, _>>()
        .ok()?;
    let edits: Vec<_> = indices
        .zip(&saved)
        .map(|(slot, replacement)| SlotEdit {
            slot: slot as u32,
            expected: &before[slot],
            replacement,
        })
        .collect();
    Some(
        player_transactions::require()
            .ok()?
            .compare(world, player, &edits, None),
    )
}

fn collect_loot(event: &PlayerMinedLoot<'_>, consumed: &mut [u8]) -> bool {
    collect(event, consumed) == Some(true)
}

fn collect(event: &PlayerMinedLoot<'_>, consumed: &mut [u8]) -> Option<bool> {
    let snapshot = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(event.player)?;
    let before = snapshot.slots.get(..MAIN_SLOTS)?;
    let mut slots = read_slots(before)?;
    if slots.iter().any(Option::is_none) {
        return None;
    }
    let selected = usize::from(snapshot.selected);
    let tool: Stack = fastnbt::from_bytes(event.tool).ok()?;
    if slots.get(selected)?.as_ref()? != &tool {
        return None;
    }
    let mut contents = read_contents(&tool)?;
    let stacks = stacks::require().ok()?;
    for (drop, consumed) in event.drops.iter().zip(consumed.iter_mut()) {
        let info = stacks.info(drop)?;
        let item = fastnbt::from_bytes(drop).ok()?;
        let (count, max) = (
            u8::try_from(info.count).ok()?,
            u8::try_from(info.max_count).ok()?,
        );
        if max == 0 {
            return None;
        }
        let remaining = insert(&mut slots, &item, count, max, false);
        *consumed = count - insert(&mut contents, &item, remaining, max, true);
    }
    if consumed.iter().all(|&count| count == 0) {
        return None;
    }
    write_contents(slots.get_mut(selected)?.as_mut()?, contents)?;
    compare_slots(event.world, event.player, before, &slots, false)
}

pub fn tick(world: World<'_>, now: u64) {
    if !now.is_multiple_of(3) {
        return;
    }
    let (Ok(entities), Ok(transfers)) = (
        entities::require(),
        player_transactions::require_archive_transfers(),
    ) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            for slot in (0..MAIN_SLOTS as u32).chain([40]) {
                if player.player_inventory_item(slot).as_deref() == Some(ID)
                    && let Some(snapshot) = transfers.snapshot(player)
                {
                    return_items(world, player, &snapshot.slots, slot as usize);
                }
            }
        });
    }
}

fn return_items(
    world: World<'_>,
    player: Entity<'_>,
    before: &[Vec<u8>],
    selected: usize,
) -> Option<()> {
    let mut slots = read_slots(before)?;
    let mut tool = slots.get(selected)?.as_ref()?.clone();
    if tool.get("id") != Some(&text(ID)) {
        return None;
    }
    let mut contents = read_contents(&tool)?;
    let stacks = stacks::require().ok()?;
    for slot in &mut contents {
        let Some(item) = slot else { continue };
        let raw = fastnbt::to_bytes(item).ok()?;
        let max = u8::try_from(stacks.info(&raw)?.max_count).ok()?.max(1);
        let count = stack_count(item)?;
        let remaining = insert(&mut slots[..MAIN_SLOTS], item, count, max, true);
        if remaining == count {
            continue;
        }
        if remaining == 0 {
            *slot = None;
        } else {
            set_count(item, remaining);
        }
        write_contents(&mut tool, contents)?;
        slots[selected] = Some(tool);
        return compare_slots(world, player, before, &slots, selected == 40)?.then_some(());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghost_storage_merges_exact_components_and_leaves_overflow() {
        let stone = Stack::from([
            ("id".into(), text("minecraft:stone")),
            ("count".into(), Value::Int(62)),
        ]);
        let mut named = stone.clone();
        named.insert(
            "components".into(),
            compound([("minecraft:custom_name", text("named"))]),
        );
        let mut slots = [Some(stone.clone()), Some(named)];
        assert_eq!(insert(&mut slots, &stone, 5, 64, false), 3);
        assert_eq!(stack_count(slots[0].as_ref().unwrap()), Some(64));
        assert_eq!(stack_count(slots[1].as_ref().unwrap()), Some(62));
    }

    #[test]
    fn nine_storage_slots_round_trip_native_container_items() {
        let mut tool = Stack::new();
        let stone = Stack::from([
            ("id".into(), text("minecraft:stone")),
            ("count".into(), Value::Int(64)),
        ]);
        let mut slots = std::array::from_fn(|_| Some(stone.clone()));
        assert_eq!(insert(&mut slots, &stone, 5, 64, true), 5);
        write_contents(&mut tool, slots.clone()).unwrap();
        assert_eq!(read_contents(&tool), Some(slots));
    }

    #[test]
    fn ghostly_pickaxe_preserves_iron_harvest_tier_and_source_speed() {
        let data: super::super::MobNbt = fastnbt::from_bytes(&defaults().unwrap()).unwrap();
        assert_eq!(data["id"], text("minecraft:iron_pickaxe"));
        let Value::Compound(c) = &data["components"] else {
            panic!("components")
        };
        assert_eq!(c["minecraft:max_damage"], Value::Int(700));
        assert_eq!(c["minecraft:max_stack_size"], Value::Int(1));
        assert_eq!(
            c["minecraft:repairable"],
            compound([("items", text("minecraft:phantom_membrane"))])
        );
        let Value::Compound(tool) = &c["minecraft:tool"] else {
            panic!("tool")
        };
        let Value::List(rules) = &tool["rules"] else {
            panic!("rules")
        };
        assert_eq!(
            rules[0],
            compound([
                ("blocks", text("#minecraft:incorrect_for_iron_tool")),
                ("correct_for_drops", Value::Byte(0)),
            ])
        );
        assert_eq!(
            rules[1],
            compound([
                ("blocks", text("#minecraft:mineable/pickaxe")),
                ("speed", Value::Float(20.)),
                ("correct_for_drops", Value::Byte(1)),
            ])
        );
    }
}

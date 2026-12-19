//! Player-authored slot filters, independent of the storage lock.
use crate::{filters::item_id, inventory::Compound};
use fastnbt::Value;

const KEY: &str = "sophisticatedstorage:memorySlots";

fn slots(data: &Compound) -> Option<&Compound> {
    let Value::Compound(slots) = data.get(KEY)? else {
        return None;
    };
    Some(slots)
}

pub(crate) fn configured(data: &Compound) -> bool {
    slots(data).is_some_and(|slots| !slots.is_empty())
}

pub(crate) fn reserved(data: &Compound, slot: usize) -> bool {
    slots(data).is_some_and(|slots| filter(slots, slot).is_some())
}

/// A remembered template is not stock. Pass a real stack to storage
/// mutations only after an independent native inventory snapshot.
pub(crate) fn sample(data: &Compound, slot: usize) -> Option<Compound> {
    match filter(slots(data)?, slot)? {
        Value::String(id) => Some(Compound::from([
            ("id".into(), Value::String(id.clone())),
            ("count".into(), Value::Int(1)),
        ])),
        Value::Compound(stack) => Some(stack.clone()),
        _ => None,
    }
}

fn filter(slots: &Compound, slot: usize) -> Option<&Value> {
    slots.get(&slot.to_string())
}

pub(crate) fn scan_matches(inv: &Inventory, offered: &Compound) -> (bool, bool) {
    let Some(slots) = slots(inv.entity_data()) else {
        return (false, false);
    };
    let mut exact = false;
    let mut item = false;
    for (slot, choice) in slots {
        if !slot.parse().ok().is_some_and(|slot| inv.empty_slot(slot)) {
            continue;
        }
        match choice {
            Value::String(id) => item |= item_id(offered) == Some(id),
            Value::Compound(sample) => exact |= same_components(sample, offered),
            _ => {}
        }
    }
    (exact, item)
}

pub(crate) fn preferred_slot(inv: &Inventory, offered: &Compound, exact: bool) -> Option<usize> {
    slots(inv.entity_data())?
        .keys()
        .filter_map(|key| {
            let slot = key.parse().ok()?;
            route_slot(inv, slot, offered, exact).then_some(slot)
        })
        .min()
}

pub(crate) fn route_slot(inv: &Inventory, slot: usize, offered: &Compound, exact: bool) -> bool {
    if !inv.empty_slot(slot) {
        return false;
    }
    match slots(inv.entity_data()).and_then(|slots| filter(slots, slot)) {
        Some(Value::Compound(sample)) if exact => same_components(sample, offered),
        Some(Value::String(id)) if !exact => item_id(offered) == Some(id),
        _ => false,
    }
}

fn same_components(sample: &Compound, offered: &Compound) -> bool {
    item_id(sample).is_some()
        && sample.len() - usize::from(sample.contains_key("count"))
            == offered.len() - usize::from(offered.contains_key("count"))
        && sample
            .iter()
            .all(|(key, value)| key == "count" || offered.get(key) == Some(value))
}

pub(crate) fn allows(data: &Compound, slot: usize, offered: &Compound) -> bool {
    match slots(data).and_then(|slots| filter(slots, slot)) {
        None => true,
        Some(Value::String(id)) => item_id(offered) == Some(id),
        Some(Value::Compound(sample)) => same_components(sample, offered),
        Some(_) => false,
    }
}

pub(crate) fn append(data: &mut Compound, other: &Compound, offset: usize) {
    let Some(other) = slots(other) else { return };
    let entry = data
        .entry(KEY.into())
        .or_insert_with(|| Value::Compound(Compound::new()));
    let Value::Compound(own) = entry else { return };
    for (slot, value) in other {
        if let Some(index) = slot
            .parse::<usize>()
            .ok()
            .and_then(|index| index.checked_add(offset))
        {
            own.insert(index.to_string(), value.clone());
        }
    }
}

pub(crate) fn take_tail(data: &mut Compound, head: &mut Compound, offset: usize) {
    let Some(Value::Compound(filters)) = head.get_mut(KEY) else {
        return;
    };
    let mut tail = Compound::new();
    filters.retain(|key, value| {
        if let Some(slot) = key
            .parse::<usize>()
            .ok()
            .and_then(|slot| slot.checked_sub(offset))
        {
            tail.insert(slot.to_string(), value.clone());
            false
        } else {
            true
        }
    });
    if tail.is_empty() {
        data.remove(KEY);
    } else {
        data.insert(KEY.into(), Value::Compound(tail));
    }
}

use crate::{
    API, MENU, View,
    double_chests::Container,
    inventory::{Inventory, decode_stack},
    pages::{Page, control_stack},
};
use moddedmc_api::{
    Player,
    content::World,
    inventory_menu::{self, Access, Control, ManagedSlots, Validity},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

const FLAG: u64 = 5 << 61;
const BACK: usize = 53;
const MODE: usize = 52;
const NEXT: usize = 51;
const REMEMBER_ALL: usize = 49;
const CLEAR_ALL: usize = 50;
const STRICT: &str = "sophisticatedstorage:memoryExact";
static OPEN: LazyLock<Mutex<HashMap<(usize, String), View>>> = LazyLock::new(Mutex::default);

pub(crate) fn is_editor(id: u64) -> bool {
    id >> 61 == FLAG >> 61
}

fn key(world: World<'_>, player: &Player<'_>) -> (usize, String) {
    (world.id(), player.name().to_owned())
}

fn load(world: World<'_>, player: &Player<'_>, view: View) -> Option<(Container, Page)> {
    let container = Container::load(world, view.position)?;
    let page = container.page(view.page)?;
    (view.reachable(player)
        && !view.compression
        && container.view(page) == view
        && !container.blocked(world)
        && !crate::locking::is_locked(container.inventory()?.entity_data())
        && container.other.as_ref().is_none_or(|(_, other)| {
            fastnbt::from_bytes::<Compound>(&other.nbt)
                .is_ok_and(|data| !crate::locking::is_locked(&data))
        }))
    .then_some((container, page))
}

pub(crate) fn valid(event: &Validity<'_>) -> bool {
    let Some(view) = View::decode(event.context) else {
        return false;
    };
    view.menu_id() | FLAG == event.inventory
        && OPEN
            .lock()
            .is_ok_and(|sessions| sessions.get(&key(event.world, &event.player)) == Some(&view))
        && load(event.world, &event.player, view).is_some()
}

fn exact(inv: &Inventory) -> bool {
    matches!(inv.entity_data().get(STRICT), Some(Value::Byte(1)))
}

pub(crate) fn open(world: World<'_>, player: &Player<'_>, view: View) -> Option<()> {
    let (container, page) = load(world, player, view)?;
    let inv = container.inventory()?;
    let bounds = page.range();
    if bounds.len() > REMEMBER_ALL {
        return None;
    }
    let mut stacks = vec![None; 54];
    for (menu_slot, slot) in bounds.enumerate() {
        stacks[menu_slot] =
            if let Some(sample) = slots(inv.entity_data()).and_then(|slots| filter(slots, slot)) {
                let id = match sample {
                    Value::String(id) => Some(id.as_str()),
                    Value::Compound(stack) => item_id(stack),
                    _ => None,
                }?;
                Some(control_stack(id, "Remembered (click to clear)")?)
            } else if let Some((_, bytes)) = inv.preview(slot) {
                Some(control_stack(
                    item_id(&decode_stack(&bytes)?)?,
                    "Click to remember slot",
                )?)
            } else {
                None
            };
    }
    stacks[REMEMBER_ALL] = Some(control_stack(
        "minecraft:book",
        "Remember all occupied slots",
    )?);
    stacks[CLEAR_ALL] = Some(control_stack(
        "minecraft:paper",
        "Clear all remembered slots",
    )?);
    stacks[NEXT] = Some(control_stack("minecraft:arrow", "Next storage page")?);
    if !container.storage.is_limited() {
        stacks[MODE] = Some(control_stack(
            "minecraft:comparator",
            if exact(&inv) {
                "Match components"
            } else {
                "Match item only"
            },
        )?);
    }
    stacks[BACK] = Some(control_stack("minecraft:barrel", "Back to storage")?);
    let controls = (0..page.range().len())
        .chain(
            (REMEMBER_ALL..=BACK).filter(|&slot| slot != MODE || !container.storage.is_limited()),
        )
        .map(|slot| Control {
            slot: slot as u8,
            tag: slot as u64,
        })
        .collect::<Vec<_>>();
    let access = [Access {
        take: false,
        insert: false,
    }; 54];
    let api = API.get()?;
    let &menu = MENU.get()?;
    OPEN.lock().ok()?.insert(key(world, player), view);
    api.menus
        .open_recovery(
            player,
            menu,
            view.menu_id() | FLAG,
            "Slot Memory Settings",
            ManagedSlots {
                world,
                access: &access,
                context: &view.encode(),
                controls: &controls,
            },
            &[0; 54],
            None,
            None,
            || Some(stacks),
        )
        .then_some(())
}

/// Selection uses actual stock. Empty slots keep prior memory when
/// selecting a whole inventory. Partition-generated templates are separate.
fn select(inv: &Inventory, slot: usize, exact: bool) -> Option<Option<Value>> {
    let Some((_, bytes)) = inv.preview(slot) else {
        return Some(None);
    };
    let mut stack = decode_stack(&bytes)?;
    stack.insert("count".into(), Value::Int(1));
    Some(Some(if exact {
        Value::Compound(stack)
    } else {
        Value::String(item_id(&stack)?.into())
    }))
}

fn remember_all(inv: &mut Inventory, match_components: bool) -> Option<bool> {
    let mut updated = slots(inv.entity_data()).cloned().unwrap_or_default();
    for slot in 0..inv.capacity() {
        if let Some(sample) = select(inv, slot, match_components)? {
            updated.insert(slot.to_string(), sample);
        }
    }
    if updated.is_empty() || slots(inv.entity_data()) == Some(&updated) {
        return Some(false);
    }
    inv.entity_data_mut()
        .insert(KEY.into(), Value::Compound(updated));
    Some(true)
}

pub(crate) fn action(world: World<'_>, player: &Player<'_>, id: u64, slot: u64) -> Option<()> {
    let view = *OPEN.lock().ok()?.get(&key(world, player))?;
    if view.menu_id() | FLAG != id {
        return None;
    }
    let &menu = MENU.get()?;
    if !inventory_menu::require_cursor()
        .ok()?
        .get(player, menu, id)?
        .is_empty()
    {
        return None;
    }
    let (container, page) = load(world, player, view)?;
    let mut inv = container.inventory()?;
    let match_components = container.storage.is_limited() || exact(&inv);
    match usize::try_from(slot).ok()? {
        BACK => return crate::open_view(world, player, page, &container).then_some(()),
        NEXT => {
            return open(
                world,
                player,
                container.view(
                    container
                        .page(view.page + 1)
                        .or_else(|| container.page(0))?,
                ),
            );
        }
        REMEMBER_ALL => {
            if !remember_all(&mut inv, match_components)? {
                return Some(());
            }
        }
        CLEAR_ALL => {
            if !configured(inv.entity_data()) {
                return Some(());
            }
            // Carry an explicit empty map into the paired commit so the far
            // cell clears its old local filters instead of retaining them.
            inv.entity_data_mut()
                .insert(KEY.into(), Value::Compound(Compound::new()));
        }
        MODE => {
            if container.storage.is_limited() {
                return None;
            }
            let next = !match_components;
            let old = slots(inv.entity_data()).cloned().unwrap_or_default();
            let mut updated = Compound::new();
            for (key, value) in old {
                let slot = key.parse::<usize>().ok()?;
                if let Some(sample) = select(&inv, slot, next)? {
                    updated.insert(key, sample);
                    continue;
                }
                let replacement = match value {
                    Value::String(id) if next => {
                        let stack = Compound::from([
                            ("id".into(), Value::String(id)),
                            ("count".into(), Value::Int(1)),
                        ]);
                        Value::Compound(stack)
                    }
                    Value::Compound(stack) if !next => Value::String(item_id(&stack)?.into()),
                    value => value,
                };
                updated.insert(key, replacement);
            }
            let data = inv.entity_data_mut();
            data.insert(STRICT.into(), Value::Byte(i8::from(next)));
            data.insert(KEY.into(), Value::Compound(updated));
        }
        index => {
            let slot = page.range().nth(index)?;
            let before = slots(inv.entity_data())
                .and_then(|slots| filter(slots, slot))
                .is_some();
            let next = if before {
                None
            } else {
                Some(select(&inv, slot, match_components)??)
            };
            let Value::Compound(slots) = inv
                .entity_data_mut()
                .entry(KEY.into())
                .or_insert_with(|| Value::Compound(Compound::new()))
            else {
                return None;
            };
            if let Some(next) = next {
                slots.insert(slot.to_string(), next);
            } else {
                slots.remove(&slot.to_string());
            }
        }
    }
    container.commit(world, inv).then_some(())?;
    crate::pages::schedule_refresh(world, view.position);
    open(world, player, view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str, mark: &str, count: i32) -> Compound {
        Compound::from([
            ("id".into(), Value::String(id.into())),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "mark".into(),
                        Value::String(mark.into()),
                    )])),
                )])),
            ),
            ("count".into(), Value::Int(count)),
        ])
    }

    #[test]
    fn bulk_samples_both_cells_without_erasing_empty_memory_and_clears_both() {
        let mut head = Inventory::read(
            &fastnbt::to_bytes(&Compound::from([
                (STRICT.into(), Value::Byte(1)),
                (
                    KEY.into(),
                    Value::Compound(Compound::from([(
                        "1".into(),
                        Value::String("minecraft:book".into()),
                    )])),
                ),
            ]))
            .unwrap(),
            2,
        )
        .unwrap();
        let mut tail = Inventory::read(&fastnbt::to_bytes(&Compound::new()).unwrap(), 2).unwrap();
        let right = stack("minecraft:diamond", "right", 2);
        let left = stack("minecraft:iron_ingot", "left", 3);
        assert_eq!(
            head.insert(&fastnbt::to_bytes(&right).unwrap(), 64),
            Some(0)
        );
        assert_eq!(tail.insert(&fastnbt::to_bytes(&left).unwrap(), 64), Some(0));
        head.append(tail.clone());
        assert_eq!(remember_all(&mut head, true), Some(true));
        assert_eq!(remember_all(&mut head, true), Some(false));
        assert!(allows(head.entity_data(), 0, &right));
        assert!(!allows(head.entity_data(), 0, &left));
        assert!(reserved(head.entity_data(), 1));
        assert!(allows(head.entity_data(), 2, &left));
        assert!(!allows(head.entity_data(), 2, &right));
        tail.take_tail(&mut head, 2);
        assert!(reserved(tail.entity_data(), 0));
        assert!(!reserved(head.entity_data(), 2));
        head.append(tail.clone());
        head.entity_data_mut()
            .insert(KEY.into(), Value::Compound(Compound::new()));
        tail.take_tail(&mut head, 2);
        assert!(!configured(head.entity_data()));
        assert!(!configured(tail.entity_data()));
        assert_eq!(head.preview(0).unwrap().0, 2);
        assert_eq!(tail.preview(0).unwrap().0, 3);
    }

    #[test]
    fn unlocked_slot_memory_routes_automation_and_rejects_incompatible_exact_offers() {
        let marked = stack("minecraft:diamond", "keeper", 1);
        let other = stack("minecraft:diamond", "other", 3);
        let mut data = Compound::from([(
            KEY.into(),
            Value::Compound(Compound::from([
                ("1".into(), Value::Compound(marked.clone())),
                ("2".into(), Value::String("minecraft:diamond".into())),
            ])),
        )]);
        let mut inv = Inventory::read(&fastnbt::to_bytes(&data).unwrap(), 3).unwrap();
        assert!(!crate::locking::is_locked(inv.entity_data()));
        assert_eq!(
            inv.insert_slot(1, &fastnbt::to_bytes(&other).unwrap(), 64, false),
            None
        );
        assert_eq!(inv.insert(&fastnbt::to_bytes(&other).unwrap(), 64), Some(2));
        let mut offer = marked.clone();
        offer.insert("count".into(), Value::Int(7));
        assert_eq!(inv.insert(&fastnbt::to_bytes(&offer).unwrap(), 64), Some(1));
        let mut cold = Inventory::read(&inv.encode().unwrap(), 3).unwrap();
        assert!(cold.take(1, 7, None).is_some());
        assert!(reserved(cold.entity_data(), 1));
        assert!(!allows(cold.entity_data(), 1, &other));
        assert!(allows(cold.entity_data(), 1, &marked));
        assert!(!allows(
            cold.entity_data(),
            2,
            &stack("minecraft:iron_ingot", "other", 1)
        ));
        append(&mut data, cold.entity_data(), 3);
        let mut tail = Compound::new();
        take_tail(&mut tail, &mut data, 3);
        assert_eq!(slots(&tail), slots(cold.entity_data()));
        assert!(reserved(&data, 1));
        assert!(!reserved(&data, 4));
    }
}

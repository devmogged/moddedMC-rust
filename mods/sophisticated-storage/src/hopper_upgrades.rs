//! Hopper Upgrade transfer cadence and sided native-container transactions.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    containers::{self, Containers, MixedItemTransfer},
    content::{self, Content, ContentEvent, World},
};

use crate::{
    API, automation,
    blocks::Storage,
    double_chests::Container,
    filters,
    inventory::{Compound, Inventory, stack_limit},
    limited, shulkers, stack_upgrades,
};

const BASIC: &str = "sophisticatedstorage:hopper_upgrade";
const ADVANCED: &str = "sophisticatedstorage:advanced_hopper_upgrade";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hopper {
    interval: u64,
    limit: u32,
}

pub(crate) fn kind(id: &str) -> Option<Hopper> {
    match id {
        BASIC => Some(Hopper {
            interval: 8,
            limit: 1,
        }),
        ADVANCED => Some(Hopper {
            interval: 2,
            limit: 4,
        }),
        _ => None,
    }
}

struct Capabilities {
    containers: Containers,
    transfer: MixedItemTransfer,
}

static CAPABILITIES: std::sync::OnceLock<Capabilities> = std::sync::OnceLock::new();

#[derive(Clone, Copy)]
struct UpgradeTick {
    slot: usize,
    hopper: Hopper,
    next: u64,
}

struct Site {
    upgrades: Vec<UpgradeTick>,
}

type Sites = HashMap<usize, HashMap<Pos, Site>>;
static SITES: LazyLock<Mutex<Sites>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_external_nbt_events()?;
    let _ = CAPABILITIES.set(Capabilities {
        containers: containers::require()?,
        transfer: containers::require_mixed_item_transfer()?,
    });
    Ok(())
}

fn installed(stack: &Compound) -> Option<Hopper> {
    let hopper = kind(filters::item_id(stack)?)?;
    let enabled =
        !filters::settings(stack).is_some_and(|data| data.get("enabled") == Some(&Value::Byte(0)));
    enabled.then_some(hopper)
}

pub(crate) fn changed(world: World<'_>, position: Pos) {
    let Some(container) = Container::load(world, position) else {
        remove(world, position);
        return;
    };
    if container.position != position {
        remove(world, position);
    }
    let Some(inventory) = container.inventory() else {
        return;
    };
    let Some(slots) =
        stack_upgrades::read_slots(inventory.entity_data(), container.storage.upgrade_slots)
    else {
        return;
    };
    let Ok(mut all) = SITES.lock() else { return };
    let sites = all.entry(world.id()).or_default();
    let old = sites.remove(&container.position);
    let upgrades: Vec<_> = slots
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let hopper = installed(stack.as_ref()?)?;
            let next = old
                .as_ref()
                .and_then(|site| {
                    site.upgrades
                        .iter()
                        .find(|tick| tick.slot == slot && tick.hopper == hopper)
                })
                .map_or(0, |old| old.next);
            Some(UpgradeTick { slot, hopper, next })
        })
        .collect();
    if !upgrades.is_empty() {
        sites.insert(container.position, Site { upgrades });
    }
}

fn remove(world: World<'_>, position: Pos) {
    if let Ok(mut all) = SITES.lock()
        && let Some(sites) = all.get_mut(&world.id())
    {
        sites.remove(&position);
    }
}

pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        match event.reason {
            content::UNLOADED => remove(world, event.position),
            content::LOADED
            | content::STATE_CHANGED
            | content::MOVED_STATE_CHANGED
            | content::EXTERNAL_NBT_CHANGED => changed(world, event.position),
            _ => {}
        }
    }
    let due = {
        let Ok(mut all) = SITES.lock() else { return };
        let Some(sites) = all.get_mut(&world.id()) else {
            return;
        };
        let mut due = Vec::new();
        for (&position, site) in sites.iter_mut() {
            for upgrade in &mut site.upgrades {
                if upgrade.next <= now {
                    upgrade.next = now.saturating_add(upgrade.hopper.interval);
                    due.push((position, *upgrade));
                }
            }
        }
        due
    };
    for (position, upgrade) in due {
        if !run(world, position, upgrade) {
            changed(world, position);
        }
    }
}

fn run(world: World<'_>, position: Pos, upgrade: UpgradeTick) -> bool {
    let Some(container) = Container::load(world, position) else {
        return false;
    };
    let Some(inventory) = container.inventory() else {
        return false;
    };
    let Some(stack) =
        stack_upgrades::read_slots(inventory.entity_data(), container.storage.upgrade_slots)
            .and_then(|slots| slots.into_iter().nth(upgrade.slot).flatten())
    else {
        return false;
    };
    if installed(&stack) != Some(upgrade.hopper) {
        return false;
    }
    let Some(direction) = limited::Direction::read(container.snapshot.state) else {
        return false;
    };
    let (bottom, top) = direction.bottom_top();
    let positions = std::iter::once(position).chain(container.other.as_ref().map(|(pos, _)| *pos));
    for pos in positions.clone() {
        if let Some(target) = adjacent(pos, bottom)
            && transfer(
                world,
                position,
                target,
                bottom ^ 1,
                upgrade.hopper.limit,
                true,
            )
        {
            break;
        }
    }
    for pos in positions {
        if let Some(source) = adjacent(pos, top)
            && transfer(
                world,
                position,
                source,
                top ^ 1,
                upgrade.hopper.limit,
                false,
            )
        {
            break;
        }
    }
    true
}

fn adjacent(pos: Pos, face: u8) -> Option<Pos> {
    let [x, y, z] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    })
}

fn transfer(
    world: World<'_>,
    storage: Pos,
    vanilla: Pos,
    face: u8,
    limit: u32,
    push: bool,
) -> bool {
    let Some(api) = CAPABILITIES.get() else {
        return false;
    };
    let Some(container) = Container::load(world, storage) else {
        return false;
    };
    let Some(inventory) = container.inventory() else {
        return false;
    };
    let Some(target) = api.containers.at(world, vanilla, face) else {
        return false;
    };
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[vanilla], &mut state) || state[0] == content::UNLOADED_STATE {
        return false;
    }
    let Some(transfer) = (if push {
        plan_push(&target, &inventory, limit)
    } else {
        plan_pull(&target, container.storage, &inventory, limit)
    }) else {
        return false;
    };
    automation::persist_inventory(
        world,
        &container,
        transfer.inventory,
        transfer.storage_slot,
        |inventory| {
            container.commit_with(inventory, |participants| {
                api.transfer.compare(
                    &target,
                    transfer.native_slot,
                    state[0],
                    &transfer.expected,
                    &transfer.moved,
                    push,
                    participants,
                )
            })
        },
    ) == Some(true)
}

struct Transfer {
    native_slot: u32,
    storage_slot: usize,
    expected: Vec<u8>,
    moved: Vec<u8>,
    inventory: Inventory,
}

fn plan_push(
    target: &containers::Container<'_>,
    inventory: &Inventory,
    limit: u32,
) -> Option<Transfer> {
    let stack_api = API.get()?.stacks;
    let slots = target.slots()?;
    for source in inventory.occupied() {
        let (count, template) = inventory.preview(source as usize)?;
        let offered = count.min(limit);
        let bytes = limited::remainder(&template, offered as i32)?;
        for slot in 0..slots {
            let Some(remainder) = target.insert(slot, &bytes, true) else {
                continue;
            };
            let left = if remainder.is_empty() {
                0
            } else {
                stack_api.info(&remainder)?.count
            };
            let accepted = offered.checked_sub(left)?;
            if accepted != 0 {
                let mut shadow = inventory.clone();
                let expected = shadow.take(source as usize, accepted, None)?;
                let moved = shadow.take(source as usize, accepted, Some(&expected))?;
                let mut native: Compound = fastnbt::from_bytes(&moved).ok()?;
                // Digital storage omits empty patches. Native transactions compare serialized stacks exactly.
                native
                    .entry("components".into())
                    .or_insert_with(|| Value::Compound(Compound::new()));
                let moved = fastnbt::to_bytes(&native).ok()?;
                return Some(Transfer {
                    native_slot: slot,
                    storage_slot: source as usize,
                    expected: target.stack(slot).unwrap_or_default(),
                    moved,
                    inventory: shadow,
                });
            }
        }
    }
    None
}

fn plan_pull(
    source: &containers::Container<'_>,
    storage: &Storage,
    inventory: &Inventory,
    limit: u32,
) -> Option<Transfer> {
    let stack_api = API.get()?.stacks;
    let base = stack_upgrades::base_limit(storage, inventory.entity_data());
    for slot in 0..source.slots()? {
        let Some(expected) = source.stack(slot) else {
            continue;
        };
        let Some(offered) = source.extract(slot, limit, true) else {
            continue;
        };
        let Some(info) = stack_api.info(&offered) else {
            continue;
        };
        if !shulkers::accepts(storage, &offered) {
            continue;
        }
        let max = stack_limit(base, &offered, info.max_count);
        for count in (1..=info.count.min(limit)).rev() {
            let moved = limited::remainder(&offered, count as i32)?;
            let mut shadow = inventory.clone();
            if let Some(storage_slot) = shadow.insert(&moved, max) {
                return Some(Transfer {
                    native_slot: slot,
                    storage_slot,
                    expected,
                    moved,
                    inventory: shadow,
                });
            }
        }
    }
    None
}

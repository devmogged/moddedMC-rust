use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    multi_entity_cas::{self, Participant},
};

use crate::{
    controller,
    double_chests::Container,
    inventory::{Compound, Inventory},
    storage_tool::Mode,
    tanks,
};

const LOCKED: &str = "locked";
const MEMORY: &str = "lockedSlots";
const SHOW_LOCK: &str = "showLock";
const SHOW_COUNTS: &str = "showCounts";
const SHOW_FILL_LEVELS: &str = "showFillLevels";
const SHOW_UPGRADES: &str = "showUpgrades";
const SHOW_TIER: &str = "showTier";

pub(crate) fn is_locked(data: &Compound) -> bool {
    matches!(data.get(LOCKED), Some(Value::Byte(value)) if *value != 0)
}

pub(crate) fn shows_lock(data: &Compound) -> bool {
    is_locked(data) && !matches!(data.get(SHOW_LOCK), Some(Value::Byte(0)))
}

pub(crate) fn preserves_settings(data: &Compound) -> bool {
    is_locked(data) || matches!(data.get(SHOW_LOCK), Some(Value::Byte(0))) || !shows_tier(data)
}

pub(crate) fn reserves_slots(data: &Compound) -> bool {
    saved_slots(data).is_some()
}

pub(crate) fn shows_counts(data: &Compound) -> bool {
    !matches!(data.get(SHOW_COUNTS), Some(Value::Byte(0)))
}

pub(crate) fn shows_fill_levels(data: &Compound) -> bool {
    matches!(data.get(SHOW_FILL_LEVELS), Some(Value::Byte(value)) if *value != 0)
}

pub(crate) fn shows_upgrades(data: &Compound) -> bool {
    matches!(data.get(SHOW_UPGRADES), Some(Value::Byte(value)) if *value != 0)
}

pub(crate) fn shows_tier(data: &Compound) -> bool {
    !matches!(data.get(SHOW_TIER), Some(Value::Byte(0)))
}

pub(crate) fn set_tier(data: &mut Compound, visible: bool) {
    if visible {
        data.remove(SHOW_TIER);
    } else {
        data.insert(SHOW_TIER.into(), Value::Byte(0));
    }
}

pub(crate) fn sync_upgrade_visibility(target: &mut Compound, primary: &Compound) -> bool {
    let next = shows_upgrades(primary);
    if shows_upgrades(target) == next {
        return false;
    }
    target.insert(SHOW_UPGRADES.into(), Value::Byte(i8::from(next)));
    true
}

fn saved_slots(data: &Compound) -> Option<&Compound> {
    let Value::Compound(slots) = data.get(MEMORY)? else {
        return None;
    };
    Some(slots)
}

pub(crate) fn reserved(data: &Compound, slot: usize) -> Option<&str> {
    let Some(Value::String(id)) = saved_slots(data)?.get(&slot.to_string()) else {
        return None;
    };
    Some(id)
}

pub(crate) fn reserves_item(data: &Compound, id: &str) -> bool {
    saved_slots(data).is_some_and(|slots| {
        slots
            .values()
            .any(|value| matches!(value, Value::String(saved) if saved == id))
    })
}

pub(crate) fn remember(data: &mut Compound, slot: usize, stack: &Compound) {
    if !is_locked(data) {
        return;
    }
    if let Some(Value::Compound(slots)) = data.get_mut(MEMORY)
        && let Some(Value::String(id)) = stack.get("id")
    {
        slots
            .entry(slot.to_string())
            .or_insert_with(|| Value::String(id.clone()));
    }
}

pub(crate) fn remembered_visual(data: &Compound, slot: usize) -> Option<(u32, Vec<u8>)> {
    let id = reserved(data, slot)?;
    let stack = Compound::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(1)),
    ]);
    Some((0, fastnbt::to_bytes(&stack).ok()?))
}

pub(crate) fn apply(
    world: World<'_>,
    position: Pos,
    snapshot: &EntitySnapshot,
    mode: Mode,
) -> Option<bool> {
    if !matches!(
        mode,
        Mode::Lock
            | Mode::LockDisplay
            | Mode::CountDisplay
            | Mode::FillLevelDisplay
            | Mode::UpgradesDisplay
            | Mode::TierDisplay
    ) {
        return None;
    }
    if controller::is_controller(snapshot.state) {
        let mut distinct = std::collections::HashSet::new();
        let candidates = controller::network(world, position, &snapshot.nbt)
            .into_iter()
            .filter_map(|pos| LockTarget::read(world, pos, world.entity_snapshot(pos)?))
            .filter(|target| distinct.insert(target.position()))
            .filter_map(|storage| Some((storage.value(mode, true)?, storage)))
            .collect::<Vec<_>>();
        let target = candidates.iter().any(|(current, _)| !current);
        let mut success = true;
        for (current, storage) in candidates {
            if current != target {
                success &= storage.update(world, mode, target).unwrap_or(false);
            }
        }
        return Some(success);
    }
    let storage = LockTarget::read(world, position, snapshot.clone())?;
    let current = storage.value(mode, false)?;
    storage.update(world, mode, !current)
}

enum LockTarget {
    Items(Container, Inventory),
    Tank(Pos, EntitySnapshot, Compound),
}

impl LockTarget {
    fn position(&self) -> Pos {
        match self {
            Self::Items(container, _) => container.position,
            Self::Tank(position, _, _) => *position,
        }
    }

    fn read(world: World<'_>, position: Pos, snapshot: EntitySnapshot) -> Option<Self> {
        if tanks::is_state(snapshot.state) {
            let (position, snapshot, data) = tanks::canonical(world, position)?;
            return Some(Self::Tank(position, snapshot, data));
        }
        let container = Container::from_snapshot(world, position, snapshot)?;
        let inventory = container.inventory()?;
        Some(Self::Items(container, inventory))
    }

    fn value(&self, mode: Mode, network: bool) -> Option<bool> {
        if mode == Mode::TierDisplay {
            return match self {
                Self::Tank(_, _, data) => Some(shows_tier(data)),
                Self::Items(container, inventory)
                    if crate::tier_visual::supports(container.storage) =>
                {
                    Some(shows_tier(inventory.entity_data()))
                }
                Self::Items(..) => None,
            };
        }
        if mode == Mode::UpgradesDisplay {
            return match self {
                Self::Items(_, inventory) => Some(shows_upgrades(inventory.entity_data())),
                Self::Tank(_, _, data) => Some(shows_upgrades(data)),
            };
        }
        let (data, limited) = match self {
            Self::Items(container, inventory) => {
                (inventory.entity_data(), container.storage.is_limited())
            }
            Self::Tank(_, _, data) => (data, false),
        };
        value(data, limited, mode, network)
    }

    fn update(self, world: World<'_>, mode: Mode, next: bool) -> Option<bool> {
        match self {
            Self::Items(container, inventory) => update(world, &container, inventory, mode, next),
            Self::Tank(position, snapshot, mut data) => {
                if mode == Mode::TierDisplay {
                    return tanks::set_tier_visibility(world, position, next);
                }
                flag(&mut data, mode, next)?;
                let saved = fastnbt::to_bytes(&data).ok()?;
                let success = world.compare_entity(position, &snapshot, &saved);
                if success {
                    crate::lock_visual::refresh(world, position);
                    if mode == Mode::UpgradesDisplay {
                        crate::upgrade_visual::refresh(world, position);
                    }
                }
                Some(success)
            }
        }
    }
}

fn value(data: &Compound, limited: bool, mode: Mode, network: bool) -> Option<bool> {
    match mode {
        Mode::Lock => Some(is_locked(data)),
        Mode::CountDisplay if limited => Some(shows_counts(data)),
        Mode::FillLevelDisplay if limited => Some(shows_fill_levels(data)),
        Mode::LockDisplay if !network || is_locked(data) => {
            Some(!matches!(data.get(SHOW_LOCK), Some(Value::Byte(0))))
        }
        _ => None,
    }
}

fn flag(data: &mut Compound, mode: Mode, next: bool) -> Option<()> {
    if mode == Mode::TierDisplay {
        set_tier(data, next);
        return Some(());
    }
    let key = match mode {
        Mode::Lock => LOCKED,
        Mode::CountDisplay => SHOW_COUNTS,
        Mode::FillLevelDisplay => SHOW_FILL_LEVELS,
        Mode::LockDisplay => SHOW_LOCK,
        Mode::UpgradesDisplay => SHOW_UPGRADES,
        _ => return None,
    };
    data.insert(key.into(), Value::Byte(i8::from(next)));
    Some(())
}

fn update(
    world: World<'_>,
    container: &Container,
    mut inventory: Inventory,
    mode: Mode,
    next: bool,
) -> Option<bool> {
    flag(inventory.entity_data_mut(), mode, next)?;
    if mode == Mode::Lock && container.storage.is_limited() {
        if next {
            inventory
                .entity_data_mut()
                .insert(MEMORY.into(), Value::Compound(Compound::new()));
            for slot in 0..container.slots() {
                if let Some((_, bytes)) = inventory.preview(slot) {
                    let stack = fastnbt::from_bytes(&bytes).ok()?;
                    remember(inventory.entity_data_mut(), slot, &stack);
                }
            }
        } else {
            inventory.entity_data_mut().remove(MEMORY);
        }
    }
    let success = if let Some((other_pos, other)) = &container.other {
        inventory.grow(container.storage.slots);
        let main = inventory.encode()?;
        let mut neighbor: Compound = fastnbt::from_bytes(&other.nbt).ok()?;
        flag(&mut neighbor, mode, next)?;
        let neighbor = fastnbt::to_bytes(&neighbor).ok()?;
        multi_entity_cas::require().ok()?.compare(
            world,
            &[
                Participant {
                    position: container.position,
                    expected: &container.snapshot,
                    replacement: &main,
                },
                Participant {
                    position: *other_pos,
                    expected: other,
                    replacement: &neighbor,
                },
            ],
        )
    } else {
        let bytes = inventory.encode()?;
        world.compare_entity(container.position, &container.snapshot, &bytes)
    };
    if success {
        if mode == Mode::TierDisplay {
            crate::tier_visual::refresh(world, container.position);
            if let Some((other, _)) = &container.other {
                crate::tier_visual::refresh(world, *other);
            }
        }
        crate::lock_visual::refresh(world, container.position);
        if mode == Mode::UpgradesDisplay {
            crate::upgrade_visual::refresh(world, container.position);
        }
        if let Some((other, _)) = &container.other {
            crate::lock_visual::refresh(world, *other);
        }
        if container.storage.is_limited() {
            crate::limited_visual::changed(world, container.position);
        }
    }
    Some(success)
}

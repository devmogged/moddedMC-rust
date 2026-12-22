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

/// These belong to the placed StorageBlockEntity, not to the shared items.
/// A lock read through one endpoint must never transfer its policy to another.
pub(crate) fn copy_shell_settings(source: &Compound, target: &mut Compound) {
    for key in [
        LOCKED,
        MEMORY,
        SHOW_LOCK,
        SHOW_COUNTS,
        SHOW_FILL_LEVELS,
        SHOW_UPGRADES,
        SHOW_TIER,
    ] {
        if let Some(value) = source.get(key) {
            target.insert(key.into(), value.clone());
        } else {
            target.remove(key);
        }
    }
}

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

fn reservation(data: &Compound, slot: usize) -> Option<&Value> {
    saved_slots(data)?.get(&slot.to_string())
}

fn remembered_id(value: &Value) -> Option<&str> {
    match value {
        Value::String(id) => Some(id),
        Value::Compound(stack) => crate::filters::item_id(stack),
        _ => None,
    }
}

pub(crate) fn reserved(data: &Compound, slot: usize) -> Option<&str> {
    remembered_id(reservation(data, slot)?)
}

pub(crate) fn matches_reserved(data: &Compound, slot: usize, offered: &Compound) -> bool {
    match reservation(data, slot) {
        Some(Value::String(id)) => crate::filters::item_id(offered) == Some(id.as_str()),
        Some(Value::Compound(sample)) => {
            crate::filters::item_id(sample).is_some()
                && sample.len() - usize::from(sample.contains_key("count"))
                    == offered.len() - usize::from(offered.contains_key("count"))
                && sample
                    .iter()
                    .all(|(key, val)| key == "count" || offered.get(key) == Some(val))
        }
        _ => false,
    }
}

pub(crate) fn reserves_item(data: &Compound, id: &str) -> bool {
    saved_slots(data)
        .is_some_and(|slots| slots.values().any(|value| remembered_id(value) == Some(id)))
}

pub(crate) fn remember(data: &mut Compound, slot: usize, stack: &Compound) {
    if !is_locked(data) {
        return;
    }
    if let Some(Value::Compound(slots)) = data.get_mut(MEMORY)
        && crate::filters::item_id(stack).is_some()
    {
        slots.entry(slot.to_string()).or_insert_with(|| {
            let mut sample = stack.clone();
            crate::inventory::normalize(&mut sample);
            sample.insert("count".into(), Value::Int(1));
            Value::Compound(sample)
        });
    }
}

pub(crate) fn remembered_visual(data: &Compound, slot: usize) -> Option<(u32, Vec<u8>)> {
    let mut stack = match reservation(data, slot)? {
        Value::String(id) => Compound::from([("id".into(), Value::String(id.clone()))]),
        Value::Compound(sample) if crate::filters::item_id(sample).is_some() => sample.clone(),
        _ => return None,
    };
    stack.insert("count".into(), Value::Int(1));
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
                success &= storage
                    .update(world, mode, target, Some((position, snapshot)))
                    .unwrap_or(false);
            }
        }
        return Some(success);
    }
    let storage = LockTarget::read(world, position, snapshot.clone())?;
    let current = storage.value(mode, false)?;
    storage.update(world, mode, !current, None)
}

enum LockTarget {
    Items(Container, Inventory),
    Tank(Pos, EntitySnapshot, Compound),
    LinkedTank(Pos, EntitySnapshot, Compound),
}

impl LockTarget {
    fn position(&self) -> Pos {
        match self {
            Self::Items(container, _) => container.position,
            Self::Tank(position, _, _) | Self::LinkedTank(position, ..) => *position,
        }
    }

    fn read(world: World<'_>, position: Pos, snapshot: EntitySnapshot) -> Option<Self> {
        if tanks::is_state(snapshot.state) {
            if crate::linked_storage::FluidView::load(world, position, &snapshot.nbt).is_some() {
                let raw = fastnbt::from_bytes(&snapshot.nbt).ok()?;
                return Some(Self::LinkedTank(position, snapshot, raw));
            }
            let (position, snapshot, data) = tanks::canonical(world, position)?;
            return Some(Self::Tank(position, snapshot, data));
        }
        let container = Container::from_snapshot(world, position, snapshot)?;
        let inventory = container.inventory()?;
        if crate::compression::floor::access(container.storage, inventory.entity_data())
            != crate::compression::floor::Access::Ordinary
        {
            return None;
        }
        Some(Self::Items(container, inventory))
    }

    fn value(&self, mode: Mode, network: bool) -> Option<bool> {
        if let Self::LinkedTank(_, _, data) = self {
            // The physical Tank stores its own lock. Only the primary copies
            // it to the canonical fluid host in updatePrimaryHostDescriptor.
            return (mode == Mode::Lock).then(|| is_locked(data));
        }
        if mode == Mode::TierDisplay {
            return match self {
                Self::Tank(_, _, data) | Self::LinkedTank(_, _, data) => Some(shows_tier(data)),
                Self::Items(_, inventory) => Some(shows_tier(inventory.entity_data())),
            };
        }
        if mode == Mode::UpgradesDisplay {
            return match self {
                Self::Items(_, inventory) => Some(shows_upgrades(inventory.entity_data())),
                Self::Tank(_, _, data) | Self::LinkedTank(_, _, data) => Some(shows_upgrades(data)),
            };
        }
        let (data, limited) = match self {
            Self::Items(container, inventory) => {
                (inventory.entity_data(), container.storage.is_limited())
            }
            Self::Tank(_, _, data) | Self::LinkedTank(_, _, data) => (data, false),
        };
        value(data, limited, mode, network)
    }

    fn update(
        self,
        world: World<'_>,
        mode: Mode,
        next: bool,
        controller: Option<(Pos, &EntitySnapshot)>,
    ) -> Option<bool> {
        match self {
            Self::Items(container, inventory) => {
                update(world, &container, inventory, mode, next, controller)
            }
            Self::LinkedTank(position, snapshot, mut shell) => {
                if mode != Mode::Lock {
                    return None;
                }
                // Another physical Tank in the same Controller operation may
                // have just updated the shared descriptor. Keep its new fluid
                // and prove this member against the actual archive on write.
                let mut bank =
                    crate::linked_storage::FluidView::load(world, position, &snapshot.nbt)?;
                flag(&mut shell, mode, next)?;
                let physical = fastnbt::to_bytes(&shell).ok()?;
                let after = if bank.is_primary() {
                    let mut canonical: Compound = fastnbt::from_bytes(bank.data()).ok()?;
                    flag(&mut canonical, mode, next)?;
                    Some(bank.stage(fastnbt::to_bytes(&canonical).ok()?)?)
                } else {
                    None
                };
                let mut cells = vec![moddedmc_api::multi_entity_cas::Participant {
                    position,
                    expected: &snapshot,
                    replacement: &physical,
                }];
                if let Some((position, cell)) = controller {
                    cells.push(moddedmc_api::multi_entity_cas::Participant {
                        position,
                        expected: cell,
                        replacement: &cell.nbt,
                    });
                }
                let committed = match after {
                    Some(after) => moddedmc_api::multi_entity_cas::require_archive()
                        .ok()?
                        .compare_archive(world, &cells, bank.edit(&after)),
                    // The secondary owns only the physical lock badge: it must
                    // never write or duplicate the shared primary descriptor.
                    None => moddedmc_api::multi_entity_cas::require()
                        .ok()?
                        .compare(world, &cells),
                };
                if committed {
                    crate::lock_visual::refresh(world, position);
                    bank.refresh(world);
                }
                Some(committed)
            }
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
    controller: Option<(Pos, &EntitySnapshot)>,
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
    let success = if let Some(bank) = container.shared_bank() {
        let shell = |cell: &EntitySnapshot| -> Option<Vec<u8>> {
            let mut physical: Compound = fastnbt::from_bytes(&cell.nbt).ok()?;
            flag(&mut physical, mode, next)?;
            if mode == Mode::Lock && container.storage.is_limited() {
                if let Some(memory) = inventory.entity_data().get(MEMORY) {
                    physical.insert(MEMORY.into(), memory.clone());
                } else {
                    physical.remove(MEMORY);
                }
            }
            fastnbt::to_bytes(&physical).ok()
        };
        let primary = shell(&container.snapshot)?;
        let side = match &container.other {
            Some((_, cell)) => Some(shell(cell)?),
            None => None,
        };
        bank.edit_shells(world, container, &primary, side.as_deref(), controller)?
    } else if let Some((other_pos, other)) = &container.other {
        inventory.grow(container.primary_slots());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_memory_keeps_components_after_the_last_item_and_reads_legacy_ids() {
        let stack = |marker, count| {
            Compound::from([
                ("id".into(), Value::String("minecraft:stone".into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:custom_data".into(),
                        Value::Compound(Compound::from([("Marker".into(), Value::Int(marker))])),
                    )])),
                ),
            ])
        };
        let mut data = Compound::from([
            (LOCKED.into(), Value::Byte(1)),
            (
                MEMORY.into(),
                Value::Compound(Compound::from([(
                    "1".into(),
                    Value::String("minecraft:stone".into()),
                )])),
            ),
        ]);
        remember(&mut data, 0, &stack(7, 12));
        let cold: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&data).unwrap()).unwrap();
        assert!(matches_reserved(&cold, 0, &stack(7, 1)));
        assert!(!matches_reserved(&cold, 0, &stack(8, 1)));
        assert!(matches_reserved(&cold, 1, &stack(8, 1)));
        let (_, ghost) = remembered_visual(&cold, 0).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Compound>(&ghost).unwrap(),
            stack(7, 1)
        );
    }
}

//! Read-only compatibility for a newer layout. Never turn it into an old
//! single partition, issue a recipe quote, or create the newer layout here.
use super::{
    BANK_SIZE, Compound, PHYSICAL_MODE, Value, is_upgrade, layout_compatible_upgrade,
    ordinary_workstation_holder, valid_saved_width,
};
use crate::{blocks::Storage, stack_upgrades, upgrade_slots};

pub(super) const PARTS: &str = "sophisticatedstorage:compression_parts";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Access {
    Ordinary,
    ReadOnly,
    Invalid,
}

pub(crate) fn access(storage: &Storage, data: &Compound) -> Access {
    access_for_capacity(storage, data, historical_capacity(storage, data))
}

pub(super) fn historical_capacity(storage: &Storage, data: &Compound) -> usize {
    let primary = upgrade_slots::inventory_count(storage, data);
    if storage.family == crate::blocks::Family::Chest
        && data.get(super::DOUBLE) == Some(&Value::Byte(1))
        && let Some(Value::Int(capacity)) = data.get(super::PAIRED_CAPACITY)
        && let Ok(capacity) = usize::try_from(*capacity)
        && (primary..=2 * upgrade_slots::MAX_INVENTORY).contains(&capacity)
    {
        // A shortened chest retains only ranges paid in its real old pair.
        return capacity;
    }
    primary
}

pub(super) fn access_for_capacity(storage: &Storage, data: &Compound, capacity: usize) -> Access {
    access_for_capacity_in(storage, data, capacity, false)
}

pub(super) fn access_for_capacity_in(
    storage: &Storage,
    data: &Compound,
    capacity: usize,
    ordinary_workstations: bool,
) -> Access {
    let ordinary_workstations = ordinary_workstations && ordinary_workstation_holder(storage, data);
    if data.get(PHYSICAL_MODE) != Some(&Value::Byte(2)) && !data.contains_key(PARTS) {
        return Access::Ordinary;
    }
    if !storage.is_limited()
        && !crate::linked_storage::is_marked(data)
        && !crate::linked_storage::is_pair_primary(data)
        && !crate::linked_storage::belongs_to_pair(data)
        && data.get(PHYSICAL_MODE) == Some(&Value::Byte(2))
        && !data.contains_key(BANK_SIZE)
        && let Some(slots) = stack_upgrades::read_slots(data, upgrade_slots::count(storage, data))
        && paid_ranges(data, &slots, capacity, ordinary_workstations).is_some()
    {
        Access::ReadOnly
    } else {
        Access::Invalid
    }
}

/// Both natural break callbacks already hold this loaded snapshot. Refusal must not
/// consume a physical cell or run the native drop twice, regardless of the breaker.
pub(crate) fn blocks_break(
    world: moddedmc_api::content::World<'_>,
    position: moddedmc_api::Pos,
    snapshot: &moddedmc_api::content::EntitySnapshot,
) -> bool {
    let Some(storage) = crate::blocks::storage(snapshot.state) else {
        return false;
    };
    let classify = |nbt: &[u8]| {
        fastnbt::from_bytes::<Compound>(nbt)
            .ok()
            .map_or(Access::Ordinary, |d| {
                // This natural break owns the actual ordinary holder's saved
                // physical wrappers, including an admitted workstation.
                let ordinary = ordinary_workstation_holder(storage, &d);
                let capacity = historical_capacity(storage, &d);
                if super::has_mode(&d)
                    && super::has_workstation_upgrades(&d)
                    && (!ordinary || !super::active_for_capacity_in(storage, &d, capacity, true))
                {
                    return Access::Invalid;
                }
                access_for_capacity_in(storage, &d, capacity, ordinary)
            })
    };
    let here = classify(&snapshot.nbt);
    if storage.family != crate::blocks::Family::Chest
        || !crate::double_chests::is_double(snapshot.state)
    {
        return here == Access::Invalid;
    }
    let Some(cells) = crate::double_chests::packing_pair(
        world,
        position,
        crate::packing::is_packed_bytes(&snapshot.nbt),
    ) else {
        return here != Access::Ordinary;
    };
    let [(_, main), (_, side)] = cells.as_slice() else {
        return true;
    };
    let (Ok(main), Ok(side)) = (
        fastnbt::from_bytes::<Compound>(&main.nbt),
        fastnbt::from_bytes::<Compound>(&side.nbt),
    ) else {
        return true;
    };
    if access(storage, &main) == Access::Ordinary && access(storage, &side) == Access::Ordinary {
        return false;
    }
    !super::joined_ranges(storage, &main, &side)
}

pub(super) fn paid_ranges(
    data: &Compound,
    slots: &[Option<Compound>],
    capacity: usize,
    ordinary_workstations: bool,
) -> Option<Vec<(usize, std::ops::Range<usize>)>> {
    // Unlike legacy upgrade lists, the versioned writer always emits an exact Slot
    // and a paid count. Do not infer either from list order or a default count.
    let Value::List(items) = data.get("UpgradeItems")? else {
        return None;
    };
    if !items.iter().all(|item| matches!(item, Value::Compound(item) if matches!(item.get("Slot"),Some(Value::Byte(_))) && item.get("count")==Some(&Value::Int(1)))) {return None;}
    let Value::List(parts) = data.get(PARTS)? else {
        return None;
    };
    if parts.is_empty() || parts.len() > slots.len() || slots.len() > 10 {
        return None;
    }
    let mut owners = 0u16;
    for (index, item) in slots
        .iter()
        .enumerate()
        .filter_map(|(i, v)| Some((i, v.as_ref()?)))
    {
        if item.get("count") != Some(&Value::Int(1))
            || !layout_compatible_upgrade(item, ordinary_workstations)
        {
            return None;
        }
        if is_upgrade(item) {
            owners |= 1 << index;
        }
    }
    let mut ranges: Vec<(usize, std::ops::Range<usize>)> = Vec::with_capacity(parts.len());
    for part in parts {
        let Value::Compound(part) = part else {
            return None;
        };
        let number = |key| match part.get(key)? {
            Value::Int(value) => usize::try_from(*value).ok(),
            _ => None,
        };
        let (owner, first, len) = (
            number("Upgrade")?,
            number("FirstSlot")?,
            valid_saved_width(number("Size")?)?,
        );
        if owner >= slots.len() || owners & (1 << owner) == 0 {
            return None;
        }
        owners &= !(1 << owner);
        let end = first.checked_add(len)?;
        if end > capacity
            || ranges
                .iter()
                .any(|(_, range)| first < range.end && range.start < end)
        {
            return None;
        }
        ranges.push((owner, first..end));
    }
    (owners == 0).then_some(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_dormant_range_needs_a_paid_pair_extent() {
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|storage| storage.id == "sophisticatedstorage:iron_chest")
            .unwrap();
        let primary = upgrade_slots::inventory_count(storage, &Compound::new());
        let first = i32::try_from(primary - 2).unwrap();
        let upgrade = fastnbt::nbt!({"Slot":0i8,"id":super::super::STORAGE_UPGRADE,"count":1i32});
        let part = fastnbt::nbt!({"Upgrade":0i32,"FirstSlot":first,"Size":3i32});
        let mut data = Compound::from([
            (PHYSICAL_MODE.into(), Value::Byte(2)),
            (super::super::DOUBLE.into(), Value::Byte(1)),
            ("UpgradeItems".into(), Value::List(vec![upgrade])),
            (PARTS.into(), Value::List(vec![part])),
        ]);
        assert_eq!(access(storage, &data), Access::Invalid);
        data.insert(
            super::super::PAIRED_CAPACITY.into(),
            Value::Int((2 * primary) as i32),
        );
        assert_eq!(access(storage, &data), Access::ReadOnly);
        assert_eq!(
            access_for_capacity(storage, &data, primary),
            Access::Invalid
        );
        data.insert(super::super::PAIRED_CAPACITY.into(), Value::Int(i32::MAX));
        assert_eq!(access(storage, &data), Access::Invalid);
    }

    #[test]
    fn only_paid_distinct_ranges_may_drop() {
        let storage = crate::blocks::STORAGE
            .iter()
            .find(|s| s.id == "sophisticatedstorage:iron_barrel")
            .unwrap();
        let entry = |owner, first| fastnbt::nbt!({"Upgrade":owner,"FirstSlot":first,"Size":5i32});
        let item = |slot| fastnbt::nbt!({"Slot":Value::Byte(slot),"id":super::super::STORAGE_UPGRADE,"count":1i32});
        let base = Compound::from([
            (PHYSICAL_MODE.into(), Value::Byte(2)),
            ("UpgradeItems".into(), Value::List(vec![item(0), item(1)])),
        ]);
        let check = |entries: Vec<_>| {
            let mut d = base.clone();
            d.insert(PARTS.into(), Value::List(entries));
            access(storage, &d)
        };
        assert_eq!(
            check(vec![entry(1i32, 5i32), entry(0, 0)]),
            Access::ReadOnly
        );
        for bad in [
            vec![entry(0, 0), entry(0, 5)],
            vec![entry(0, 0), entry(1, 4)],
            vec![entry(0, 0)],
            vec![entry(0, 0), entry(1, 179)],
            vec![entry(0, 0), entry(2, 5)],
        ] {
            assert_eq!(check(bad), Access::Invalid);
        }
        for marker in [
            "sophisticatedstorage:shared_bank",
            "sophisticatedstorage:paired_bank",
            "sophisticatedstorage:paired_bank_side",
            BANK_SIZE,
        ] {
            let mut overlapping = base.clone();
            overlapping.insert(
                PARTS.into(),
                Value::List(vec![entry(0i32, 0i32), entry(1, 5)]),
            );
            overlapping.insert(marker.into(), Value::Byte(1));
            assert_eq!(access(storage, &overlapping), Access::Invalid);
        }
        assert_eq!(access(storage, &Compound::new()), Access::Ordinary);
        assert_eq!(
            access(
                storage,
                &Compound::from([(PHYSICAL_MODE.into(), Value::Byte(1))])
            ),
            Access::Ordinary
        );
    }
}

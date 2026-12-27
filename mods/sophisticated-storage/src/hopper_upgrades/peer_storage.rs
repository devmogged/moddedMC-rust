//! Same-owner finite Storage-to-Storage item capability, paid in one cell journal.

use fastnbt::Value;
use moddedmc_api::{Pos, multi_entity_cas};

use super::{
    API, Compound, Container, Inventory, UpgradeTick, World, filters, installed, limited, shulkers,
    stack_limit, stack_upgrades,
};
use crate::{
    blocks::Family, compression, double_chests, infinity, inventory::decode_stack, linked_storage,
    locking, packing, pages, upgrade_slots,
};

/// These endpoint inventories have no hidden processing, projection, or
/// archive state. Ordinary pair upgrades live on the canonical right cell.
fn ordinary_data(data: &Compound, container: &Container, secondary: bool) -> bool {
    if filters::item_id(data) != Some(container.storage.id)
        || !matches!(data.get(packing::PACKED), None | Some(Value::Byte(0)))
        || linked_storage::is_marked(data)
        || linked_storage::is_pair_primary(data)
        || linked_storage::belongs_to_pair(data)
        || compression::has_mode(data)
        || infinity::has(data)
        || !matches!(data.get("locked"), None | Some(Value::Byte(0 | 1)))
        || data.contains_key("lockedSlots")
        || !matches!(
            data.get("sophisticatedstorage:memorySlots"),
            None | Some(Value::Compound(_))
        )
    {
        return false;
    }

    // A pair can be independently locked on either physical shell. Its
    // combined inventory does not merge both lock maps, so hold that case.
    if container.other.is_some() && locking::is_locked(data) {
        return false;
    }

    let configured = upgrade_slots::configured(container.storage);
    let bound = match data.get("storageUpgradeSlots") {
        None => configured,
        Some(Value::Byte(saved)) if *saved >= 0 => configured.max(*saved as usize),
        _ => return false,
    };
    let configured_items = upgrade_slots::configured_inventory(container.storage);
    let cargo_bound = match data.get(upgrade_slots::INVENTORY_KEY) {
        None => configured_items,
        Some(Value::Int(saved)) if (1..=upgrade_slots::MAX_INVENTORY as i32).contains(saved) => {
            configured_items.max(*saved as usize)
        }
        _ => return false,
    };
    // Do not turn legacy/malformed missing counts or out-of-range raw cells
    // into newly paid automation authority by normalizing or growing a list.
    if bound != upgrade_slots::count(container.storage, data)
        || cargo_bound != upgrade_slots::inventory_count(container.storage, data)
    {
        return false;
    }
    if let Some(items) = data.get("Items") {
        let Value::List(items) = items else {
            return false;
        };
        if !items.iter().all(|entry| {
            matches!(entry, Value::Compound(stack)
                if matches!(stack.get("Slot"), Some(Value::Byte(slot))
                    if usize::from(slot.cast_unsigned()) < cargo_bound)
                && matches!(stack.get("count"), Some(Value::Int(count)) if *count > 0)
                && filters::item_id(stack).is_some())
        }) {
            return false;
        }
    }
    match data.get("UpgradeItems") {
        None => true,
        Some(Value::List(list)) => {
            if secondary && !list.is_empty() {
                return false;
            }
            list.iter().all(|entry| {
                let Value::Compound(stack) = entry else {
                    return false;
                };
                matches!(stack.get("Slot"), Some(Value::Byte(slot)) if usize::from(slot.cast_unsigned()) < bound)
                    && stack.get("count") == Some(&Value::Int(1))
                    && (stack_upgrades::factor(stack).is_some()
                        || filters::item_id(stack).is_some_and(|id| {
                            matches!(id, filters::FILTER | filters::ADVANCED_FILTER)
                                || super::kind(id).is_some()
                        }))
            }) && stack_upgrades::read_slots(data, bound).is_some()
        }
        _ => false,
    }
}

fn ordinary(container: &Container) -> bool {
    container.shared_bank_id().is_none()
        && matches!(container.storage.family, Family::Barrel | Family::Chest)
        && !container.storage.is_limited()
        && (container.storage.family != Family::Chest
            || double_chests::is_double(container.snapshot.state) == container.other.is_some())
        && fastnbt::from_bytes::<Compound>(&container.snapshot.nbt)
            .is_ok_and(|data| ordinary_data(&data, container, false))
        && container.other.as_ref().is_none_or(|(_, cell)| {
            fastnbt::from_bytes::<Compound>(&cell.nbt)
                .is_ok_and(|data| ordinary_data(&data, container, true))
        })
}

/// Use the same strict physical holder authority as the ordinary peer path.
/// Only a locked, explicitly remembered, single native target is new here.
pub(crate) fn locked_native_target(container: &Container, inventory: &Inventory) -> bool {
    container.other.is_none()
        && ordinary(container)
        && locking::is_locked(inventory.entity_data())
        && crate::memory::configured(inventory.entity_data())
}

fn disjoint(left: &Container, right: &Container) -> bool {
    left.cell_at(right.position).is_none()
        && right
            .other
            .as_ref()
            .is_none_or(|(pos, _)| left.cell_at(*pos).is_none())
}

fn matches(
    owner: &Inventory,
    peer: &Inventory,
    hopper: super::Hopper,
    config: Option<&Compound>,
    push: bool,
    stack: &Compound,
    id: &str,
) -> bool {
    config.is_none_or(|config| {
        let policy = filters::FilterKind::Contents.resolve(config);
        if push && policy.list == filters::ListMode::Storage {
            // TargetContentsFilterLogic reads actual target contents, not a
            // remembered but absent stock template.
            peer.any_stack(|sample| filters::matches_sample(config, stack, id, sample))
        } else {
            policy.matches_filter(
                hopper.effective_filter_slots(push, config),
                config,
                owner,
                stack,
                id,
            )
        }
    })
}

pub(super) fn transfer(
    world: World<'_>,
    owner: &Container,
    owner_inventory: &Inventory,
    (position, state): (Pos, u32),
    (upgrade, wrapper): (UpgradeTick, &Compound),
    push: bool,
    config: Option<&Compound>,
) -> bool {
    if !ordinary(owner) || !owner.ticks_hopper_upgrade() {
        return false;
    }
    let Some(current) = stack_upgrades::read_slots(
        owner_inventory.entity_data(),
        upgrade_slots::count(owner.storage, owner_inventory.entity_data()),
    ) else {
        return false;
    };
    if current.get(upgrade.slot).and_then(Option::as_ref) != Some(wrapper)
        || installed(wrapper) != Some(upgrade.hopper)
    {
        return false;
    }

    let Some(peer) = Container::load(world, position) else {
        return false;
    };
    if peer.state_at(position) != Some(state) || !ordinary(&peer) || !disjoint(owner, &peer) {
        return false;
    }
    let Some(peer_inventory) = peer.inventory() else {
        return false;
    };
    let (source, source_inventory, target, target_inventory) = if push {
        (owner, owner_inventory, &peer, &peer_inventory)
    } else {
        (&peer, &peer_inventory, owner, owner_inventory)
    };

    let Some(api) = API.get() else {
        return false;
    };
    let base = stack_upgrades::base_limit(target.storage, target_inventory.entity_data());
    for index in 0..source_inventory.capacity() {
        let Some((count, template)) = source_inventory.preview(index) else {
            continue;
        };
        let Some(stack) = decode_stack(&template) else {
            return false;
        };
        let Some(id) = filters::item_id(&stack) else {
            return false;
        };
        if !matches(
            owner_inventory,
            &peer_inventory,
            upgrade.hopper,
            config,
            push,
            &stack,
            id,
        ) || (push && !filters::allows(target_inventory, &template, filters::Transfer::Input))
            || (!push && !filters::allows(source_inventory, &template, filters::Transfer::Output))
            || !shulkers::accepts(target.storage, &template)
        {
            continue;
        }

        let offered = count.min(upgrade.hopper.limit);
        let Some(bytes) = limited::remainder(&template, offered as i32) else {
            return false;
        };
        let Some(info) = api.stacks.info(&template) else {
            continue;
        };
        let limit = stack_limit(base, &template, info.max_count);
        let mut target_after = target_inventory.clone();
        let Some(moved) = target_after.offer_ranked_peer(&bytes, limit, push) else {
            return false;
        };
        if moved == 0 {
            continue;
        }
        if moved > offered {
            return false;
        }
        let Some(expected) = limited::remainder(&template, moved as i32) else {
            return false;
        };
        let mut source_after = source_inventory.clone();
        if source_after.take(index, moved, Some(&expected)).is_none() {
            return false;
        }

        // Merge exact physical preimages, including either untouched half of
        // a pair. Neither image may publish without the other. No managed
        // screen lock is nested across two independent inventories.
        let committed = source.commit_with(source_after, |source_cells| {
            target.commit_with(target_after, |target_cells| {
                let cells: Vec<_> = source_cells
                    .iter()
                    .chain(target_cells)
                    .map(|cell| multi_entity_cas::Participant {
                        position: cell.position,
                        expected: cell.expected,
                        replacement: cell.replacement,
                    })
                    .collect();
                multi_entity_cas::require().is_ok_and(|cas| cas.compare(world, &cells))
            })
        });
        if committed {
            source.update_comparators(world);
            target.update_comparators(world);
            pages::schedule_refresh(world, source.position);
            pages::schedule_refresh(world, target.position);
        }
        // A failed compare may mean another paid transaction changed either
        // view. Wait for the next actual cadence; never retry this stale image.
        return committed;
    }
    false
}

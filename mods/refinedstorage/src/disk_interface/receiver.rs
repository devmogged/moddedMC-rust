//! First guarded default item work through one direct ordinary Receiver.
use super::{ActiveTick, INPUTS, InputResult, Interface};
use crate::{
    Runtime, bridge,
    constructor::Scheduling,
    disk,
    mixed_export::native_stack,
    settings::{self, Compound},
    stack::Stack,
    storage_policy::{self, Redstone, Target},
};
use moddedmc_api::{
    Pos,
    containers::{self, LinkedContentSide},
    content::{EntitySnapshot, World},
    multi_entity_cas::Participant,
};

struct Paid {
    site: Pos,
    before: EntitySnapshot,
    after: Vec<u8>,
    moved: Vec<u8>,
    extract: bool,
}

fn ordinary_interface_policy(state: &Interface) -> bool {
    let policy = &state.policy;
    policy.rate() == 1
        && policy.upgrades.is_empty()
        && policy.redstone == Redstone::Ignore
        && policy.scheduling == Scheduling::Default
        && policy.index == 0
        && !policy.allowlist
        && !policy.fuzzy
        && !policy.fluid_edit
        && !state.fluid_edit
        && policy.filters.iter().all(Option::is_none)
        && policy.fluid_filters.iter().all(Option::is_none)
        && state.fluid_filters.iter().all(Option::is_none)
}

fn ordinary_usage_state(state: &Interface) -> bool {
    // The genuine route stays powered for an empty tray and for the same
    // single paid cartridge in its output. Do not extend FE/status to a
    // nondefault machine or another unsupported cartridge configuration.
    ordinary_interface_policy(state)
        && state.disks.iter().flatten().count() <= 1
        && state.disks.iter().flatten().all(|item| {
            item.count == 1
                && disk::load_cartridge(item).is_some_and(|contents| {
                    !contents.tier.fluid()
                        && !contents.tier.unlimited()
                        && contents.fluids.is_empty()
                })
        })
}

fn ordinary_interface(state: &Interface) -> bool {
    ordinary_usage_state(state)
        && state.disks[..INPUTS].iter().flatten().count() == 1
        && state.disks[INPUTS..].iter().all(Option::is_none)
}

pub(crate) fn ordinary_usage(world: World<'_>, site: Pos) -> bool {
    settings::load::<Interface>(world, site).is_some_and(|state| ordinary_usage_state(&state))
}

pub(crate) fn ordinary_bank(target: &Target) -> bool {
    let policy = &target.policy;
    target.stack_work_item_bank()
        && policy.insert_priority == 0
        && policy.extract_priority == 0
        && !policy.allowlist
        && !policy.fuzzy
        && !policy.fluid_edit
        && policy.filters.iter().all(Option::is_none)
        && policy.fluid_filters.iter().all(Option::is_none)
}

/// The first route only admits one actual vanilla item variant and an
/// empty or exactly matching single-row destination. No differing component,
/// alternate provider, or multiple-row ordering is inferred.
fn selected_row<'a>(
    source: &'a [disk::Record],
    destination: &[disk::Record],
) -> Option<&'a disk::Record> {
    let [entry] = source else {
        return None;
    };
    (entry.count > 0
        && entry.sample.id.starts_with("minecraft:")
        && (destination.is_empty()
            || matches!(
                destination,
                [other] if other.count > 0 && other.sample.same_item(&entry.sample)
            )))
    .then_some(entry)
}

fn plan(
    source: World<'_>,
    stack: &Stack,
    disk: &disk::Disk,
    state: &Interface,
    target: &Target,
) -> Option<InputResult<Paid>> {
    if stack.count != 1 || disk.tier.fluid() || disk.tier.unlimited() || !disk.fluids.is_empty() {
        return None;
    }
    let (bank_before, bank_contents) = target.stack_work_item_snapshot(source)?;
    if !bank_contents.fluids.is_empty() {
        return None;
    }
    let entry = if state.extract {
        selected_row(&bank_contents.items, &disk.items)?
    } else {
        selected_row(&disk.items, &bank_contents.items)?
    };
    let (bank_after, moved) = target.prepare_stack_work_move(
        source,
        &bank_before,
        &bank_before.nbt,
        &entry.sample,
        1,
        !state.extract,
    )?;
    if moved.accepted != 1 || moved.stored != 1 {
        return None;
    }
    let mut cartridge = disk.clone();
    let actual = if state.extract {
        cartridge.insert(&entry.sample, 1)
    } else {
        cartridge.withdraw(&entry.sample, 1)
    };
    if actual != 1 {
        return None;
    }
    let complete = if state.extract {
        // Existing prepare_work also recognizes a full finite cartridge.
        // Exhaustion here is proved by the exact staged single-bank image.
        disk::decode_block(
            &fastnbt::from_bytes::<Compound>(&bank_after).ok()?,
            bank_contents.tier,
        )?
        .items
        .is_empty()
    } else {
        false
    };
    let replacement = disk::replace_cartridge_contents(stack, &cartridge)?;
    let paid = Paid {
        site: target.site,
        before: bank_before,
        after: bank_after,
        moved: native_stack(&entry.sample, 1)?,
        extract: state.extract,
    };
    Some(if complete {
        InputResult::TransferComplete(replacement, paid)
    } else {
        InputResult::Transfer(replacement, paid)
    })
}

pub(crate) fn work(api: Runtime, local: World<'_>, site: Pos, tick: ActiveTick) {
    // A selected foreign positive route may not fall back to the unguarded
    // linked item operation. A zero-move readiness check is not this service.
    let Ok(transfer) = containers::require_linked_content_transfer() else {
        return;
    };
    let _ = bridge::with_receiver_disk_interface(api, local, site, |source, net, link| {
        let (before, replacement, paid) =
            settings::prepare::<Interface, _>(local, site, |state| {
                if !ordinary_interface(state) || !tick.due(state.policy.work_tick_rate()) {
                    return None;
                }
                let targets = storage_policy::targets(api, source, net, !state.extract)?;
                let [target] = targets.as_slice() else {
                    return None;
                };
                if !ordinary_bank(target) {
                    return None;
                }
                state
                    .prepare_work(|stack, disk, state| {
                        plan(source, stack, disk, state, target).unwrap_or(InputResult::Pending)
                    })
                    .flatten()
            })?;
        if before.state != tick.state || before.incarnation != tick.incarnation {
            return None;
        }
        let (receiver, remote) = link.direct_disk_interface_route(
            api,
            local,
            source,
            net,
            (site, &before),
            (paid.site, &paid.before),
        )?;
        let local_guards = [(receiver.0, &receiver.1)];
        let remote_guards = remote
            .each_ref()
            .map(|(position, snapshot)| (*position, snapshot));
        let here = LinkedContentSide {
            world: local,
            storage: Participant {
                position: site,
                expected: &before,
                replacement: &replacement,
            },
            guards: &local_guards,
        };
        let there = LinkedContentSide {
            world: source,
            storage: Participant {
                position: paid.site,
                expected: &paid.before,
                replacement: &paid.after,
            },
            guards: &remote_guards,
        };
        let moved = if paid.extract {
            transfer.compare(there, here, &paid.moved)
        } else {
            transfer.compare(here, there, &paid.moved)
        };
        moved.then_some(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(mark: i32) -> Option<disk::Record> {
        let raw = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:diamond",
            "count": 1i32,
            "components": {"minecraft:custom_data": {"mark": mark}}
        }))
        .ok()?;
        Some(disk::Record {
            sample: Stack::parse(&raw)?,
            count: 2,
        })
    }

    #[test]
    fn direct_receiver_needs_one_exact_selected_variant() -> Result<(), &'static str> {
        let first = marked(1).ok_or("source item")?;
        let second = marked(2).ok_or("different mark")?;
        assert!(selected_row(std::slice::from_ref(&first), &[]).is_some());
        assert!(selected_row(std::slice::from_ref(&first), std::slice::from_ref(&first)).is_some());
        assert!(
            selected_row(std::slice::from_ref(&first), std::slice::from_ref(&second)).is_none()
        );
        assert!(selected_row(&[first.clone(), second], &[]).is_none());
        assert!(selected_row(&[], std::slice::from_ref(&first)).is_none());
        Ok(())
    }

    #[test]
    fn direct_receiver_refuses_extra_cartridges_or_unfenced_policy() -> Result<(), &'static str> {
        let mut state = Interface::default();
        let disk = Stack::of("refinedstorage:1k_storage_disk").ok_or("disk")?;
        assert!(ordinary_usage_state(&state));
        assert!(!ordinary_interface(&state));
        state.disks[0] = Some(disk.clone());
        assert!(ordinary_usage_state(&state));
        assert!(ordinary_interface(&state));
        state.disks[1] = Some(disk.clone());
        assert!(!ordinary_usage_state(&state));
        assert!(!ordinary_interface(&state));
        state.disks[1] = None;
        state.disks[INPUTS] = Some(disk.clone());
        assert!(!ordinary_usage_state(&state));
        assert!(!ordinary_interface(&state));
        state.disks[0] = None;
        assert!(ordinary_usage_state(&state));
        assert!(!ordinary_interface(&state));
        state.disks[INPUTS] = None;
        for id in [
            "refinedstorage:64b_fluid_storage_disk",
            "refinedstorage:creative_storage_disk",
        ] {
            state.disks[0] = Some(Stack::of(id).ok_or("unsupported disk")?);
            assert!(!ordinary_usage_state(&state));
            assert!(!ordinary_interface(&state));
        }
        state.disks[0] = Some(disk);
        state.policy.redstone = Redstone::High;
        assert!(!ordinary_usage_state(&state));
        assert!(!ordinary_interface(&state));
        state.policy.redstone = Redstone::Ignore;
        state.policy.fuzzy = true;
        assert!(!ordinary_usage_state(&state));
        assert!(!ordinary_interface(&state));
        Ok(())
    }
}

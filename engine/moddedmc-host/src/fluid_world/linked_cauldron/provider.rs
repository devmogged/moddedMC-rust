//! A native cauldron and one explicitly opted-in, non-archived sided tank.

use moddedmc_api::abi::{self, WorldRef};
use pumpkin_core::world::World;

use super::{
    CheckedFluidCell, ContentEntitySettlement, LAVA, WATER, adjacent_machine, block_owner,
    block_pos, decode_participant, exact_world_transfer, linked_world_server, owns_block_in_tick,
    unchanged, with_fenced_content, world,
};
use crate::fluid_world::live_provider::{self, ProviderGroup};

pub(super) unsafe extern "C" fn compare(
    local: WorldRef,
    tank: *const abi::LinkedNativeFluidEdit,
    local_guards: *const abi::ContentEntityEdit,
    local_count: usize,
    remote: WorldRef,
    remote_guards: *const abi::ContentEntityEdit,
    remote_count: usize,
    provider: *const abi::FluidProviderEdit,
) -> bool {
    let guards = local_count.saturating_add(remote_count);
    if local_guards.is_null()
        || remote_guards.is_null()
        || local_count == 0
        || remote_count == 0
        || guards >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 1
    {
        return false;
    }
    // SAFETY: these exact descriptors, bounded witness arrays and worlds are lent until return.
    let (Some(native), Some(stock), Some(tank), Some(provider), local_guards, remote_guards) = (unsafe {
        (
            world(local),
            world(remote),
            tank.as_ref(),
            provider.as_ref(),
            std::slice::from_raw_parts(local_guards, local_count),
            std::slice::from_raw_parts(remote_guards, remote_count),
        )
    }) else {
        return false;
    };
    if std::ptr::eq(native, stock) || linked_world_server(native, stock).is_none() {
        return false;
    }
    let (Some(fluid), Some(machine), Some(station)) = (
        matching_resource(tank, provider),
        adjacent_machine(tank.position, tank.face),
        adjacent_machine(provider.position, provider.face),
    ) else {
        return false;
    };
    let (Some(local_guards), Some(remote_guards)) =
        (decode_guards(local_guards), decode_guards(remote_guards))
    else {
        return false;
    };
    let Some(device) = local_guards.iter().find(|cell| cell.position == machine) else {
        return false;
    };
    let Some(owner) = block_owner(device.expected.state.to_block()) else {
        return false;
    };
    if !owns_block_in_tick(local, device.expected.state)
        || !remote_guards.iter().any(|cell| cell.position == station)
        || local_guards
            .iter()
            .chain(&remote_guards)
            .any(|cell| block_owner(cell.expected.state.to_block()) != Some(owner))
    {
        return false;
    }
    let position = block_pos(tank.position);
    let Some(before) = native
        .get_block_state_id_if_loaded(&position)
        .filter(|state| {
            state.as_u32() == tank.expected_state
                && matches!(
                    state.to_block().name,
                    "cauldron" | "water_cauldron" | "lava_cauldron"
                )
        })
    else {
        return false;
    };
    let Some(after) = exact_world_transfer(before, fluid, tank.amount, tank.insert) else {
        return false;
    };
    let cell = CheckedFluidCell {
        position,
        before,
        after,
        guards: &local_guards,
    };
    live_provider::settle_linked(remote, stock, provider, guards + 1, |group| {
        group.owner != owner && settle(native, stock, &cell, remote_guards, group)
    })
}

fn decode_guards(raw: &[abi::ContentEntityEdit]) -> Option<Vec<ContentEntitySettlement>> {
    let guards = raw
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()?;
    guards.iter().all(unchanged).then_some(guards)
}

fn matching_resource(
    tank: &abi::LinkedNativeFluidEdit,
    provider: &abi::FluidProviderEdit,
) -> Option<&'static str> {
    if tank.amount != 1000
        || provider.amount != tank.amount
        || provider.insert == tank.insert
        || provider.components.len != 0
        || tank.fluid.ptr.is_null()
        || provider.fluid.ptr.is_null()
        || !(1..=1024).contains(&tank.fluid.len)
        || provider.fluid.len != tank.fluid.len
    {
        return None;
    }
    // SAFETY: the ABI lends each checked, bounded fluid identifier through the call.
    let (native, foreign) = unsafe { (tank.fluid.bytes(), provider.fluid.bytes()) };
    if native != foreign {
        return None;
    }
    match native {
        b"minecraft:water" => Some(WATER),
        b"minecraft:lava" => Some(LAVA),
        _ => None,
    }
}

fn settle(
    native: &World,
    stock: &World,
    cell: &CheckedFluidCell<'_>,
    remote_guards: Vec<ContentEntitySettlement>,
    mut group: ProviderGroup,
) -> bool {
    if group.archive.is_some() {
        return false;
    }
    let (Some(local_gate), Some(remote_gate)) = (
        native.try_entity_checkpoint(),
        stock.try_entity_checkpoint(),
    ) else {
        return false;
    };
    group.cells.extend(remote_guards);
    let mut published = None;
    let paid = with_fenced_content(
        stock,
        &remote_gate,
        &[],
        &group.cells,
        |_, _, _, _, edits, stock| {
            published = cell.settle(native, &local_gate, edits, stock);
            published.is_some()
        },
    );
    drop((local_gate, remote_gate));
    if paid && let Some(changes) = published {
        for change in changes {
            change.publish(native);
        }
    }
    paid
}

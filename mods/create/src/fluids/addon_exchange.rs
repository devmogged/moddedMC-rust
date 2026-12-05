//! Unsided, guarded fluid-tank exchange for add-on attachments.
use moddedmc_api::{Pos, RegistrationError, Registry, abi, services};

use super::{
    basin_tanks::BasinTanks, cei_drain, flow_runtime::EndpointKind, item_drain,
    network::FluidHandler, pipe_connection::FluidStack, runtime, smart_tank, spout,
    tank::TankInventory, tank_runtime,
};

fn transfer(tank: &mut TankInventory, request: &FluidStack, drain: bool) -> u32 {
    if drain {
        tank.drain(request, false).map_or(0, |stack| stack.amount)
    } else {
        tank.fill(request, false)
    }
}

#[repr(C)]
struct Table {
    size: usize,
    exchange: unsafe extern "C" fn(Pos, Pos, u32, abi::Str, abi::Str, u32, bool, abi::Sink) -> u32,
}

static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    exchange,
};

/// Pure proposal. The caller owns the exact controller snapshot and commits
/// the resulting NBT only after accounting for the transferred amount.
unsafe extern "C" fn exchange(
    attached: Pos,
    owner: Pos,
    state: u32,
    saved: abi::Str,
    fluid: abi::Str,
    amount: u32,
    drain: bool,
    sink: abi::Sink,
) -> u32 {
    std::panic::catch_unwind(|| {
        // SAFETY: the caller lends the fluid identifier and saved NBT for this call.
        let Ok(id) = std::str::from_utf8(unsafe { fluid.bytes() }) else {
            return 0;
        };
        let Some(kind) = runtime::endpoint_kind(state) else {
            return 0;
        };
        let Ok(mut data) = fastnbt::from_bytes(unsafe { saved.bytes() }) else {
            return 0;
        };
        let request = FluidStack {
            id: id.into(),
            amount,
            components: None,
        };
        let moved = if kind == EndpointKind::Tank {
            if tank_runtime::controller_from_tag(&data, owner) != Some(owner) {
                return 0;
            }
            let Some(mut tank) = tank_runtime::from_tag(&data) else {
                return 0;
            };
            if !tank_runtime::contains(owner, &tank, attached) {
                return 0;
            }
            let moved = transfer(&mut tank, &request, drain);
            data = tank_runtime::controller_tag(data, &tank);
            moved
        } else if kind == EndpointKind::Basin {
            if attached != owner {
                return 0;
            }
            let Some(mut tanks) = BasinTanks::load(&data) else {
                return 0;
            };
            let moved = tanks.exchange(&request, drain);
            if moved > 0 {
                tanks.store(&mut data);
            }
            moved
        } else if let EndpointKind::CeiBlaze(heat) = kind {
            if attached != owner {
                return 0;
            }
            super::cei_blaze::exchange(
                &mut data,
                heat,
                &request,
                drain,
                super::cei_blaze::capacity(state),
            )
        } else {
            if attached != owner {
                return 0;
            }
            // Unsided access is distinct from a pipe face. The released item
            // drain capability permits extraction only; CEI's drain and the
            // spout both expose their single tank for unsided access.
            let capacity = match kind {
                EndpointKind::ItemDrain if drain => item_drain::CAPACITY,
                EndpointKind::CeiDrain(_) => cei_drain::CAPACITY,
                EndpointKind::CeiLantern(_) if super::cei_lantern::accepts(id) => {
                    super::cei_lantern::capacity()
                }
                EndpointKind::Spout => spout::TANK_CAPACITY,
                EndpointKind::CeiPrinter => super::cei_printer::capacity(),
                _ => return 0,
            };
            let Some(mut tank) = smart_tank::load(&data, capacity) else {
                return 0;
            };
            let moved = transfer(&mut tank, &request, drain);
            if moved > 0 && !smart_tank::store(&mut data, &tank) {
                return 0;
            }
            moved
        };
        if moved == 0 {
            return 0;
        }
        let Ok(next) = fastnbt::to_bytes(&data) else {
            return 0;
        };
        // SAFETY: the synchronous sink copies the proposed bytes.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&next)) };
        moved
    })
    .unwrap_or(0)
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime service table.
    unsafe {
        services.publish(
            reg,
            "create:unsided_fluid_exchange",
            1,
            (&raw const TABLE).cast(),
        )
    }
}

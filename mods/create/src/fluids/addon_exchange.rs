//! Unsided, guarded fluid-tank exchange for add-on attachments.
use moddedmc_api::{Pos, RegistrationError, Registry, abi, services};

use super::{network::FluidHandler, pipe_connection::FluidStack, tank_runtime};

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
        if !super::runtime::is_tank(state) {
            return 0;
        }
        let Ok(data) = fastnbt::from_bytes(unsafe { saved.bytes() }) else {
            return 0;
        };
        if tank_runtime::controller_from_tag(&data, owner) != Some(owner) {
            return 0;
        }
        let Some(mut tank) = tank_runtime::from_tag(&data) else {
            return 0;
        };
        if !tank_runtime::contains(owner, &tank, attached) {
            return 0;
        }
        let request = FluidStack {
            id: id.into(),
            amount,
            components: None,
        };
        let moved = if drain {
            tank.drain(&request, false).map_or(0, |stack| stack.amount)
        } else {
            tank.fill(&request, false)
        };
        if moved == 0 {
            return 0;
        }
        let Ok(next) = fastnbt::to_bytes(&tank_runtime::controller_tag(data, &tank)) else {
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

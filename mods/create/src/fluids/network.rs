//! FluidNetwork.tick's simulated and executed IFluidHandler transfers.
//! Topology discovery and the persistent world endpoints are provided by the caller.

use super::pipe_connection::FluidStack;
use std::collections::HashMap;

/// The subset of NeoForge IFluidHandler used by Create's FluidNetwork.tick.
/// A host adapter must preserve simulation semantics and fluid components.
pub trait FluidHandler {
    fn tank_count(&self) -> usize;
    fn fluid_in_tank(&self, tank: usize) -> Option<FluidStack>;
    fn drain(&mut self, request: &FluidStack, simulate: bool) -> Option<FluidStack>;
    fn drain_any(&mut self, amount: u32, simulate: bool) -> Option<FluidStack>;
    fn fill(&mut self, offered: &FluidStack, simulate: bool) -> u32;
    /// Identifies the underlying handler, not an adapter or queried face.
    /// All faces of one tank must share this ID for the duration of a tick;
    /// distinct tanks must have distinct IDs. A sided host adapter must
    /// use the underlying controller's identity, not its wrapper address.
    /// [`TankInventory`](super::tank::TankInventory) is the in-process implementation.
    fn handler_identity(&self) -> u64;
}

/// FluidNetwork uses one half of inbound pressure (minimum 1 mB/tick).
pub fn transfer_speed(inbound_pressure: f32) -> u32 {
    (inbound_pressure / 2.0).max(1.0) as u32
}

fn choose_drain(
    source: &mut dyn FluidHandler,
    fluid: &FluidStack,
    amount: u32,
    simulate: bool,
) -> Option<FluidStack> {
    for tank in 0..source.tank_count() {
        let Some(contained) = source.fluid_in_tank(tank) else {
            continue;
        };
        if contained.is_empty() || !contained.same_fluid_same_components(fluid) {
            continue;
        }
        let mut request = contained;
        request.amount = amount;
        if let Some(drained) = source.drain(&request, simulate).filter(|s| !s.is_empty()) {
            return Some(drained);
        }
        break;
    }
    source
        .drain_any(amount, simulate)
        .filter(|s| !s.is_empty() && s.same_fluid_same_components(fluid))
}

/// FluidNetwork.tick's two-phase transfer after the flow graph finds its
/// source and targets. Returns the actual quantity accepted by endpoints.
///
/// As with Java Create, EXECUTE drains the source first and then fills the
/// targets. The caller must keep endpoint access sequential on the server tick.
pub fn transfer_tick(
    source: &mut dyn FluidHandler,
    targets: &mut [&mut dyn FluidHandler],
    flow_fluid: &FluidStack,
    inbound_pressure: f32,
) -> u32 {
    if flow_fluid.is_empty() || targets.is_empty() {
        return 0;
    }
    let mut speed = transfer_speed(inbound_pressure);
    let mut accumulated_fill = HashMap::<u64, u32>::new();
    let mut accepted = 0u32;

    for simulate in [true, false] {
        let Some(mut transfer) = choose_drain(source, flow_fluid, speed, simulate) else {
            return accepted;
        };
        if simulate {
            speed = transfer.amount;
        }
        let mut available: Vec<usize> = (0..targets.len()).collect();

        while !available.is_empty() && transfer.amount > 0 {
            let divided = transfer.amount / available.len() as u32;
            let mut remainder = transfer.amount % available.len() as u32;
            let mut still_available = Vec::with_capacity(available.len());

            for &index in &available {
                if transfer.amount == 0 {
                    break;
                }
                let mut to_transfer = divided;
                if remainder > 0 {
                    to_transfer += 1;
                    remainder -= 1;
                }

                let handler_identity = targets[index].handler_identity();
                let previously_filled = *accumulated_fill.get(&handler_identity).unwrap_or(&0);
                let simulated_amount = if simulate {
                    to_transfer.saturating_add(previously_filled)
                } else {
                    to_transfer
                };
                let mut divided_stack = transfer.clone();
                divided_stack.amount = simulated_amount;
                let raw_fill = targets[index]
                    .fill(&divided_stack, simulate)
                    .min(simulated_amount);
                let filled = if simulate {
                    accumulated_fill.insert(handler_identity, raw_fill.max(previously_filled));
                    raw_fill.saturating_sub(previously_filled).min(to_transfer)
                } else {
                    raw_fill
                };
                transfer.amount = transfer.amount.saturating_sub(filled);
                if !simulate {
                    accepted += filled;
                }

                if filled >= simulated_amount {
                    still_available.push(index);
                }
            }
            available = still_available;
        }
        speed = speed.saturating_sub(transfer.amount);
    }

    accepted
}

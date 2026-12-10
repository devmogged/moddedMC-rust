//! Fluid source resolution from Create 6.0.10 PipeConnection and FlowSource.

use super::network::FluidHandler;
use super::pipe_connection::{FluidStack, PipeConnection};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    OpenEnd,
    FluidHandler,
    OtherPipe,
    Blocked,
}

/// PipeConnection.determineSource chooses the first applicable source type.
/// An unloaded neighbor cannot be a source yet; querying it must not load it.
pub fn determine_source(
    neighbor_loaded: bool,
    open_end: bool,
    has_fluid_handler: bool,
    has_transport: bool,
) -> Option<SourceKind> {
    if !neighbor_loaded {
        return None;
    }
    if open_end {
        Some(SourceKind::OpenEnd)
    } else if has_fluid_handler {
        Some(SourceKind::FluidHandler)
    } else if has_transport {
        Some(SourceKind::OtherPipe)
    } else {
        Some(SourceKind::Blocked)
    }
}

/// FlowSource.provideFluid: prefer a simulated one-mB generic drain; only if
/// the extraction predicate rejects it inspect each fluid tank in order.
/// Predicate decisions on an empty generic drain matter: Java returns it.
pub fn provide_fluid_from_handler(
    handler: &mut dyn FluidHandler,
    predicate: impl Fn(&FluidStack) -> bool,
) -> Option<FluidStack> {
    let immediate = handler.drain_any(1, true);
    let empty = FluidStack {
        id: String::new(),
        amount: 0,
        components: None,
    };
    if predicate(immediate.as_ref().unwrap_or(&empty)) {
        return immediate.filter(|fluid| !fluid.is_empty());
    }

    for tank in 0..handler.tank_count() {
        let Some(contained) = handler.fluid_in_tank(tank) else {
            continue;
        };
        if contained.is_empty() || !predicate(&contained) {
            continue;
        }
        let mut request = contained;
        request.amount = 1;
        return handler
            .drain(&request, true)
            .filter(|fluid| !fluid.is_empty());
    }
    None
}

/// FlowSource.OtherPipe.provideFluid uses the neighbor's outward completed
/// flow, and then applies the requesting pipe's extraction predicate.
pub fn provide_from_other_pipe(
    outward: Option<&PipeConnection>,
    predicate: impl Fn(&FluidStack) -> bool,
) -> Option<FluidStack> {
    outward
        .and_then(PipeConnection::provide_outbound_flow)
        .filter(|fluid| !fluid.is_empty() && predicate(fluid))
        .cloned()
}

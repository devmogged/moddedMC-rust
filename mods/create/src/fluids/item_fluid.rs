use fastnbt::Value;
use moddedmc_api::services::item_fluid::{self, Fluid};

use super::pipe_connection::FluidStack;
use crate::processing_recipes::item_id;

pub(super) fn supported(item: &Value) -> bool {
    let Some(container) = item_id(item).and_then(item_fluid::for_item) else {
        return false;
    };
    fastnbt::to_bytes(item)
        .ok()
        .and_then(|bytes| container.tanks(&bytes))
        .is_some()
}

pub(super) fn drain(item: &Value, limit: u32) -> Option<(FluidStack, Value)> {
    let container = item_fluid::for_item(item_id(item)?)?;
    let bytes = fastnbt::to_bytes(item).ok()?;
    let fluid = container
        .tanks(&bytes)?
        .into_iter()
        .find_map(|tank| tank.fluid)?;
    let (amount, output) = container.plan(&bytes, &fluid, limit, false)?;
    let components = if fluid.components.is_empty() {
        None
    } else {
        Some(fastnbt::from_bytes(&fluid.components).ok()?)
    };
    Some((
        FluidStack {
            id: fluid.id,
            amount,
            components,
        },
        fastnbt::from_bytes(&output).ok()?,
    ))
}

pub(super) fn fill(item: &Value, fluid: &FluidStack) -> Option<(u32, Value)> {
    let container = item_fluid::for_item(item_id(item)?)?;
    let resource = Fluid {
        id: fluid.id.clone(),
        components: fluid
            .components
            .as_ref()
            .map(fastnbt::to_bytes)
            .transpose()
            .ok()?
            .unwrap_or_default(),
    };
    let (amount, output) = container.plan(
        &fastnbt::to_bytes(item).ok()?,
        &resource,
        fluid.amount,
        true,
    )?;
    Some((amount, fastnbt::from_bytes(&output).ok()?))
}

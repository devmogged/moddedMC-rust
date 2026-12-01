//! Direct Create transport handoff to logistics-owned inventories.
use crate::{
    belt_inventory::TransportedItemStack, belt_tunnel::read, logistics_checkout,
    logistics_packager, logistics_port, logistics_stock,
};
use moddedmc_api::{Pos, content::World, item_input::Offer};

pub(crate) fn present(world: World<'_>, pos: Pos) -> bool {
    let state = read(world, pos);
    logistics_stock::is_ticker(state)
        || logistics_port::is_port(state)
        || logistics_packager::is_package_machine(state)
}

pub(crate) fn insert(
    world: World<'_>,
    pos: Pos,
    face: u8,
    item: &TransportedItemStack,
    simulate: bool,
) -> Option<i32> {
    let state = read(world, pos);
    if logistics_stock::is_ticker(state) {
        return Some(logistics_checkout::receive_batch(
            world, pos, &item.item, simulate,
        ));
    }
    if !logistics_port::is_port(state) && !logistics_packager::is_package_machine(state) {
        return None;
    }
    let Some(bytes) = item.bytes() else {
        return Some(0);
    };
    let offer = Offer {
        world,
        position: pos,
        state,
        face,
        stack: &bytes,
        simulate,
    };
    Some(
        logistics_port::receive_item(&offer)
            .or_else(|| logistics_packager::receive_item(&offer))
            .unwrap_or(0) as i32,
    )
}

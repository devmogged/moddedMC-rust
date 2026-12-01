//! Fabric CEI printer has one 4000 mB tank accessible on every side except down.
use moddedmc_api::{
    Pos,
    content::{Content, World},
};

use super::{flow_runtime::EndpointKind, smart_tank, tank::TankInventory};

pub(super) const CAPACITY: u32 = 4000;

pub(super) fn states(content: Content) -> impl Iterator<Item = (u32, EndpointKind)> {
    ["north", "east", "south", "west"]
        .into_iter()
        .filter_map(move |facing| {
            content
                .state(&format!(
                    "create_enchantment_industry:printer[facing={facing}]"
                ))
                .map(|state| (state, EndpointKind::CeiPrinter))
        })
}

pub(super) fn load(world: World<'_>, pos: Pos) -> Option<TankInventory> {
    smart_tank::load(&smart_tank::read(world, pos)?, CAPACITY)
}

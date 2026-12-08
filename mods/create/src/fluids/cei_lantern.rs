//! CEI Fabric 2.5.4 lantern exposes a single ordinary-XP tank opposite its facing.
use moddedmc_api::{
    Pos,
    content::{Content, World},
};

use super::{flow_runtime::EndpointKind, smart_tank, tank::TankInventory};

const ID: &str = "create_enchantment_industry:experience_lantern";
const XP: &str = "create_enchantment_industry:experience";
pub(super) use super::cei_fluid_capacity::lantern as capacity;

pub(super) fn states(content: Content) -> impl Iterator<Item = (u32, EndpointKind)> {
    ["down", "up", "north", "south", "west", "east"]
        .into_iter()
        .enumerate()
        .flat_map(move |(face, facing)| {
            (0..16).filter_map(move |light| {
                content
                    .state(&format!("{ID}[facing={facing},light={light}]"))
                    .map(|state| (state, EndpointKind::CeiLantern(face as u8)))
            })
        })
}

pub(super) fn accepts(fluid: &str) -> bool {
    fluid == XP
}

pub(super) fn load(world: World<'_>, pos: Pos) -> Option<TankInventory> {
    let tank = smart_tank::load(&smart_tank::read(world, pos)?, capacity())?;
    (tank.fluid().is_none_or(|fluid| accepts(&fluid.id))).then_some(tank)
}

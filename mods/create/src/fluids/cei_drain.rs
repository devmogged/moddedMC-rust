//! The CEI 2.5.4 grindstone drain exposes its tank on the back face only.
use moddedmc_api::{
    Pos,
    content::{Content, World},
};

use super::{flow_runtime::EndpointKind, smart_tank, tank::TankInventory};

const ID: &str = "create_enchantment_industry:grindstone_drain";
// Keep in sync with CEI's declared default (the release config has a contradictory minimum).
pub(super) const CAPACITY: u32 = 1000;

pub(super) fn states(content: Content) -> impl Iterator<Item = (u32, EndpointKind)> {
    [(2, "north"), (3, "south"), (4, "west"), (5, "east")]
        .into_iter()
        .filter_map(move |(facing, name)| {
            content
                .state(&format!("{ID}[facing={name}]"))
                .map(|state| (state, EndpointKind::CeiDrain(facing)))
        })
}

pub(super) fn accessible(facing: u8, side: u8) -> bool {
    side == (facing ^ 1)
}

pub(super) fn load(world: World<'_>, pos: Pos) -> Option<TankInventory> {
    smart_tank::load(&smart_tank::read(world, pos)?, CAPACITY)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rear_fluid_face_is_exclusive() {
        for facing in 2..6 {
            for side in 0..6 {
                assert_eq!(accessible(facing, side), side == (facing ^ 1));
            }
        }
    }
}

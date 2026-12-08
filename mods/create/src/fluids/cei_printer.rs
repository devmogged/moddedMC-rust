//! Fabric CEI 2.5.4 PrinterBlockEntity.getFluidStorage: single unrestricted
//! SmartFluidTankBehaviour, exposed on all faces except DOWN (and unsided).
//! The existing CEI endpoint uses the release Tanks[0].TankContent layout,
//! rather than the root-compound-only add-on tank declaration service.
use moddedmc_api::{
    Pos,
    content::{Content, EntitySnapshot, World},
};

use super::{flow_runtime::EndpointKind, smart_tank, tank::TankInventory};

pub(super) use super::cei_fluid_capacity::printer as capacity;
const FACES: u8 = 0b11_1110; // up, north, south, west, east

pub(super) fn accessible(face: u8) -> bool {
    face < 6 && FACES & (1 << face) != 0
}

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
    smart_tank::load(&smart_tank::read(world, pos)?, capacity())
}

pub(super) struct Transfer {
    pos: Pos,
    old: EntitySnapshot,
    data: std::collections::HashMap<String, fastnbt::Value>,
}

impl Transfer {
    pub(super) fn prepare(world: World<'_>, pos: Pos) -> Option<(Self, TankInventory)> {
        let old = world.entity_snapshot(pos)?;
        if super::runtime::endpoint_kind(old.state) != Some(EndpointKind::CeiPrinter) {
            return None;
        }
        let data = fastnbt::from_bytes(&old.nbt).ok()?;
        let tank = smart_tank::load(&data, capacity())?;
        Some((Self { pos, old, data }, tank))
    }

    pub(super) fn save(&mut self, world: World<'_>, tank: &TankInventory) -> bool {
        let mut data = self.data.clone();
        if !smart_tank::store(&mut data, tank) {
            return false;
        }
        let Ok(bytes) = fastnbt::to_bytes(&data) else {
            return false;
        };
        if !world.compare_entity(self.pos, &self.old, &bytes) {
            return false;
        }
        // Refunds compare with the preimage of the committed debit.
        self.old.nbt = bytes;
        self.data = data;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_exposes_all_faces_except_down_independent_of_facing() {
        assert_eq!(
            (0..6).map(accessible).collect::<Vec<_>>(),
            [false, true, true, true, true, true]
        );
        assert!(!accessible(6));
        assert!(!accessible(255));
    }
}

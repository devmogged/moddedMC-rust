//! `InternalEnergyStorage` from Create Crafts & Additions 1.7.2.
//! Its NBT field is exactly `energy`; NeoForge transfer limits still apply.
//! No server energy capability is registered until the host service exists.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnergyStore {
    pub capacity: i32,
    pub max_receive: i32,
    pub max_extract: i32,
    pub energy: i32,
}

#[derive(Serialize, Deserialize)]
struct SavedEnergy {
    energy: i32,
}

impl EnergyStore {
    pub fn new(capacity: i32, max_receive: i32, max_extract: i32) -> Self {
        Self {
            capacity,
            max_receive,
            max_extract,
            energy: 0,
        }
    }

    pub fn can_receive(self) -> bool {
        self.max_receive > 0
    }

    pub fn can_extract(self) -> bool {
        self.max_extract > 0
    }

    /// NeoForge EnergyStorage.receiveEnergy: respect the handler's I/O cap
    /// and remaining space; simulation does not alter the store.
    pub fn receive(&mut self, max_requested: i32, simulate: bool) -> i32 {
        if !self.can_receive() || max_requested <= 0 {
            return 0;
        }
        let inserted = (self.capacity - self.energy)
            .min(self.max_receive)
            .min(max_requested)
            .max(0);
        if !simulate {
            self.energy += inserted;
        }
        inserted
    }

    /// NeoForge EnergyStorage.extractEnergy: respect side's handler cap.
    pub fn extract(&mut self, max_requested: i32, simulate: bool) -> i32 {
        if !self.can_extract() || max_requested <= 0 {
            return 0;
        }
        let extracted = self.energy.min(self.max_extract).min(max_requested).max(0);
        if !simulate {
            self.energy -= extracted;
        }
        extracted
    }

    /// `InternalEnergyStorage.internalConsumeEnergy` ignores transfer caps
    /// and returns the FE actually consumed. Used by electric motors.
    /// Negative amounts and overflow, which wrap in Java, move nothing or saturate here.
    pub fn consume_internal(&mut self, amount: i32) -> i32 {
        let before = self.energy;
        self.energy = self.energy.saturating_sub(amount.max(0)).max(0);
        before - self.energy
    }

    /// `InternalEnergyStorage.internalProduceEnergy` ignores transfer caps,
    /// bounded by internal capacity. Used by the alternator.
    pub fn produce_internal(&mut self, amount: i32) -> i32 {
        let before = self.energy;
        self.energy = self.energy.saturating_add(amount.max(0)).min(self.capacity);
        self.energy.saturating_sub(before)
    }

    /// `InternalEnergyStorage.write` adds `energy` to the block's NBT.
    /// Caller merges this field with the other Java block-entity tags.
    pub fn energy_nbt(self) -> Vec<u8> {
        fastnbt::to_bytes(&SavedEnergy {
            energy: self.energy,
        })
        .unwrap_or_default()
    }

    /// Read `energy` from the Java named-root compound.
    pub fn read_energy_nbt(&mut self, bytes: &[u8]) -> Result<(), fastnbt::error::Error> {
        let saved: SavedEnergy = fastnbt::from_bytes(bytes)?;
        // Java setEnergy does not clamp to capacity when restoring NBT; negative energy is invalid.
        self.energy = saved.energy.max(0);
        Ok(())
    }
}

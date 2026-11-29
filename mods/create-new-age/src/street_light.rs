//! Released street-light storage and tick behaviour.
use crate::energy_storage::SimpleNetworkEnergyStorage;

pub const CAPACITY: i64 = 10_000;
pub const EXTRACTION: i64 = 1;

#[derive(Clone)]
pub struct StreetLight {
    pub storage: SimpleNetworkEnergyStorage,
    pub requested: u8,
    previous_energy: i64,
}

impl StreetLight {
    pub fn new(stored: i64, requested: u8) -> Self {
        let mut storage =
            SimpleNetworkEnergyStorage::new(crate::config::get().light_capacity).unwrap();
        storage.set_stored_energy(stored);
        storage.set_supports_extraction(false);
        Self {
            storage,
            requested: requested.min(15),
            previous_energy: -100_000,
        }
    }

    /// The Java implementation extracts before comparing against the last
    /// synced energy. Its returned light level changes only on that branch.
    pub fn tick(&mut self, game_time: u64) -> Option<u8> {
        let extracted = self.storage.internal_extract(
            i64::from(self.requested) * crate::config::get().light_extraction,
            false,
        );
        if self.previous_energy == self.storage.stored {
            return None;
        }
        if game_time.is_multiple_of(20) {
            self.previous_energy = self.storage.stored;
        }
        Some(if extracted > 0 { self.requested } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_and_partial_final_tick_match_release() {
        let mut light = StreetLight::new(10_050, 15);
        assert_eq!(light.storage.stored, CAPACITY);
        assert_eq!(light.storage.extract(100), 0);
        light.storage.set_stored_energy(16);
        assert_eq!(light.tick(1), Some(15));
        assert_eq!(light.storage.stored, 1);
        assert_eq!(light.tick(2), Some(15));
        assert_eq!(light.storage.stored, 0);
        assert_eq!(light.tick(3), Some(0));
        assert_eq!(light.tick(20), Some(0));
        assert_eq!(light.tick(21), None);
    }

    #[test]
    fn scroll_value_zero_consumes_nothing_and_lights_nothing() {
        let mut light = StreetLight::new(250, 0);
        assert_eq!(light.tick(20), Some(0));
        assert_eq!(light.storage.stored, 250);
        assert_eq!(light.tick(21), None);
    }
}

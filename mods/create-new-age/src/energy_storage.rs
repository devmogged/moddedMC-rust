//! `SimpleNetworkEnergyStorage` from Create: New Age 1.2.0.
//! The original is a 64-bit snapshot participant. Host transaction and energy
//! capabilities will wrap this core after WS-4-01/WS-0 publishes services.

/// New Age's network energy storage, distinct from Crafts & Additions'
/// integer NeoForge `InternalEnergyStorage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimpleNetworkEnergyStorage {
    pub capacity: i64,
    pub stored: i64,
    pub supports_insertion: bool,
    pub supports_extraction: bool,
    pub max_insert: i64,
    pub max_extract: i64,
}

impl SimpleNetworkEnergyStorage {
    /// Constructor throws `IllegalArgumentException` for negative capacity.
    pub fn new(capacity: i64) -> Option<Self> {
        (capacity >= 0).then_some(Self {
            capacity,
            stored: 0,
            supports_insertion: true,
            supports_extraction: true,
            max_insert: i64::MAX,
            max_extract: i64::MAX,
        })
    }

    pub fn set_stored_energy(&mut self, amount: i64) {
        self.stored = amount.max(0).min(self.capacity);
    }

    pub fn set_supports_extraction(&mut self, supported: bool) {
        self.supports_extraction = supported;
    }

    /// Internal consumer transfer bypasses supportsExtraction and maxExtract.
    pub fn internal_extract(&mut self, amount: i64, simulated: bool) -> i64 {
        let extracted = amount.min(self.stored).max(0);
        if !simulated {
            self.stored -= extracted;
        }
        extracted
    }
}

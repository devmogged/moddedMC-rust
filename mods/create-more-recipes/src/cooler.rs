//! Fuel timing from SnowmanCoolerBlockEntity and HeatLevel from SnowmanCoolerBlock.
//! Source: iglee42/create-more-recipes, branch 1.21.1, commit 79cc098.
//! Registered block behavior and saved NBT live in lib.rs; Create basin hooks remain pending.

pub const MAX_HEAT_CAPACITY: u32 = 10_000;
pub const INSERTION_THRESHOLD: u32 = 500;
const REGULAR_FUEL_TICKS: u32 = 1_600;
const SPECIAL_FUEL_TICKS: u32 = 3_200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fuel {
    None,
    Normal,
    Special,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Heat {
    Idle,
    Fading,
    Cooling,
    Freezing,
}

impl Heat {
    /// `BasinRecipeMixin.cmr$checkForCooler`: the cooler immediately below the basin
    /// must be at least this hot (cold), independent of Blaze Burner's heat enum.
    pub const fn allows(self, required: Self) -> bool {
        self as u8 >= required as u8
    }
}

/// The server-owned fields of `SnowmanCoolerBlockEntity`. Client-only animation,
/// particles, hats and goggles do not affect the fuel/heat transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cooler {
    pub fuel: Fuel,
    pub remaining: u32,
    pub creative: bool,
    creative_heat: Heat,
}

impl Default for Cooler {
    fn default() -> Self {
        Self {
            fuel: Fuel::None,
            remaining: 0,
            creative: false,
            creative_heat: Heat::Idle,
        }
    }
}

impl Cooler {
    /// Restore Java NBT (`fuelLevel`, `burnTimeRemaining`, `isCreative`).
    /// The creative heat state belongs to the block state, not the block entity NBT.
    pub fn restore(fuel_level: i32, remaining: i32, creative: bool, heat: Heat) -> Self {
        let fuel = match fuel_level {
            1 => Fuel::Normal,
            2 => Fuel::Special,
            _ => Fuel::None,
        };
        Self {
            fuel: if creative { Fuel::None } else { fuel },
            remaining: if creative { 0 } else { remaining.max(0) as u32 },
            creative,
            creative_heat: if creative { heat } else { Heat::Idle },
        }
    }

    pub fn heat(self) -> Heat {
        if self.creative {
            return self.creative_heat;
        }
        match self.fuel {
            Fuel::None => Heat::Idle,
            Fuel::Special => Heat::Freezing,
            Fuel::Normal if (f64::from(self.remaining) / f64::from(MAX_HEAT_CAPACITY)) < 0.0125 => {
                Heat::Fading
            }
            Fuel::Normal => Heat::Cooling,
        }
    }

    /// Returns whether a tagged fuel item is accepted. `simulate` never mutates.
    /// The caller resolves the regular/special item tags and consumes one item on success.
    pub fn refuel(&mut self, offered: Fuel, force_overflow: bool, simulate: bool) -> bool {
        if self.creative || offered == Fuel::None || offered < self.fuel {
            return false;
        }

        let mut burn_time = match offered {
            Fuel::Normal => REGULAR_FUEL_TICKS,
            Fuel::Special => SPECIAL_FUEL_TICKS,
            Fuel::None => unreachable!(),
        };

        if offered == self.fuel {
            if self.remaining <= INSERTION_THRESHOLD {
                burn_time += self.remaining;
            } else if force_overflow && offered == Fuel::Normal {
                burn_time = self
                    .remaining
                    .saturating_add(burn_time)
                    .min(MAX_HEAT_CAPACITY.max(self.remaining));
            } else {
                return false;
            }
        }

        if !simulate {
            self.fuel = offered;
            self.remaining = burn_time;
        }
        true
    }

    /// The Java tick decrements one tick, then converts exhausted special fuel
    /// into 5,000 ticks of normal fuel, or clears exhausted normal fuel.
    pub fn tick(&mut self) {
        if self.creative {
            return;
        }
        if self.remaining > 0 {
            self.remaining -= 1;
        }
        if self.remaining > 0 {
            return;
        }
        match self.fuel {
            Fuel::Special => {
                self.fuel = Fuel::Normal;
                self.remaining = MAX_HEAT_CAPACITY / 2;
            }
            _ => self.fuel = Fuel::None,
        }
    }

    /// `SnowmanCoolerHandler.thrownEggsGetEatenByBurner`: a snowball
    /// striking this cooler adds 80 ticks of normal fuel up to the maximum.
    /// A special or creative cooler still consumes the impacting snowball,
    /// but its fuel state does not change. Projectile cancellation and sound
    /// remain the host's responsibility.
    pub fn snowball_impact(&mut self) -> bool {
        if self.creative || self.fuel == Fuel::Special {
            return false;
        }
        self.fuel = Fuel::Normal;
        self.remaining = self.remaining.saturating_add(80).min(MAX_HEAT_CAPACITY);
        true
    }

    /// `applyCreativeFuel` cycles idle -> cooling -> freezing -> idle;
    /// it skips fading and disables fuel countdown as in the original.
    pub fn apply_creative_fuel(&mut self) {
        let next = match self.heat() {
            Heat::Idle | Heat::Fading => Heat::Cooling,
            Heat::Cooling => Heat::Freezing,
            Heat::Freezing => Heat::Idle,
        };
        self.fuel = Fuel::None;
        self.remaining = 0;
        self.creative = true;
        self.creative_heat = next;
    }
}

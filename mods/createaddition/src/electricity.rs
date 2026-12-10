//! Source: released Create Crafts & Additions 1.7.2 NeoForge 1.21.1 jar.
//! Compiled Java methods checked with javap: ElectricMotorBlockEntity
//! `getEnergyConsumptionRate` and `tick`; AlternatorBlockEntity
//! `getEnergyProductionRate` and `calculateStressApplied`.
//! No claims about host service behavior or networking until integrated.

/// Java uses this divisor for FE-to-rotation and rotation-to-FE conversion.
const MAX_RPM: f64 = 256.0;

/// `ElectricMotorBlockEntity.getEnergyConsumptionRate` with live config values.
/// The Java `(int)` truncates the double after applying its minimum FE/t.
pub fn motor_consumption(rpm: f32, fe_at_max_rpm: i32, minimum_consumption: i32) -> i32 {
    if rpm.abs() <= 0.0 {
        return 0;
    }
    (f64::from(fe_at_max_rpm) * (f64::from(rpm.abs()) / MAX_RPM))
        .max(f64::from(minimum_consumption)) as i32
}

/// ElectricPumpBlockEntity uses a 32 RPM floor and Java Math.round, not
/// the motor's truncation, minimum FE setting or startup hysteresis.
pub fn pump_consumption(rpm: i32, fe_at_max_rpm: i32) -> i32 {
    if rpm <= 0 {
        return 0;
    }
    (f64::from(fe_at_max_rpm) * f64::from(rpm.max(32)) / MAX_RPM)
        .round()
        .max(1.0) as i32
}

pub fn pump_tick(energy: &mut i32, consumption: i32, powered: bool) -> bool {
    let running = !powered && consumption > 0 && *energy >= consumption;
    if running {
        *energy -= consumption;
    }
    running
}

/// `AlternatorBlockEntity.getEnergyProductionRate` with live config.
/// The Java int input is absolute-valued first, then converted to double.
pub fn alternator_production(rpm: i32, fe_at_max_rpm: i32, efficiency: f64) -> i32 {
    let magnitude = rpm.wrapping_abs();
    (f64::from(fe_at_max_rpm) * (f64::from(magnitude.wrapping_abs()) / MAX_RPM) * efficiency) as i32
}

/// `AlternatorBlockEntity.calculateStressApplied` and
/// `ElectricMotorBlockEntity.calculateAddedStressCapacity`.
pub fn stress_at_max_rpm(max_stress: i32) -> f32 {
    max_stress as f32 / 256.0
}

/// Energy and activation state on a single electric motor. The connected
/// Create kinetic network must update when the returned activity flag changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motor {
    pub energy: i32,
    pub active: bool,
}

impl Motor {
    /// Server-side `ElectricMotorBlockEntity.tick`: inactive motors start
    /// only above twice the current FE/t consumption, while active motors
    /// consume FE before checking redstone or insufficient energy.
    /// Returns true when the motor's generated rotation needs recalculation.
    pub fn tick(&mut self, consumption: i32, powered: bool) -> bool {
        let old = self.active;
        if !self.active {
            if self.energy > consumption.wrapping_mul(2) && !powered {
                self.active = true;
            }
        } else {
            let consumed = self.energy.min(consumption).max(0);
            self.energy -= consumed;
            if consumed < consumption || powered {
                self.active = false;
            }
        }
        self.active != old
    }
}

/// The alternator stores its energy before trying transfers to adjacent
/// energy handlers. Sided transfer ownership is outside this pure function.
pub fn alternator_generate(energy: i32, capacity: i32, production: i32) -> i32 {
    energy.saturating_add(production).min(capacity)
}

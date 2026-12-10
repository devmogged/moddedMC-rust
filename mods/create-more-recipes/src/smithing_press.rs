//! Source-faithful server-side timing and belt callback decisions for
//! `autosmithing/SmithingBehaviour.java` and `SmithingCallbacks.java`.
//! Create More Recipes 1.2.1-fix1, branch 1.21.1 at 79cc098.
//!
//! In-world execution awaits the Create belt, smithing recipe and kinetics
//! services. This module does not claim a working smithing press.

use serde::{Deserialize, Serialize};

pub const CYCLE: i32 = 240;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SmithingPress {
    pub running: bool,
    pub finished: bool,
    pub ticks: i32,
    pub previous_ticks: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickEffect {
    /// Original Java emits its press activation sound only at exactly half
    /// the cycle and when speed is nonzero.
    pub activate_sound: bool,
    /// The process completes on a later tick when `ticks > CYCLE`.
    pub completed: bool,
}

/// Only the vanilla Java keys from `SmithingBehaviour.write/read`; the
/// template and addition inventories are serialized separately by the owning
/// SmithingPressBlockEntity.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SmithingSave {
    #[serde(rename = "Running", default)]
    pub running: bool,
    #[serde(rename = "Finished", default)]
    pub finished: bool,
    #[serde(rename = "Ticks", default)]
    pub ticks: i32,
}

impl SmithingPress {
    pub fn save(self) -> SmithingSave {
        SmithingSave {
            running: self.running,
            finished: self.finished,
            ticks: self.ticks,
        }
    }

    pub fn load(saved: SmithingSave) -> Self {
        Self {
            running: saved.running,
            finished: saved.finished,
            ticks: saved.ticks,
            previous_ticks: saved.ticks,
        }
    }

    /// `SmithingBehaviour.start()` does NOT clear `finished`. Preserve
    /// that source behavior; it may be cleared by other Create callbacks.
    pub fn start(&mut self) {
        self.running = true;
        self.previous_ticks = 0;
        self.ticks = 0;
    }

    /// Source Java: `(int)Mth.lerp(clamp(abs(speed)/512f,0,1),1,60)`.
    /// The float operation is intentional; Java casts the result to an int.
    pub fn running_tick_speed(rpm: f32) -> i32 {
        if rpm == 0.0 {
            return 0;
        }
        let t = (rpm.abs() / 512.0_f32).clamp(0.0, 1.0);
        (1.0_f32 + t * 59.0_f32) as i32
    }

    /// One server-side Java `SmithingBehaviour.tick`. Speed zero pauses the
    /// counter, but the press remains running. Half-cycle clamps to 120 even
    /// when the speed step would overshoot it. Completion is checked *before*
    /// incrementing so 240 is not yet a completed cycle.
    pub fn tick(&mut self, rpm: f32) -> TickEffect {
        if !self.running {
            return TickEffect::default();
        }
        let mut effect = TickEffect {
            activate_sound: self.ticks == CYCLE / 2 && rpm != 0.0,
            completed: false,
        };
        if self.ticks > CYCLE {
            self.running = false;
            self.finished = true;
            effect.completed = true;
            return effect;
        }
        self.previous_ticks = self.ticks;
        self.ticks += Self::running_tick_speed(rpm);
        if self.previous_ticks < CYCLE / 2 && self.ticks >= CYCLE / 2 {
            self.ticks = CYCLE / 2;
        }
        effect
    }
}

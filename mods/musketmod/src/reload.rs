//! Source-faithful Musket 1.5.4 reload timing and resumable stage transitions.
//!
//! Timed use callbacks preserve completed stages in the held stack and journal
//! the first completed stage together with its inventory-wide cartridge debit.

use fastnbt::Value;

const CODEC_MAGIC: [u8; 4] = *b"MSRL";
const CODEC_VERSION: u8 = 1;

/// GunItem.getUseDuration in 1.5.4; the current stage boundary ends use.
pub const USE_DURATION_TICKS: u32 = 72_000;

pub fn enchantment_level(saved_stack: &Value, enchantment_id: &str) -> u8 {
    let Value::Compound(root) = saved_stack else {
        return 0;
    };
    let Some(Value::Compound(components)) = root.get("components") else {
        return 0;
    };
    let Some(Value::Compound(enchantments)) = components.get("minecraft:enchantments") else {
        return 0;
    };
    // ItemStack serialization has used both direct enchantment maps and the
    // legacy nested `levels` shape. Accept either, but never guess from lore.
    let levels = match enchantments.get("levels") {
        Some(Value::Compound(levels)) => levels,
        Some(_) => return 0,
        None => enchantments,
    };
    let raw = match levels.get(enchantment_id) {
        Some(Value::Byte(value)) => i64::from(*value),
        Some(Value::Short(value)) => i64::from(*value),
        Some(Value::Int(value)) => i64::from(*value),
        Some(Value::Long(value)) => *value,
        _ => return 0,
    };
    u8::try_from(raw.clamp(0, 255)).unwrap_or(0)
}

/// Source behavior: three 0.5 second stages by default. Quick Charge III
/// shortens the original 3-stage calculation to two stages, after reducing
/// the per-stage duration. Both stages are floored to integral Minecraft ticks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timing {
    pub stages: u8,
    pub stage_ticks: u16,
}

impl Timing {
    pub fn for_quick_charge(level: u8) -> Self {
        let config = crate::config::get();
        let normal_stages = config.loading_stages;
        let seconds = ((f32::from(normal_stages) * config.loading_stage_duration
            - f32::from(level) * config.reduction_per_quick_charge_level)
            / f32::from(normal_stages))
        .max(0.25);
        Self {
            stages: if level == 3 {
                normal_stages - 1
            } else {
                normal_stages
            },
            stage_ticks: (20.0 * seconds) as u16,
        }
    }

    pub fn total_ticks(self) -> u16 {
        u16::from(self.stages).saturating_mul(self.stage_ticks)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Progress {
    /// 0 = idle; 1 = loading first stage; 2+ = successive stages.
    pub stage: u8,
    /// First-stage ammo obligation is resolved (debited or waived by creative/
    /// Infinity). Persist it atomically with the corresponding inventory debit.
    pub ammo_committed: bool,
    pub ready: bool,
}

impl Progress {
    pub fn empty() -> Self {
        Self {
            stage: 0,
            ammo_committed: false,
            ready: false,
        }
    }

    pub fn begin(self, timing: Timing, has_ammo: bool) -> Option<Self> {
        if self.ready || timing.stages == 0 || timing.stage_ticks == 0 {
            return None;
        }
        if !self.ammo_committed && !has_ammo {
            return None;
        }
        Some(Self {
            stage: self.stage.max(1),
            ..self
        })
    }

    pub fn remaining_ticks(self, timing: Timing) -> u16 {
        // Resuming at the cocking stage skips its duration, but upstream
        // still starts item use and marks the gun loaded on its next tick.
        if self.ammo_committed && self.stage >= timing.stages {
            return 1;
        }
        u16::from(timing.stages.saturating_sub(self.stage).saturating_add(1))
            .saturating_mul(timing.stage_ticks)
    }

    /// A held use completes at the current source stage boundary. An idle
    /// saved stack represents the first stage until a release commits it.
    pub fn reload_complete(self, timing: Timing, elapsed_ticks: u16) -> bool {
        self.begin(timing, true)
            .is_some_and(|active| elapsed_ticks >= active.remaining_ticks(timing))
    }

    /// Decide what a completed/released timed-use segment should do. The
    /// caller must atomically commit the `spend_cartridge` obligation with
    /// the returned next stage; this function never performs side effects.
    pub fn release(self, timing: Timing, elapsed_ticks: u16) -> Change {
        if self.ready || self.stage == 0 || timing.stage_ticks == 0 {
            return Change::Noop;
        }
        if self.ammo_committed && self.stage >= timing.stages {
            return if elapsed_ticks == 0 {
                Change::Noop
            } else {
                Change::Update(
                    Self {
                        stage: 0,
                        ammo_committed: true,
                        ready: true,
                    },
                    false,
                )
            };
        }
        let completed = (elapsed_ticks / timing.stage_ticks).min(u16::from(timing.stages));
        if completed == 0 && self.stage == 1 {
            return Change::Update(Self::empty(), false);
        }
        let reached = u16::from(self.stage).saturating_add(completed);
        let loaded = reached > u16::from(timing.stages);
        let next = Self {
            stage: if loaded { 0 } else { reached as u8 },
            ammo_committed: self.ammo_committed || (completed > 0 && self.stage == 1),
            ready: loaded,
        };
        let debit = completed > 0 && self.stage == 1 && !self.ammo_committed;
        Change::Update(next, debit)
    }

    /// A versioned, checksummed capsule for per-stack stage persistence.
    /// Old `[1]` loaded stacks remain readable. A tampered
    /// or torn partial capsule is rejected rather than interpreted as empty.
    pub fn encode(self) -> [u8; 9] {
        let mut bytes = [0; 9];
        bytes[..4].copy_from_slice(&CODEC_MAGIC);
        bytes[4] = CODEC_VERSION;
        bytes[5] = self.stage;
        bytes[6] = u8::from(self.ammo_committed);
        bytes[7] = u8::from(self.ready);
        bytes[8] = bytes[..8].iter().fold(0x5au8, |sum, b| sum ^ *b);
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() {
            return Some(Self::empty());
        }
        if bytes == [1] {
            return Some(Self {
                stage: 0,
                ammo_committed: true,
                ready: true,
            });
        }
        if bytes.len() != 9
            || bytes[..4] != CODEC_MAGIC
            || bytes[4] != CODEC_VERSION
            || bytes[8] != bytes[..8].iter().fold(0x5au8, |sum, b| sum ^ *b)
        {
            return None;
        }
        let stage = bytes[5];
        let (ammo_committed, ready) = match (bytes[6], bytes[7]) {
            (0, 0) => (false, false),
            (1, 0) => (true, false),
            (1, 1) => (true, true),
            _ => return None,
        };
        let valid = matches!(
            (stage, ammo_committed, ready),
            (0, false, false) | (0, true, true) | (1, false, false) | (2..=u8::MAX, true, false)
        ) && stage <= crate::config::get().loading_stages;
        valid.then_some(Self {
            stage,
            ammo_committed,
            ready,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Noop,
    Update(Progress, bool),
}

pub(crate) fn with_loaded(mut saved: fastnbt::Value, loaded: bool) -> Option<Vec<u8>> {
    let fastnbt::Value::Compound(stack) = &mut saved else {
        return None;
    };
    let fastnbt::Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| fastnbt::Value::Compound(std::collections::HashMap::new()))
    else {
        return None;
    };
    let fastnbt::Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| fastnbt::Value::Compound(std::collections::HashMap::new()))
    else {
        return None;
    };
    if loaded {
        data.insert(
            "moddedmc:data".into(),
            fastnbt::Value::ByteArray(fastnbt::ByteArray::new(vec![crate::LOADED.cast_signed()])),
        );
    } else {
        data.remove("moddedmc:data");
        if data.is_empty() {
            components.remove("minecraft:custom_data");
        }
        if components.is_empty() {
            stack.remove("components");
        }
    }
    fastnbt::to_bytes(&saved).ok()
}

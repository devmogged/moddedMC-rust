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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn resumed_duration_uses_only_remaining_stages() {
        let timing = Timing::for_quick_charge(0);
        let first = Progress {
            stage: 1,
            ..Progress::empty()
        };
        assert_eq!(first.remaining_ticks(timing), 30);
        let Change::Update(next, true) = first.release(timing, 10) else {
            unreachable!("first stage must debit");
        };
        assert_eq!(next.remaining_ticks(timing), 20);
        assert_eq!(Progress::decode(&next.encode()), Some(next));
        assert!(next.begin(timing, false).is_some());
    }

    fn saved(level: Value) -> Value {
        Value::Compound(HashMap::from([(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:enchantments".into(),
                Value::Compound(HashMap::from([(
                    "levels".into(),
                    Value::Compound(HashMap::from([("minecraft:quick_charge".into(), level)])),
                )])),
            )])),
        )]))
    }

    #[test]
    fn source_quick_charge_timing_and_stack_nbt() {
        assert_eq!(Timing::for_quick_charge(0).total_ticks(), 30);
        assert_eq!(Timing::for_quick_charge(1).total_ticks(), 27);
        assert_eq!(Timing::for_quick_charge(2).total_ticks(), 24);
        assert_eq!(
            Timing::for_quick_charge(3),
            Timing {
                stages: 2,
                stage_ticks: 7
            }
        );
        assert_eq!(Timing::for_quick_charge(3).total_ticks(), 14);
        assert_eq!(
            enchantment_level(&saved(Value::Int(3)), "minecraft:quick_charge"),
            3
        );
        let direct = Value::Compound(HashMap::from([(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:enchantments".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:quick_charge".into(),
                    Value::Int(2),
                )])),
            )])),
        )]));
        assert_eq!(enchantment_level(&direct, "minecraft:quick_charge"), 2);
        assert_eq!(
            enchantment_level(&saved(Value::Byte(2)), "minecraft:quick_charge"),
            2
        );
        assert_eq!(
            enchantment_level(&saved(Value::Int(-50)), "minecraft:quick_charge"),
            0
        );
        assert_eq!(
            enchantment_level(&Value::String("untrusted".into()), "minecraft:quick_charge"),
            0
        );
    }

    #[test]
    fn overlevel_quick_charge_keeps_three_stages_and_minimum_duration() {
        // GunItem.getLoadingDuration removes a stage only at exactly level III.
        for level in [5, 10, 255] {
            assert_eq!(
                Timing::for_quick_charge(level),
                Timing {
                    stages: 3,
                    stage_ticks: 5,
                }
            );
        }
    }

    #[test]
    fn interruption_before_first_stage_never_spends_ammo() {
        let timing = Timing::for_quick_charge(0);
        let state = Progress::empty().begin(timing, true).unwrap();
        assert_eq!(
            state.release(timing, 9),
            Change::Update(Progress::empty(), false)
        );
        assert!(state.begin(timing, false).is_none());
    }

    #[test]
    fn held_reload_uses_current_timing_and_resumed_stage() {
        let normal = Timing {
            stages: 3,
            stage_ticks: 10,
        };
        let shortened = Timing {
            stages: 3,
            stage_ticks: 8,
        };
        let idle = Progress::empty();
        assert!(!idle.reload_complete(normal, 24));
        assert!(idle.reload_complete(shortened, 24));
        let Change::Update(partial, true) = idle.begin(normal, true).unwrap().release(normal, 10)
        else {
            panic!("first stage must commit");
        };
        assert!(!partial.reload_complete(normal, 19));
        assert!(partial.reload_complete(shortened, 16));
        let quick_charge_three = Timing {
            stages: 2,
            stage_ticks: 7,
        };
        assert!(!partial.reload_complete(quick_charge_three, 0));
        assert!(partial.reload_complete(quick_charge_three, 1));
    }

    #[test]
    fn stage_one_debits_once_and_resumes_after_restart_without_another_debit() {
        let timing = Timing::for_quick_charge(0);
        let progress = Progress::empty().begin(timing, true).unwrap();
        let Change::Update(one, debit) = progress.release(timing, 10) else {
            panic!("stage1")
        };
        assert!(debit);
        assert_eq!(one.stage, 2);
        assert!(one.ammo_committed);
        let resumed = one.begin(timing, false).unwrap();
        let Change::Update(two, debit) = resumed.release(timing, 10) else {
            panic!("stage2")
        };
        assert!(!debit);
        assert_eq!(two.stage, 3);
        let Change::Update(final_state, debit) = two.release(timing, 10) else {
            panic!("ready")
        };
        assert!(final_state.ready && final_state.ammo_committed);
        assert_eq!(final_state.stage, 0);
        assert!(!debit);
    }

    #[test]
    fn full_channel_debits_one_round_even_with_quick_charge_three() {
        for level in 0..=3 {
            let timing = Timing::for_quick_charge(level);
            let state = Progress::empty().begin(timing, true).unwrap();
            let Change::Update(next, debit) = state.release(timing, timing.total_ticks()) else {
                panic!("ready")
            };
            assert!(next.ready && next.ammo_committed);
            assert!(debit);
            assert!(next.begin(timing, true).is_none());
            assert_eq!(next.release(timing, timing.total_ticks()), Change::Noop);
        }
    }

    #[test]
    fn resumed_cocking_completes_on_first_use_tick_without_another_cartridge() {
        for level in 0..=3 {
            let timing = Timing::for_quick_charge(level);
            let first = Progress::empty().begin(timing, true).unwrap();
            let Change::Update(cocking, true) =
                first.release(timing, timing.total_ticks() - timing.stage_ticks)
            else {
                panic!("cartridge must be committed before cocking");
            };
            let resumed = Progress::decode(&cocking.encode())
                .unwrap()
                .begin(timing, false)
                .unwrap();
            assert_eq!(resumed.stage, timing.stages);
            assert_eq!(resumed.remaining_ticks(timing), 1);
            assert_eq!(resumed.release(timing, 0), Change::Noop);
            let Change::Update(loaded, false) = resumed.release(timing, 1) else {
                panic!("first use tick must finish cocking without ammo");
            };
            assert!(loaded.ready);
        }
    }

    #[test]
    fn saved_stage_capsules_reject_torn_tampered_or_invalid_lineage() {
        let timing = Timing::for_quick_charge(0);
        let begin = Progress::empty().begin(timing, true).unwrap();
        let Change::Update(stage2, _) = begin.release(timing, 10) else {
            panic!("stage2")
        };
        for state in [
            Progress::empty(),
            begin,
            stage2,
            Progress {
                stage: 0,
                ammo_committed: true,
                ready: true,
            },
        ] {
            assert_eq!(Progress::decode(&state.encode()), Some(state));
        }
        assert_eq!(
            Progress::decode(&[1]),
            Some(Progress {
                stage: 0,
                ammo_committed: true,
                ready: true
            })
        );
        let mut corrupt = stage2.encode();
        corrupt[6] = 0;
        assert_eq!(Progress::decode(&corrupt), None);
        corrupt = stage2.encode();
        corrupt[5] = 7;
        corrupt[8] = corrupt[..8].iter().fold(0x5au8, |sum, b| sum ^ *b);
        assert_eq!(Progress::decode(&corrupt), None);
        assert_eq!(Progress::decode(&stage2.encode()[..8]), None);
    }
}

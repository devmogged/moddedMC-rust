//! Instructions that run immediately before a destination, after the previous stop's waits.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{
    belt_inventory::count,
    linked_controller::Key,
    millstone::max_count,
    processing_recipes::item_id,
    redstone_link::Frequency,
    release_factories::{INSTRUCTION_RENAME, INSTRUCTION_THROTTLE},
};

const REDSTONE: &str = "railways:redstone_link";
const WAYPOINT: &str = "railways:waypoint_destination";
pub(super) const REDSTONE_LABEL: &str = "Power Redstone Link";
pub(super) const WAYPOINT_LABEL: &str = "Waypoint through Station";
static REDSTONE_ENABLED: AtomicBool = AtomicBool::new(false);
static WAYPOINT_ENABLED: AtomicBool = AtomicBool::new(false);

pub(super) fn enable(id: &str) -> bool {
    match id {
        REDSTONE => !REDSTONE_ENABLED.swap(true, Ordering::AcqRel),
        WAYPOINT => !WAYPOINT_ENABLED.swap(true, Ordering::AcqRel),
        _ => false,
    }
}

pub(super) fn waypoint_enabled() -> bool {
    WAYPOINT_ENABLED.load(Ordering::Acquire)
}

pub(super) fn redstone_enabled() -> bool {
    REDSTONE_ENABLED.load(Ordering::Acquire)
}

fn frequency(sample: Option<&[i8]>) -> Option<Frequency> {
    let Some(raw) = sample else {
        return Some(Frequency::from_sample(
            &moddedmc_api::services::create_wireless_inputs::FrequencySample {
                item: None,
                dye: -1,
            },
        ));
    };
    if raw.is_empty() || raw.len() > 2048 {
        return None;
    }
    let raw: Vec<_> = raw.iter().copied().map(i8::cast_unsigned).collect();
    let stack: fastnbt::Value = fastnbt::from_bytes(&raw).ok()?;
    if item_id(&stack)? == "minecraft:air" || count(&stack) <= 0 || max_count(&stack) <= 0 {
        return None;
    }
    Some(Frequency::of(&stack))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Instruction {
    stop: usize,
    id: String,
    value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first: Option<Vec<i8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    second: Option<Vec<i8>>,
}

pub(super) enum Immediate {
    None,
    Applied,
    Blocked,
}

impl Instruction {
    fn percent(&self) -> Option<u8> {
        let n: u8 = self
            .value
            .strip_suffix('%')
            .unwrap_or(&self.value)
            .parse()
            .ok()?;
        ((5..=100).contains(&n) && n.is_multiple_of(5)).then_some(n)
    }

    fn power(&self) -> Option<u8> {
        let power = self.value.parse().ok()?;
        (1..=15).contains(&power).then_some(power)
    }

    fn redstone(&self) -> Option<(Key, u8)> {
        (self.id == REDSTONE).then_some(())?;
        Some((
            (
                frequency(self.first.as_deref())?,
                frequency(self.second.as_deref())?,
            ),
            self.power()?,
        ))
    }

    fn valid(&self) -> bool {
        if self.id == REDSTONE {
            return self.redstone().is_some();
        }
        self.first.is_none()
            && self.second.is_none()
            && if self.id == WAYPOINT {
                self.value.is_empty()
            } else if self.id == INSTRUCTION_RENAME.0 {
                self.value.len() <= 128 && !self.value.chars().any(char::is_control)
            } else {
                self.id == INSTRUCTION_THROTTLE.0 && self.percent().is_some()
            }
    }

    fn new(stop: usize, id: &str, value: &str) -> Self {
        Self {
            stop,
            id: id.into(),
            value: value.into(),
            first: None,
            second: None,
        }
    }

    pub(super) fn edit(commands: &mut Vec<Self>, stop: usize, op: &str, text: &str) -> bool {
        let (id, value) = match op {
            "rename" => (INSTRUCTION_RENAME.0, text.trim()),
            "throttle" => (
                INSTRUCTION_THROTTLE.0,
                if text.trim().is_empty() {
                    "100"
                } else {
                    text.trim()
                },
            ),
            _ => return false,
        };
        let next = Self::new(stop, id, value);
        if !next.valid() {
            return false;
        }
        commands.retain(|old| old.stop != stop || old.id != id);
        commands.push(next);
        true
    }

    fn signal_at(commands: &[Self], stop: usize) -> Option<&Self> {
        commands
            .iter()
            .find(|cmd| cmd.stop == stop && cmd.id == REDSTONE)
    }

    fn edit_signal(commands: &mut Vec<Self>, stop: usize, edit: impl FnOnce(&mut Self)) -> bool {
        if !redstone_enabled() {
            return false;
        }
        let mut next = Self::signal_at(commands, stop)
            .cloned()
            .unwrap_or_else(|| Self::new(stop, REDSTONE, "15"));
        edit(&mut next);
        if !next.valid() {
            return false;
        }
        if let Some(old) = commands
            .iter_mut()
            .find(|cmd| cmd.stop == stop && cmd.id == REDSTONE)
        {
            *old = next;
        } else {
            commands.push(next);
        }
        true
    }

    pub(super) fn edit_power(commands: &mut Vec<Self>, stop: usize, text: &str) -> bool {
        Self::edit_signal(commands, stop, |cmd| {
            cmd.value = if text.trim().is_empty() {
                "15"
            } else {
                text.trim()
            }
            .into();
        })
    }

    pub(super) fn edit_frequency(
        commands: &mut Vec<Self>,
        stop: usize,
        first: bool,
        sample: Option<Vec<i8>>,
    ) -> bool {
        Self::edit_signal(commands, stop, |cmd| {
            if first {
                cmd.first = sample;
            } else {
                cmd.second = sample;
            }
        })
    }

    pub(super) fn remove_signal(commands: &mut Vec<Self>, stop: usize) -> bool {
        let previous = commands.len();
        commands.retain(|cmd| cmd.stop != stop || cmd.id != REDSTONE);
        previous != commands.len()
    }

    pub(super) fn signal_label(commands: &[Self], stop: usize) -> String {
        let Some(cmd) = Self::signal_at(commands, stop) else {
            return "not configured".into();
        };
        let show = |sample: Option<&[i8]>| {
            frequency(sample)
                .and_then(|frequency| frequency.sample().item)
                .unwrap_or_else(|| "empty".into())
        };
        format!(
            "Power Level: {}; #1 {}, #2 {}",
            cmd.value,
            show(cmd.first.as_deref()),
            show(cmd.second.as_deref())
        )
    }

    pub(super) fn remove_stop(commands: &mut Vec<Self>, index: usize) {
        commands.retain(|cmd| cmd.stop != index);
        for cmd in commands {
            if cmd.stop > index {
                cmd.stop -= 1;
            }
        }
    }

    pub(super) fn sample_bytes(&self) -> usize {
        self.first.as_ref().map_or(0, Vec::len) + self.second.as_ref().map_or(0, Vec::len)
    }

    pub(super) fn waypoint(commands: &[Self], stop: usize) -> bool {
        commands
            .iter()
            .any(|cmd| cmd.stop == stop && cmd.id == WAYPOINT)
    }

    pub(super) fn set_waypoint(commands: &mut Vec<Self>, stop: usize, enabled: bool) -> bool {
        if !waypoint_enabled() {
            return false;
        }
        commands.retain(|cmd| cmd.stop != stop || cmd.id != WAYPOINT);
        if enabled {
            commands.push(Self::new(stop, WAYPOINT, ""));
        }
        true
    }

    pub(super) fn available(commands: &[Self]) -> bool {
        commands.iter().all(|cmd| {
            cmd.valid()
                && (cmd.id != REDSTONE || redstone_enabled())
                && (cmd.id != WAYPOINT || waypoint_enabled())
        })
    }

    pub(super) fn check(commands: &[Self], destinations: usize) -> bool {
        commands.len() <= 4 * destinations
            && commands.iter().enumerate().all(|(i, cmd)| {
                (1..=destinations).contains(&cmd.stop)
                    && cmd.valid()
                    && !commands[..i]
                        .iter()
                        .any(|old| old.stop == cmd.stop && old.id == cmd.id)
            })
    }

    /// Only the instruction actually due on this leg needs a graph observation.
    pub(super) fn next_is_signal(commands: &[Self], stop: usize, cursor: usize) -> bool {
        commands
            .iter()
            .filter(|cmd| cmd.stop == stop && cmd.id != WAYPOINT)
            .nth(cursor)
            .is_some_and(|cmd| cmd.id == REDSTONE)
    }

    pub(super) fn run(
        commands: &[Self],
        stop: usize,
        cursor: &mut usize,
        title: &mut String,
        throttle: &mut f64,
        mut pulse: impl FnMut(Key, u8) -> bool,
    ) -> Immediate {
        let Some(cmd) = commands
            .iter()
            .filter(|cmd| cmd.stop == stop && cmd.id != WAYPOINT)
            .nth(*cursor)
        else {
            return Immediate::None;
        };
        if !cmd.valid() {
            return Immediate::Blocked;
        }
        if cmd.id == INSTRUCTION_RENAME.0 {
            title.clone_from(&cmd.value);
        } else if cmd.id == INSTRUCTION_THROTTLE.0
            && let Some(n) = cmd.percent()
        {
            *throttle = f64::from(f32::from(n) / 100.0);
        } else if cmd.id == REDSTONE {
            let Some((key, power)) = cmd.redstone().filter(|_| redstone_enabled()) else {
                return Immediate::Blocked;
            };
            if !pulse(key, power) {
                return Immediate::Blocked;
            }
        }
        *cursor += 1;
        Immediate::Applied
    }

    pub(super) fn upcoming_title<'a>(
        commands: &'a [Self],
        stop: usize,
        current: &'a str,
    ) -> &'a str {
        commands
            .iter()
            .find(|cmd| cmd.stop == stop && cmd.id == INSTRUCTION_RENAME.0)
            .map_or(current, |cmd| &cmd.value)
    }
}

#[test]
fn release_signal_rejects_invalid_power_and_bounds_frequency_images() {
    let mut instruction = Instruction::new(1, REDSTONE, "15");
    let (key, power) = instruction.redstone().unwrap();
    assert_eq!(power, 15);
    assert!(key.0.sample().item.is_none() && key.1.sample().item.is_none());
    for invalid in ["0", "16", "-1", "nan"] {
        instruction.value = invalid.into();
        assert!(!instruction.valid());
    }
    instruction.value = "7".into();
    instruction.first = Some(vec![0; 2049]);
    assert!(!instruction.valid());
    instruction.first = None;
    assert_eq!(instruction.redstone().unwrap().1, 7);
}

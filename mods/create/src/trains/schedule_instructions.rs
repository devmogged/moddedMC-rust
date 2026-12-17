//! Instructions that run immediately before a destination, after the previous stop's waits.
use serde::{Deserialize, Serialize};

use crate::release_factories::{INSTRUCTION_RENAME, INSTRUCTION_THROTTLE};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Instruction {
    stop: usize,
    id: String,
    value: String,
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

    fn valid(&self) -> bool {
        if self.id == INSTRUCTION_RENAME.0 {
            self.value.len() <= 128 && !self.value.chars().any(char::is_control)
        } else {
            self.id == INSTRUCTION_THROTTLE.0 && self.percent().is_some()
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
        let next = Self {
            stop,
            id: id.into(),
            value: value.into(),
        };
        if !next.valid() {
            return false;
        }
        commands.retain(|old| old.stop != stop || old.id != id);
        commands.push(next);
        true
    }

    pub(super) fn check(commands: &[Self], destinations: usize) -> bool {
        commands.len() <= 2 * destinations
            && commands.iter().enumerate().all(|(i, cmd)| {
                (1..=destinations).contains(&cmd.stop)
                    && cmd.valid()
                    && !commands[..i]
                        .iter()
                        .any(|old| old.stop == cmd.stop && old.id == cmd.id)
            })
    }

    pub(super) fn run(
        commands: &[Self],
        stop: usize,
        cursor: &mut usize,
        title: &mut String,
        throttle: &mut f64,
    ) -> bool {
        let Some(cmd) = commands.iter().filter(|cmd| cmd.stop == stop).nth(*cursor) else {
            return false;
        };
        if cmd.id == INSTRUCTION_RENAME.0 {
            title.clone_from(&cmd.value);
        } else if cmd.id == INSTRUCTION_THROTTLE.0
            && let Some(n) = cmd.percent()
        {
            *throttle = f64::from(f32::from(n) / 100.0);
        }
        *cursor += 1;
        true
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

//! 6.0.10's ordinary flying block: a paid shot acquires its cell on arrival,
//! not when the flying representation first appears.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use fastnbt::ByteArray;
use moddedmc_api::{Pos, block_displays::BlockDisplay, content::World};
use serde::{Deserialize, Serialize};

use crate::steam_engine::{compose, rotate_vector, spin};

use super::{super::template::valid_scalar, plan::Shot};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Flight {
    target: [i32; 3],
    pub before: String,
    pub after: String,
    pub launched: i64,
    pub arrives: i64,
    pub materials: Vec<ByteArray>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<FlightCell>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assembler_mode: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_value: Option<i32>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct FlightCell {
    target: [i32; 3],
    pub before: String,
    pub after: String,
}

impl FlightCell {
    pub(super) fn position(&self) -> Pos {
        let [x, y, z] = self.target;
        Pos { x, y, z }
    }
}

impl Flight {
    pub(super) fn new(
        cannon: Pos,
        shot: &Shot,
        (before, other_before): (u32, Option<u32>),
        time: i64,
        materials: Vec<ByteArray>,
    ) -> Option<Self> {
        let content = crate::CONTENT.get()?;
        let target = [shot.at.x, shot.at.y, shot.at.z];
        let duration = duration(cannon, shot.at);
        let other = match (shot.other, other_before) {
            (None, None) => None,
            (Some((at, after)), Some(before)) => Some(FlightCell {
                target: [at.x, at.y, at.z],
                before: content.describe_state(before)?,
                after: content.describe_state(after)?,
            }),
            _ => return None,
        };
        Some(Self {
            target,
            before: content.describe_state(before)?,
            after: content.describe_state(shot.state)?,
            launched: time,
            // Vanilla first decrements the remaining counter to zero; the
            // placement takes effect on its next loaded tick.
            arrives: time.saturating_add(i64::from(duration) + 1),
            materials,
            other,
            assembler_mode: shot.assembler_mode,
            scroll_value: shot.scroll_value,
        })
    }

    /// Old flights carry no scalar field. A new one is valid only for the
    /// exact registered setting block and never for a paired-cell placement.
    pub(super) fn valid_scroll(&self) -> bool {
        self.scroll_value.is_none_or(|value| {
            let id = self.after.split_once('[').map_or(self.after.as_str(), |(id, _)| id);
            self.assembler_mode.is_none() && self.other.is_none() && valid_scalar(id, value)
        })
    }

    pub(super) fn position(&self) -> Pos {
        let [x, y, z] = self.target;
        Pos { x, y, z }
    }

    pub(super) fn stacks(&self) -> impl Iterator<Item = Vec<u8>> + '_ {
        self.materials
            .iter()
            .map(|stack| stack.iter().copied().map(i8::cast_unsigned).collect())
    }

    fn display(&self, cannon: Pos, now: i64) -> Option<BlockDisplay> {
        let duration = self.arrives.saturating_sub(self.launched).saturating_sub(1);
        if duration <= 0 || now >= self.arrives.saturating_sub(1) {
            return None;
        }
        let progress =
            ((now.saturating_sub(self.launched) as f32 - 1.0) / duration as f32).max(0.0);
        let origin = [cannon.x, cannon.y, cannon.z].map(f64::from);
        let source = [origin[0] + 0.5, origin[1] + 1.5, origin[2] + 0.5];
        let target = self.target.map(|coord| f64::from(coord) + 0.5);
        let delta: [f64; 3] = std::array::from_fn(|axis| target[axis] - source[axis]);
        let arc = length(delta) * f64::from(0.6_f32) + delta[1];
        let trajectory = [delta[0], delta[1] + arc, delta[2]];
        let len = length(trajectory);
        if len < f64::EPSILON {
            return None;
        }
        let nozzle = trajectory.map(|distance| distance * 2.0 / len);
        let position = [
            source[0] + nozzle[0] + (delta[0] - nozzle[0]) * f64::from(progress),
            source[1]
                + nozzle[1]
                + f64::from(2.0 * (1.0 - progress) * progress) * arc
                + f64::from(progress * progress) * (delta[1] - nozzle[1]),
            source[2] + nozzle[2] + (delta[2] - nozzle[2]) * f64::from(progress),
        ];
        let angle = std::f32::consts::TAU * progress;
        let rotation = compose(spin(1, angle), spin(0, angle));
        let rotated_origin = rotate_vector(rotation, [-0.125; 3]);
        Some(BlockDisplay {
            position,
            translation: rotated_origin.map(|coord| coord + 0.125),
            rotation,
            scale: [0.3; 3],
            transform_interpolation: 1,
            position_interpolation: 1,
            brightness: -1,
        })
    }
}

fn length(point: [f64; 3]) -> f64 {
    point
        .iter()
        .map(|component| component * component)
        .sum::<f64>()
        .sqrt()
}

fn duration(cannon: Pos, target: Pos) -> u32 {
    let delta = [
        f64::from(target.x) - f64::from(cannon.x),
        f64::from(target.y) - f64::from(cannon.y),
        f64::from(target.z) - f64::from(cannon.z),
    ];
    (length(delta).sqrt() * 4.0).max(10.0) as u32
}

type ModelIds = HashMap<i64, i32>;
type Models = HashMap<(usize, Pos), ModelIds>;
static MODELS: LazyLock<Mutex<Models>> = LazyLock::new(Mutex::default);

pub(super) fn draw(world: World<'_>, cannon: Pos, time: i64, shots: &[Flight]) {
    let (Some(displays), Some(content)) = (crate::BLOCK_DISPLAYS.get(), crate::CONTENT.get())
    else {
        return;
    };
    let key = (world.id(), cannon);
    let mut models = MODELS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut previous = models.remove(&key).unwrap_or_default();
    let mut next = HashMap::new();
    for shot in shots {
        if shot.after == "minecraft:air" {
            continue;
        }
        let Some(display) = shot.display(cannon, time) else {
            continue;
        };
        let existing = previous.remove(&shot.launched);
        let id = existing
            .filter(|&id| displays.update(world, id, &display))
            .or_else(|| displays.spawn(world, content.state(&shot.after)?, &display));
        if let Some(id) = id {
            next.insert(shot.launched, id);
        }
    }
    for id in previous.into_values() {
        displays.remove(world, id);
    }
    if !next.is_empty() {
        models.insert(key, next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_flights_keep_legacy_mode_and_bind_new_settings_to_their_cell() {
        let mut flight = Flight {
            target: [0, 64, 0],
            before: "minecraft:air".into(),
            after: "create:cart_assembler".into(),
            launched: 1,
            arrives: 11,
            materials: Vec::new(),
            other: None,
            assembler_mode: Some(2),
            scroll_value: None,
        };
        let old = fastnbt::to_bytes(&flight).unwrap();
        let decoded: Flight = fastnbt::from_bytes(&old).unwrap();
        assert_eq!(decoded.assembler_mode, Some(2));
        assert_eq!(decoded.scroll_value, None);
        assert!(decoded.valid_scroll());
        flight.assembler_mode = None;
        flight.after = "create:rotation_speed_controller[axis=x]".into();
        flight.scroll_value = Some(-64);
        let saved = fastnbt::to_bytes(&flight).unwrap();
        let mut decoded: Flight = fastnbt::from_bytes(&saved).unwrap();
        assert_eq!(decoded.scroll_value, Some(-64));
        assert!(decoded.valid_scroll());
        decoded.after = "create:creative_motor[facing=up]".into();
        assert!(!decoded.valid_scroll());
        decoded.after = "create:pulse_repeater[facing=north]".into();
        assert!(!decoded.valid_scroll());
        decoded.scroll_value = Some(17);
        assert!(decoded.valid_scroll());
        decoded.assembler_mode = Some(2);
        assert!(!decoded.valid_scroll());
        decoded.assembler_mode = None;
        decoded.other = Some(FlightCell {
            target: [1, 64, 0],
            before: "minecraft:air".into(),
            after: "minecraft:stone".into(),
        });
        assert!(!decoded.valid_scroll());
    }

    #[test]
    fn uses_the_original_minimum_and_distance_curve() {
        let cannon = Pos {
            x: 378,
            y: 100,
            z: 383,
        };
        assert_eq!(duration(cannon, Pos { z: 386, ..cannon }), 10);
        assert_eq!(
            duration(
                cannon,
                Pos {
                    x: 374,
                    y: 100,
                    z: 411
                }
            ),
            21
        );
        assert_eq!(duration(cannon, Pos { z: 483, ..cannon }), 40);
    }
}

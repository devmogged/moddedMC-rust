//! Create 6.0.10's MechanicalMixerBlock and the basin mixing cycle.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_displays::BlockDisplay,
    content::{self, Block, Content, ShapeBox, State, World},
    items::Item,
};
use serde::{Deserialize, Serialize};

use crate::{
    BLOCK_DISPLAYS, CONTENT, ITEMS, STONE, StateIds, basin,
    kinetics::{Kinetics, offset},
    processing_recipes::{BasinProcess, RecipeBook},
};

pub const ID: &str = "create:mechanical_mixer";
const MINIMUM_RPM: f32 = 30.0;
const PROCESSING_STROKE: u8 = 20;
const STROKE_END: u8 = 40;
const DISPLAY_MODELS: [(&str, &str, &str); 2] = [
    (
        "create:mechanical_mixer_pole",
        "Mixer Pole",
        "create:block/mechanical_mixer/pole",
    ),
    (
        "create:mechanical_mixer_head",
        "Mixer Head",
        "create:block/mechanical_mixer/head",
    ),
];

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Mechanical Mixer",
            item_model: "create:item/mechanical_mixer",
            entity: ID,
            states: &[State {
                properties: "",
                physical: STONE,
                model: "create:block/mechanical_mixer/block",
                rotating_model: "create:block/cogwheel_shaftless",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[
                    ShapeBox {
                        min: [0, 0, 0],
                        max: [4, 16, 16],
                    },
                    ShapeBox {
                        min: [12, 0, 0],
                        max: [16, 16, 16],
                    },
                    ShapeBox {
                        min: [4, 0, 0],
                        max: [12, 16, 4],
                    },
                    ShapeBox {
                        min: [4, 0, 12],
                        max: [12, 16, 16],
                    },
                ],
            }],
        },
        None,
    )?;
    for (id, display_name, model) in DISPLAY_MODELS {
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: "",
                item_model: "",
                states: &[State {
                    properties: "",
                    physical: STONE,
                    model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
    }
    ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: "create:whisk",
                display_name: "Whisk",
                carrier: "minecraft:stick",
                model: "create:item/whisk",
            },
        )
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct MixerData {
    #[serde(default)]
    ticks: u8,
    #[serde(default)]
    processing_ticks: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recipe: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Mixer {
    pub data: MixerData,
    displays: [i32; 2],
    angle: f32,
    shown: Option<(f32, f32)>,
    head_countdown: u8,
    last_head_speed: f32,
    last_active: bool,
}

impl Mixer {
    pub(crate) fn moves_basin_contents(&self) -> bool {
        self.data.recipe.is_some() && self.data.ticks <= PROCESSING_STROKE
    }

    pub fn load(data: MixerData) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    pub fn clear(&mut self, world: World<'_>) {
        if let Some(displays) = BLOCK_DISPLAYS.get() {
            for id in self.displays.iter_mut().filter(|id| **id != 0) {
                displays.remove(world, std::mem::take(id));
            }
        }
    }

    fn show(&mut self, world: World<'_>, pos: Pos, rpm: f32) {
        let Some((displays, content)) = BLOCK_DISPLAYS.get().zip(CONTENT.get()) else {
            return;
        };
        let active = self.data.recipe.is_some();
        let tick = self.data.ticks;
        let head_speed = if !active {
            rpm / 2.0
        } else if (15..=PROCESSING_STROKE).contains(&tick) {
            rpm * 2.0
        } else {
            rpm
        };
        let delta = head_speed * std::f32::consts::TAU / 1200.0;
        self.angle = (self.angle + delta).rem_euclid(std::f32::consts::TAU);
        let stroke =
            f32::from(tick.min(STROKE_END.saturating_sub(tick))) / f32::from(PROCESSING_STROKE);
        let down = 7.0 / 16.0
            + if active {
                (1.0 - (stroke * std::f32::consts::PI).cos()) / 2.0
            } else {
                0.0
            };
        let last = self.shown;
        // When idle (constant `down`), interpolate the spinning head across small chords
        // (<= 0.26 rad / ~15 deg, < 0.1 pixel chord deviation) so the client blends smoothly
        // at constant angular speed with fewer metadata packets.
        let steady_idle = !active
            && !self.last_active
            && head_speed != 0.0
            && head_speed.to_bits() == self.last_head_speed.to_bits()
            && last.is_some_and(|(y, _)| y == down);
        let interp_ticks = if !active && head_speed != 0.0 {
            (0.26 / delta.abs()).clamp(1.0, 8.0) as u32
        } else {
            1
        };
        let position = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5);
        for (index, ((model, _, _), id)) in DISPLAY_MODELS
            .into_iter()
            .zip(&mut self.displays)
            .enumerate()
        {
            let head = index == 1;
            if *id != 0
                && last.is_some_and(|(y, angle)| y == down && (!head || angle == self.angle))
            {
                continue;
            }
            if head && *id != 0 && steady_idle && self.head_countdown > 0 {
                self.head_countdown -= 1;
                continue;
            }
            let (angle, transform_interpolation) = if head {
                let target = (self.angle + delta * (interp_ticks - 1) as f32)
                    .rem_euclid(std::f32::consts::TAU);
                self.head_countdown = (interp_ticks - 1) as u8;
                (target, interp_ticks as i32)
            } else {
                (0.0, 1)
            };
            let (sin, cos) = angle.sin_cos();
            let shown = BlockDisplay {
                position,
                translation: [-(cos + sin) * 0.5, -0.5 - down, -(cos - sin) * 0.5],
                rotation: [0.0, (angle / 2.0).sin(), 0.0, (angle / 2.0).cos()],
                scale: [1.0; 3],
                transform_interpolation,
                position_interpolation: 0,
                brightness: -1,
            };
            if (*id == 0 || !displays.update(world, *id, &shown))
                && let Some(state) = content.state(model)
            {
                *id = displays.spawn(world, state, &shown).unwrap_or_default();
            }
        }
        self.shown = Some((down, self.angle));
        self.last_head_speed = head_speed;
        self.last_active = active;
    }
}

pub fn tick(world: World<'_>, time: u64, states: &StateIds, kinetics: &mut Kinetics) {
    if !kinetics.has_kind(crate::kinetics::KindBucket::Mixer) {
        return;
    }
    let Some(book) = crate::processing_recipes::current() else {
        return;
    };
    let positions = kinetics.take_positions_of(crate::kinetics::KindBucket::Mixer);
    for &pos in &positions {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let rpm = be.get_speed();
        let speed = rpm.abs();
        let mixer = be.mixer.get_or_insert_with(Default::default);
        if mixer.data.recipe.is_some() || (speed >= MINIMUM_RPM && time.is_multiple_of(5)) {
            be.dirty |= mixer.data.advance(world, pos, states, speed, &book);
        }
        mixer.show(world, pos, rpm);
    }
    kinetics.recycle_positions(positions);
}

impl MixerData {
    fn advance(
        &mut self,
        world: World<'_>,
        pos: Pos,
        states: &StateIds,
        speed: f32,
        book: &RecipeBook,
    ) -> bool {
        let basin_pos = offset(pos, [0, -2, 0]);
        let mut state = [content::UNLOADED_STATE];
        if !world.read(&[basin_pos], &mut state) || !basin::is_basin(states, state[0]) {
            let changed = self.recipe.is_some() || self.ticks != 0 || self.processing_ticks != 0;
            if changed {
                *self = Self::default();
            }
            return changed;
        }
        let Some(recipe) = self.recipe.as_deref() else {
            let heat = crate::basin_heat::at(world, offset(basin_pos, [0, -1, 0]));
            if let Some(recipe) = basin::Basin::load(world, basin_pos)
                .and_then(|basin| book.matching_basin(BasinProcess::Mixing, &basin, heat))
            {
                self.recipe = Some(recipe.to_owned());
                return true;
            }
            return false;
        };
        if self.ticks >= STROKE_END {
            *self = Self::default();
            return true;
        }
        if speed < MINIMUM_RPM && self.ticks <= PROCESSING_STROKE {
            let next = (STROKE_END - self.ticks).max(PROCESSING_STROKE + 1);
            let changed = self.ticks != next || self.processing_ticks != 0;
            self.ticks = next;
            self.processing_ticks = 0;
            return changed;
        }
        if self.ticks != PROCESSING_STROKE {
            self.ticks += 1;
            return true;
        }
        let Some(duration) = book.basin_duration(recipe) else {
            self.ticks += 1;
            return true;
        };
        if self.processing_ticks == 0 {
            let speed_factor = if duration > 0 {
                duration as f32 / 100.0
            } else {
                1.0
            };
            self.processing_ticks = ((512.0 / speed) as u32)
                .max(1)
                .ilog2()
                .saturating_mul((15.0 * speed_factor).ceil() as u32)
                .saturating_add(1);
            return true;
        }
        self.processing_ticks -= 1;
        if self.processing_ticks != 0 {
            return true;
        }
        self.ticks += 1;
        let heat = crate::basin_heat::at(world, offset(basin_pos, [0, -1, 0]));
        if let Some(mut basin) = basin::Basin::load(world, basin_pos)
            .and_then(|basin| book.apply_basin(recipe, &basin, heat))
            && basin.save(world, basin_pos)
            && book.can_continue_basin(recipe, &basin, heat)
        {
            self.ticks = PROCESSING_STROKE;
        }
        true
    }
}

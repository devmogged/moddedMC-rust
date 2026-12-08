//! Create 6.0.10's MechanicalMixerBlock and the basin mixing cycle.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_displays::{BlockDisplay, BlockDisplayUpdate},
    content::{self, Block, Content, ShapeBox, State, World},
    items::Item,
};
use serde::{Deserialize, Serialize};

use crate::{
    BLOCK_DISPLAYS, CONTENT, ITEMS, STONE, StateIds, basin,
    kinetics::{Kind, Kinetics, offset},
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
    last_empty_check: Option<(u64, u32)>,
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

    fn collect_show(
        &mut self,
        pos: Pos,
        rpm: f32,
        time: u64,
        updates: &mut Vec<(Pos, usize, &'static str, BlockDisplayUpdate)>,
        spawns: &mut Vec<(Pos, usize, &'static str, BlockDisplay)>,
    ) {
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
        let idle_interval: u64 = if !active && delta != 0.0 {
            (1.5 / delta.abs()).clamp(1.0, 5.0) as u64
        } else {
            1
        };
        let phase = (pos.x.wrapping_mul(31) ^ pos.z) as u64;
        let position = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5);
        for (index, ((model, _, _), &id)) in
            DISPLAY_MODELS.into_iter().zip(&self.displays).enumerate()
        {
            let head = index == 1;
            if id != 0
                && last.is_some_and(|(y, angle)| {
                    y == down
                        && (!head
                            || angle == self.angle
                            || (idle_interval > 1
                                && !time.wrapping_add(phase).is_multiple_of(idle_interval)))
                })
            {
                continue;
            }
            let (angle, interp) = if head {
                if idle_interval > 1 && id != 0 {
                    (
                        (self.angle + delta * (idle_interval as f32 - 1.0))
                            .rem_euclid(std::f32::consts::TAU),
                        idle_interval as i32,
                    )
                } else {
                    (self.angle, 1)
                }
            } else {
                (0.0, 1)
            };
            let (sin, cos) = angle.sin_cos();
            let shown = BlockDisplay {
                position,
                translation: [-(cos + sin) * 0.5, -0.5 - down, -(cos - sin) * 0.5],
                rotation: [0.0, (angle / 2.0).sin(), 0.0, (angle / 2.0).cos()],
                scale: [1.0; 3],
                transform_interpolation: interp,
                position_interpolation: 0,
                brightness: -1,
            };
            if id == 0 {
                spawns.push((pos, index, model, shown));
            } else {
                updates.push((pos, index, model, BlockDisplayUpdate { id, display: shown }));
            }
        }
        self.shown = Some((down, self.angle));
    }
}

pub fn tick(world: World<'_>, time: u64, states: &StateIds, kinetics: &mut Kinetics) {
    let positions = kinetics.positions(|kind| kind == Kind::Mixer);
    if positions.is_empty() {
        return;
    }
    let Some(book) = crate::processing_recipes::current() else {
        return;
    };

    let mut advancing = Vec::new();
    for (idx, &pos) in positions.iter().enumerate() {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let speed = be.get_speed().abs();
        let mixer = be.mixer.get_or_insert_with(Default::default);
        if mixer.data.recipe.is_some() || (speed >= MINIMUM_RPM && time.is_multiple_of(5)) {
            advancing.push((idx, pos, speed));
        }
    }

    if !advancing.is_empty() {
        let mut read_positions = Vec::with_capacity(advancing.len() * 2);
        let mut basin_positions = Vec::with_capacity(advancing.len());
        for &(_, pos, _) in &advancing {
            let basin_pos = offset(pos, [0, -2, 0]);
            basin_positions.push(basin_pos);
            read_positions.push(basin_pos);
            read_positions.push(offset(basin_pos, [0, -1, 0]));
        }
        let mut read_states = vec![content::UNLOADED_STATE; read_positions.len()];
        world.read(&read_positions, &mut read_states);
        let mut basin_versions = vec![0u64; basin_positions.len()];
        let has_versions =
            world.content_entity_versions_batch(&basin_positions, &mut basin_versions);

        for (slot, (_, pos, speed)) in advancing.into_iter().enumerate() {
            let basin_pos = basin_positions[slot];
            let basin_state = read_states[slot * 2];
            let heat_state = read_states[slot * 2 + 1];
            let basin_version = basin_versions[slot];
            let Some(be) = kinetics.get_mut(pos) else {
                continue;
            };
            let mixer = be.mixer.get_or_insert_with(Default::default);
            if !basin::is_basin(states, basin_state) {
                let before = mixer.data.clone();
                mixer.data = MixerData::default();
                mixer.last_empty_check = None;
                be.dirty |= mixer.data != before;
                continue;
            }
            if mixer.data.recipe.is_none()
                && has_versions
                && mixer.last_empty_check == Some((basin_version, heat_state))
            {
                continue;
            }
            let before = mixer.data.clone();
            mixer.data.advance_loaded(world, basin_pos, speed, &book);
            if mixer.data.recipe.is_none() && has_versions {
                mixer.last_empty_check = Some((basin_version, heat_state));
            } else {
                mixer.last_empty_check = None;
            }
            be.dirty |= mixer.data != before;
        }
    }

    let mut updates = Vec::new();
    let mut spawns = Vec::new();
    for pos in positions {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let rpm = be.get_speed();
        let mixer = be.mixer.get_or_insert_with(Default::default);
        mixer.collect_show(pos, rpm, time, &mut updates, &mut spawns);
    }
    let Some((displays, content)) = BLOCK_DISPLAYS.get().zip(CONTENT.get()) else {
        return;
    };
    if !updates.is_empty() {
        let batch: Vec<BlockDisplayUpdate> = updates.iter().map(|(_, _, _, u)| *u).collect();
        let mut applied = vec![0u8; batch.len()];
        displays.update_batch(world, &batch, &mut applied);
        for ((pos, index, model, update), ok) in updates.into_iter().zip(applied) {
            if ok == 0 {
                spawns.push((pos, index, model, update.display));
            }
        }
    }
    for (pos, index, model, shown) in spawns {
        if let Some(state) = content.state(model)
            && let Some(be) = kinetics.get_mut(pos)
            && let Some(mixer) = &mut be.mixer
        {
            mixer.displays[index] = displays.spawn(world, state, &shown).unwrap_or_default();
        }
    }
}

impl MixerData {
    fn advance_loaded(&mut self, world: World<'_>, basin_pos: Pos, speed: f32, book: &RecipeBook) {
        let Some(recipe) = self.recipe.as_deref() else {
            let heat = crate::basin_heat::at(world, offset(basin_pos, [0, -1, 0]));
            if let Some(recipe) = basin::Basin::load(world, basin_pos)
                .and_then(|basin| book.matching_basin(BasinProcess::Mixing, &basin, heat))
            {
                self.recipe = Some(recipe.to_owned());
            }
            return;
        };
        if self.ticks >= STROKE_END {
            *self = Self::default();
            return;
        }
        if speed < MINIMUM_RPM && self.ticks <= PROCESSING_STROKE {
            self.ticks = (STROKE_END - self.ticks).max(PROCESSING_STROKE + 1);
            self.processing_ticks = 0;
            return;
        }
        if self.ticks != PROCESSING_STROKE {
            self.ticks += 1;
            return;
        }
        let Some(duration) = book.basin_duration(recipe) else {
            self.ticks += 1;
            return;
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
            return;
        }
        self.processing_ticks -= 1;
        if self.processing_ticks != 0 {
            return;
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
    }
}

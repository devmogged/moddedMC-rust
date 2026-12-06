//! Shaft-driven Cuckoo Clock from Create 6.0.10.
use std::collections::HashMap;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{DayTime, ShapeBox},
    content::{self, Block, Content, ContentEvent, State, World},
    stacks::ItemDisplay,
};

use crate::{
    DIRECTIONS, EFFECTS, StateIds,
    display_model::ModelDisplay,
    kinetic_gauge::shaft_towards,
    kinetics::{Kind, Kinetics, face_axis},
    steam_engine::{compose, rotate_vector, spin},
};

pub(crate) const ID: &str = "create:cuckoo_clock";
const MYSTERIOUS: &str = "create:mysterious_cuckoo_clock";
const SURPRISE_FRAME: u8 = 50;

const fn block_id(mysterious: bool) -> &'static str {
    if mysterious { MYSTERIOUS } else { ID }
}
const FACES: [u8; 4] = [2, 3, 4, 5];
const BASE_ROTATION: [i16; 4] = [0, 180, 270, 90];
const SHAPE: [ShapeBox; 1] = [ShapeBox {
    min: [1, 0, 1],
    max: [15, 19, 15],
}];

fn properties(face: u8) -> String {
    format!("facing={}", DIRECTIONS[usize::from(face)])
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_variant(content, registry, false)?;
    register_variant(content, registry, true)
}

fn register_variant(
    content: Content,
    registry: &mut Registry<'_>,
    mysterious: bool,
) -> Result<(), RegistrationError> {
    let properties = FACES.map(properties);
    let states = std::array::from_fn::<_, 4, _>(|i| State {
        properties: &properties[i],
        physical: "minecraft:oak_planks",
        model: "create:block/cuckoo_clock/block",
        rotating_model: "create:block/shaft_half",
        x: 0,
        y: BASE_ROTATION[i],
        orientation: crate::motor_orientation(FACES[i] ^ 1),
        shape: &SHAPE,
    });
    content.add_block(
        registry,
        &Block {
            id: block_id(mysterious),
            display_name: if mysterious {
                "Mysterious Cuckoo Clock"
            } else {
                "Cuckoo Clock"
            },
            entity: ID,
            item_model: if mysterious {
                "create:item/mysterious_cuckoo_clock"
            } else {
                "create:item/cuckoo_clock"
            },
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for mysterious in [false, true] {
        for face in FACES {
            states.add(
                content,
                block_id(mysterious),
                &properties(face),
                Some(Kind::CuckooClock(face, mysterious)),
            );
        }
    }
}

pub(crate) fn place(
    states: &StateIds,
    neighbors: &[u32; 7],
    yaw: f32,
    mysterious: bool,
) -> Option<u32> {
    // Iterate.horizontalDirections is north, east, south, west.
    let mut shafts = [2, 5, 3, 4]
        .into_iter()
        .filter(|&face| shaft_towards(states, neighbors, face));
    let preferred = shafts
        .next_back()
        .filter(|face| shafts.all(|other| face_axis(*face) == face_axis(other)));
    let face = preferred.unwrap_or_else(|| crate::nearest_looking_direction(yaw, 0.0)) ^ 1;
    states.lookup(&format!("{}[{}]", block_id(mysterious), properties(face)))
}

pub(crate) fn hours_minutes(day_ticks: i64) -> (i64, i64) {
    let time = day_ticks % 24_000;
    ((time / 1_000 + 6) % 24, time % 1_000 * 60 / 1_000)
}

pub(crate) fn display_time(day: DayTime, cycle24: bool) -> String {
    let (hour, minute) = hours_minutes(day.ticks);
    let (mut display_hour, mut display_minute) = (hour, minute / 5 * 5);
    if !cycle24 {
        display_hour = (hour + 11) % 12 + 1;
    }
    if day.fixed_time {
        display_hour = i64::from(crate::belt_inventory::next_int(70)) + 24;
        display_minute = i64::from(crate::belt_inventory::next_int(40)) + 60;
    }
    let suffix = if cycle24 {
        ""
    } else if hour < 12 {
        " am"
    } else {
        " pm"
    };
    format!("{display_hour:2}:{display_minute:02}{suffix}")
}

pub(crate) fn stopwatch(started: i64, now: i64) -> String {
    let total = now.wrapping_sub(started) as i32 / 20;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours == 0 {
        format!("{minutes:2}:{seconds:02}")
    } else {
        format!("{hours:2}:{minutes:02}:{seconds:02}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Figure {
    Pig,
    Creeper,
    Surprise,
}

impl Figure {
    const fn interval(self) -> u8 {
        if matches!(self, Self::Surprise) {
            3
        } else {
            15
        }
    }
}

fn figure_at(hour: i64, minute: i64) -> Option<Figure> {
    match (hour, minute) {
        (12, 0..5) => Some(Figure::Pig),
        (18, 32..36) => Some(Figure::Creeper),
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct Clocks(HashMap<Pos, Clock>);

#[derive(Default)]
struct Clock {
    hands: [ModelDisplay; 2],
    doors: [ModelDisplay; 2],
    figure: ModelDisplay,
    animation: Option<(Figure, u8)>,
    angles: [f32; 2],
    last_facing: Option<u8>,
}

impl Clocks {
    pub(crate) fn event(&mut self, world: World<'_>, states: &StateIds, event: &ContentEvent) {
        if event.reason != content::UNLOADED
            && matches!(states.kind(event.state), Some(Kind::CuckooClock(..)))
        {
            self.0.entry(event.position).or_default();
        } else if let Some(mut clock) = self.0.remove(&event.position) {
            for display in clock.hands.iter_mut().chain(&mut clock.doors) {
                display.clear(world);
            }
            clock.figure.clear(world);
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, kinetics: &Kinetics, tick: u64) -> Vec<Pos> {
        let mut surprises = Vec::new();
        if self.0.is_empty() {
            return surprises;
        }
        let Some(day) = world.day_time() else {
            return surprises;
        };
        for (&pos, clock) in &mut self.0 {
            let Some(be) = kinetics.get(pos) else {
                continue;
            };
            let Kind::CuckooClock(face, mysterious) = be.kind else {
                continue;
            };
            if clock.tick(
                world,
                pos,
                (face, mysterious),
                be.get_speed() != 0.0,
                day,
                tick,
            ) {
                surprises.push(pos);
            }
        }
        surprises
    }
}

pub(crate) fn detonate(world: World<'_>, states: &StateIds, pos: Pos) {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state)
        || !matches!(states.kind(state[0]), Some(Kind::CuckooClock(_, true)))
    {
        return;
    }
    let Some(effects) = EFFECTS.get() else { return };
    let center = [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5);
    world.destroy(pos, false);
    effects.block_explosion(world, center, 3.0, false, "create:cuckoo_surprise");
}

impl Clock {
    fn tick(
        &mut self,
        world: World<'_>,
        pos: Pos,
        (face, mysterious): (u8, bool),
        turning: bool,
        day: DayTime,
        tick: u64,
    ) -> bool {
        let center = [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5);
        let turned = self.last_facing != Some(face);
        self.last_facing = Some(face);
        let previous_angles = self.angles;
        let previous_animation = self.animation;
        if turning {
            let multiplier = if day.fixed_time { 24 } else { 1 };
            let (hour, minute) = hours_minutes(day.ticks.wrapping_mul(multiplier));
            for (angle, goal) in self.angles.iter_mut().zip([hour % 12 * 30, minute * 6]) {
                let delta = (goal as f32 - *angle + 180.0).rem_euclid(360.0) - 180.0;
                *angle += delta * 0.2;
            }
            if day.fixed_time {
                ticking_sound(world, center, tick, 3);
            } else if let Some((figure, frame)) = self.animation {
                if figure == Figure::Surprise && frame + 1 == SURPRISE_FRAME {
                    self.animation = None;
                    return true;
                }
                play_animation(world, center, figure, frame);
                self.animation = (frame <= 100).then_some((figure, frame + 1));
            } else if let Some(figure) = figure_at(hour, minute) {
                self.animation = Some((if mysterious { Figure::Surprise } else { figure }, 0));
            } else {
                ticking_sound(world, center, tick, 16);
            }
        }
        let yaw = spin(
            1,
            [270.0f32, 90.0, 0.0, 180.0][usize::from(face - 2)].to_radians(),
        );
        if turned || previous_angles != self.angles {
            for (i, part) in ["hour_hand", "minute_hand"].into_iter().enumerate() {
                self.hands[i].show_exterior(
                    world,
                    part_model(part),
                    &part_transform(
                        center,
                        yaw,
                        spin(0, self.angles[i].to_radians()),
                        [-0.375, -0.125, 0.0],
                    ),
                );
            }
        }
        if !turned && previous_animation == self.animation {
            return false;
        }
        let angle = self
            .animation
            .map_or(0.0, |(figure, frame)| door_angle(frame, figure.interval()));
        for (i, (part, sign)) in [("left_door", -1.0), ("right_door", 1.0)]
            .into_iter()
            .enumerate()
        {
            self.doors[i].show_exterior(
                world,
                part_model(part),
                &part_transform(
                    center,
                    yaw,
                    spin(1, sign * angle.to_radians()),
                    [-0.375, -0.5, sign * 0.125],
                ),
            );
        }
        if let Some((figure, _)) = self.animation {
            let part = match figure {
                Figure::Pig => "pig",
                Figure::Creeper | Figure::Surprise => "creeper",
            };
            let shift = rotate_vector(yaw, [0.625 - angle / 270.0, 0.0, 0.0]);
            self.figure.show_exterior(
                world,
                part_model(part),
                &ItemDisplay {
                    position: std::array::from_fn(|i| center[i] + f64::from(shift[i])),
                    rotation: compose(yaw, spin(1, std::f32::consts::PI)),
                    context: 0,
                    scale: 1.0,
                    interpolation: 1,
                },
            );
        } else {
            self.figure.clear(world);
        }
        false
    }
}

fn part_model(part: &str) -> &'static str {
    match part {
        "hour_hand" => "create:moddedmc/parts/cuckoo_clock/hour_hand",
        "minute_hand" => "create:moddedmc/parts/cuckoo_clock/minute_hand",
        "left_door" => "create:moddedmc/parts/cuckoo_clock/left_door",
        "right_door" => "create:moddedmc/parts/cuckoo_clock/right_door",
        "pig" => "create:moddedmc/parts/cuckoo_clock/pig",
        _ => "create:moddedmc/parts/cuckoo_clock/creeper",
    }
}

fn part_transform(
    center: [f64; 3],
    yaw: [f32; 4],
    rotation: [f32; 4],
    pivot: [f32; 3],
) -> ItemDisplay {
    let moved = rotate_vector(rotation, pivot);
    let delta = rotate_vector(yaw, std::array::from_fn(|i| pivot[i] - moved[i]));
    ItemDisplay {
        position: std::array::from_fn(|i| center[i] + f64::from(delta[i])),
        rotation: compose(compose(yaw, rotation), spin(1, std::f32::consts::PI)),
        context: 0,
        scale: 1.0,
        interpolation: 1,
    }
}

fn door_angle(frame: u8, interval: u8) -> f32 {
    let third = i32::from(interval / 3);
    for phase in (30..=60).step_by(usize::from(interval)) {
        let local = i32::from(frame) - phase;
        if (-third..0).contains(&local) {
            return (local + 5) as f32 * 27.0;
        }
        if (0..third).contains(&local) {
            return 135.0;
        }
        if (third..(2 * third)).contains(&local) {
            return (10 - local) as f32 * 27.0;
        }
    }
    0.0
}

fn play_animation(world: World<'_>, pos: [f64; 3], figure: Figure, frame: u8) {
    match frame {
        1 => sound(world, pos, "minecraft:block.note_block.chime", 2.0, 0.5),
        21 => sound(
            world,
            pos,
            "minecraft:block.note_block.chime",
            2.0,
            0.793701,
        ),
        40 if figure == Figure::Surprise => {
            sound(world, pos, "minecraft:entity.tnt.primed", 1.0, 1.0)
        }
        _ => {}
    }
    if figure == Figure::Surprise
        && frame > 30
        && let Some(effects) = EFFECTS.get()
    {
        let smoke = pos.map(|coordinate| {
            coordinate + f64::from(crate::belt_inventory::next_int(1 << 20)) / f64::from(1 << 20)
                - 0.5
        });
        effects.particles(world, "minecraft:large_smoke", smoke, [0.0; 3], 0.0, 1);
    }
    let interval = figure.interval();
    let third = i32::from(interval / 3);
    for phase in (30..=60).step_by(usize::from(interval)) {
        let local = i32::from(frame) - phase;
        if local == -third {
            sound(world, pos, "minecraft:block.chest.open", 0.0625, 2.0);
        } else if local == 0 {
            if figure == Figure::Pig {
                sound(world, pos, "minecraft:entity.pig.ambient", 0.25, 1.0);
            } else {
                sound(world, pos, "minecraft:entity.creeper.hurt", 0.25, 3.0);
            }
        } else if local == third {
            sound(world, pos, "minecraft:block.chest.close", 0.0625, 2.0);
        }
    }
}

fn ticking_sound(world: World<'_>, pos: [f64; 3], tick: u64, interval: u64) {
    if tick.is_multiple_of(interval) {
        let pitch = if tick.is_multiple_of(interval * 2) {
            2.0
        } else {
            1.5
        };
        sound(world, pos, "minecraft:block.note_block.hat", 0.0625, pitch);
    }
}

fn sound(world: World<'_>, pos: [f64; 3], id: &str, volume: f32, pitch: f32) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(world, pos, id, 4, volume, pitch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_windows_follow_natural_world_time() {
        assert_eq!(hours_minutes(0), (6, 0));
        assert_eq!(hours_minutes(30_083), (12, 4));
        assert_eq!(figure_at(12, 4), Some(Figure::Pig));
        assert_eq!(figure_at(12, 5), None);
        assert_eq!(figure_at(18, 31), None);
        assert_eq!(figure_at(18, 32), Some(Figure::Creeper));
        assert_eq!(figure_at(18, 36), None);
        assert_eq!(hours_minutes(18_000), (0, 0));
    }
}

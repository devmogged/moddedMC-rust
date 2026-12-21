//! Create 6.0.10's shaft-mounted speed and stress gauges.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::ShapeBox,
    content::{Block, Content, Placement, State, World},
};

use crate::{
    DIRECTIONS, KineticData, STONE, StateIds,
    kinetics::{Be, Kind, MAX_ROTATION_SPEED, directional_shaft_axis, face_axis, positive},
};

pub const SPEED: &str = "create:speedometer";
pub const STRESS: &str = "create:stressometer";
const MEDIUM_SPEED: f32 = 30.0;
const FAST_SPEED: f32 = 100.0;
const MAX_DIAL: f32 = 1.125;

// GaugeGenerator emits a different wall model orientation for each shaft alignment.
const ROTATIONS: [[(i16, i16); 6]; 2] = [
    [(180, 0), (0, 0), (90, 270), (90, 90), (0, 180), (0, 0)],
    [(180, 90), (0, 90), (0, 270), (0, 90), (90, 180), (90, 0)],
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Gauge {
    pub(crate) facing: u8,
    pub(crate) along_first: bool,
    pub(crate) kind: GaugeType,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GaugeType {
    Speed,
    Stress,
}

impl GaugeType {
    const ALL: [Self; 2] = [Self::Speed, Self::Stress];

    const fn id(self) -> &'static str {
        match self {
            Self::Speed => SPEED,
            Self::Stress => STRESS,
        }
    }

    const fn assets(self) -> (&'static str, &'static str) {
        match self {
            Self::Speed => ("Speedometer", "create:item/speedometer"),
            Self::Stress => ("Stressometer", "create:item/stressometer"),
        }
    }
}

impl Gauge {
    fn variants(kind: GaugeType) -> impl Iterator<Item = Self> {
        [true, false].into_iter().flat_map(move |along_first| {
            (0..6).map(move |facing| Self {
                facing,
                along_first,
                kind,
            })
        })
    }

    pub(crate) const fn axis(self) -> u8 {
        directional_shaft_axis(self.facing, self.along_first)
    }

    fn properties(self) -> String {
        format!(
            "axis_along_first={},facing={}",
            self.along_first,
            DIRECTIONS[usize::from(self.facing)],
        )
    }

    fn shape(self) -> [ShapeBox; 2] {
        let facing_axis = usize::from(face_axis(self.facing));
        let shaft_axis = usize::from(self.axis());
        let cross_axis = 3 - facing_axis - shaft_axis;
        let oriented = |face: (i16, i16), shaft: (i16, i16), cross: (i16, i16)| {
            let mut ranges = [(0, 0); 3];
            ranges[facing_axis] = if positive(self.facing) {
                face
            } else {
                (16 - face.1, 16 - face.0)
            };
            ranges[shaft_axis] = shaft;
            ranges[cross_axis] = cross;
            ShapeBox {
                min: ranges.map(|bounds| bounds.0),
                max: ranges.map(|bounds| bounds.1),
            }
        };
        [
            oriented((0, 2), (0, 16), (1, 15)),
            oriented((2, 14), (1, 15), (2, 14)),
        ]
    }

    pub(crate) fn dial(self, be: &Be) -> (f32, Option<i32>) {
        match self.kind {
            GaugeType::Speed => speed_dial(be.get_speed()),
            GaugeType::Stress => stress_dial(be),
        }
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for kind in GaugeType::ALL {
        let rows: Vec<_> = Gauge::variants(kind)
            .map(|gauge| (gauge, gauge.properties(), gauge.shape()))
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(gauge, properties, shape)| {
                let (x, y) = ROTATIONS[usize::from(gauge.along_first)][usize::from(gauge.facing)];
                State {
                    properties,
                    physical: STONE,
                    model: if face_axis(gauge.facing) == 1 {
                        "create:block/gauge/base"
                    } else {
                        "create:block/gauge/base_wall"
                    },
                    rotating_model: "create:block/shaft",
                    x,
                    y,
                    orientation: crate::relay_orientation(gauge.axis()),
                    shape,
                }
            })
            .collect();
        let (display_name, item_model) = kind.assets();
        content.add_block(
            registry,
            &Block {
                id: kind.id(),
                display_name,
                entity: kind.id(),
                item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for kind in GaugeType::ALL {
        for gauge in Gauge::variants(kind) {
            states.add(
                content,
                kind.id(),
                &gauge.properties(),
                Some(Kind::Gauge(gauge)),
            );
        }
    }
}

pub(crate) fn placed(
    args: &Placement<'_>,
    mut gauge: Gauge,
    look: u8,
    states: &StateIds,
    neighbors: &[u32; 7],
) -> Option<u32> {
    let face = args.face;
    let horizontal = crate::nearest_looking_direction(args.yaw, 0.0);
    let horizontal_is_x = face_axis(horizontal) == 0;
    if shaft_towards(states, neighbors, face ^ 1) {
        (gauge.facing, gauge.along_first) = match face_axis(face) {
            0 => (if positive(look) { 2 } else { 3 }, true),
            1 => (horizontal ^ 1, horizontal_is_x),
            _ => (if positive(look) { 4 } else { 5 }, false),
        };
    } else {
        gauge.facing = face;
        gauge.along_first =
            crate::deployer::shaft_alignment(face, !horizontal_is_x, states, neighbors);
    }
    states.lookup(&format!("{}[{}]", gauge.kind.id(), gauge.properties()))
}

pub(crate) fn shaft_towards(states: &StateIds, neighbors: &[u32; 7], side: u8) -> bool {
    states
        .kind(neighbors[usize::from(side)])
        .is_some_and(|kind| kind.has_shaft_towards(side ^ 1))
}

fn speed_dial(speed: f32) -> (f32, Option<i32>) {
    let speed = speed.abs();
    let value = if speed < MEDIUM_SPEED {
        0.45 * speed / MEDIUM_SPEED
    } else if speed < FAST_SPEED {
        0.45 + 0.30 * (speed - MEDIUM_SPEED) / (FAST_SPEED - MEDIUM_SPEED)
    } else {
        0.75 + (MAX_DIAL - 0.75) * (speed - FAST_SPEED) / (MAX_ROTATION_SPEED - FAST_SPEED)
    };
    let color = [0x000000, 0x22ff22, 0x0084ff, 0xff55ff][speed_level(speed)];
    (value, Some(mix(color, 0xffffff, 0.25)))
}

pub(crate) fn speed_level(speed: f32) -> usize {
    if speed >= FAST_SPEED {
        3
    } else if speed >= MEDIUM_SPEED {
        2
    } else if speed >= 1.0 {
        1
    } else {
        0
    }
}

fn stress_dial(be: &Be) -> (f32, Option<i32>) {
    if !crate::server_settings::stress_enabled() {
        return (0.0, None);
    }
    if be.overstressed {
        return (MAX_DIAL, Some(0xff0000));
    }
    if be.capacity == 0.0 || be.speed == 0.0 {
        return (0.0, None);
    }
    let value = be.stress / be.capacity;
    let color = if value <= 0.0 {
        None
    } else if value < 0.5 {
        Some(mix(0x00ff00, 0xffff00, value * 2.0))
    } else if value < 1.0 {
        Some(mix(0xffff00, 0xff0000, value * 2.0 - 1.0))
    } else {
        Some(0xff0000)
    };
    (value, color)
}

fn mix(from: i32, to: i32, amount: f32) -> i32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let from = ((from >> shift) & 255) as f32;
        let to = ((to >> shift) & 255) as f32;
        color | (((from + (to - from) * amount) as i32) << shift)
    })
}

fn comparator(dial: f32) -> u8 {
    (dial * 14.0).clamp(0.0, 15.0).ceil() as u8
}

pub(crate) fn comparator_output(world: World<'_>, pos: Pos) -> u8 {
    crate::advancements::block_data(world, pos)
        .map(|fields| {
            comparator(crate::release_saved_fields::gauge::SavedFields::read(&fields).dial)
        })
        .unwrap_or(0)
}

pub(crate) fn save_kinetics(
    world: World<'_>,
    pos: Pos,
    gauge: Gauge,
    be: &Be,
    data: &KineticData,
) -> bool {
    let Ok(Value::Compound(mut fields)) = fastnbt::to_value(data) else {
        return false;
    };
    let previous = crate::advancements::block_data(world, pos).unwrap_or_default();
    let previous_signal =
        comparator(crate::release_saved_fields::gauge::SavedFields::read(&previous).dial);
    let (dial, color) = gauge.dial(be);
    let color = color
        .map(Value::Int)
        .or_else(|| previous.get("Color").cloned())
        .unwrap_or(Value::Int(0));
    crate::release_saved_fields::gauge::SavedFields { dial }.write_to(&mut fields);
    fields.insert("Color".into(), color);
    if !crate::advancements::write_block_data(world, pos, &fields) {
        return false;
    }
    if comparator(dial) != previous_signal {
        world.update_comparator_output(pos);
    }
    true
}

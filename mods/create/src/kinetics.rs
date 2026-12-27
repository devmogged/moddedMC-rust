//! Create 6.0.10's kinetic propagation and stress: `RotationPropagator`, `KineticNetwork`,
//! `KineticBlockEntity` and `GeneratingKineticBlockEntity`, ported method by method so the same
//! placements give the same speeds, sources, networks and broken blocks.

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::collections::VecDeque;

use moddedmc_api::Pos;

use crate::{
    belt_inventory::{BeltInventory, Chain},
    chain_drive::{self, Drive},
};

/// `Direction.values()`: down, up, north, south, west, east.
pub const FACES: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
const DOWN: u8 = 0;
const UP: u8 = 1;
const NORTH: u8 = 2;

/// `CKinetics.maxRotationSpeed` default.
pub const MAX_ROTATION_SPEED: f32 = 256.0;
/// `CKinetics.kineticValidationFrequency` default.
const KINETIC_VALIDATION_FREQUENCY: i32 = 60;
const CHAIN_GEARSHIFT_LAZY_TICK_RATE: u8 = 40;
/// `RotationPropagator.MAX_FLICKER_SCORE`.
const MAX_FLICKER_SCORE: i32 = 128;
/// The `limit` Create's belt chain walks use.
const MAX_CHAIN_WALK: usize = 1000;
/// `CreativeMotorBlockEntity.DEFAULT_SPEED`.
pub const DEFAULT_SPEED: i32 = 16;

pub const fn face_axis(face: u8) -> u8 {
    [1, 1, 2, 2, 0, 0][face as usize]
}

/// DirectionalAxisKineticBlock.getRotationAxis.
pub const fn directional_shaft_axis(facing: u8, along_first: bool) -> u8 {
    match face_axis(facing) {
        0 if along_first => 1,
        0 => 2,
        _ if along_first => 0,
        1 => 2,
        _ => 1,
    }
}

/// LinearActuatorBlockEntity.getMovementSpeed before direction and range.
pub fn actuator_speed(rpm: f32) -> f32 {
    const RPM_PER_BLOCK_PER_TICK: f32 = 512.0;
    const MAX_MOVEMENT_SPEED: f32 = 0.49;
    (rpm / RPM_PER_BLOCK_PER_TICK).clamp(-MAX_MOVEMENT_SPEED, MAX_MOVEMENT_SPEED)
}

pub const fn positive(face: u8) -> bool {
    face % 2 == 1
}

pub fn offset(pos: Pos, [x, y, z]: [i32; 3]) -> Pos {
    pos.offset(x, y, z)
}

const fn diff(from: Pos, to: Pos) -> [i32; 3] {
    [to.x - from.x, to.y - from.y, to.z - from.z]
}

/// `Direction.getNearest(int, int, int)`: the first direction with the largest positive dot
/// product, north for a zero vector.
fn nearest(diff: [i32; 3]) -> u8 {
    let mut best = NORTH;
    let mut score = 0;
    for (face, normal) in FACES.iter().enumerate() {
        let dot = diff[0] * normal[0] + diff[1] * normal[1] + diff[2] * normal[2];
        if dot > score {
            score = dot;
            best = face as u8;
        }
    }
    best
}

/// One kinetic block state, as the propagator sees it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Shaft(u8),
    /// A shaft-connected node registered by an independent add-on.
    Addon {
        axis: u8,
        shaft_faces: u8,
        generator: bool,
    },
    PoweredShaft(u8),
    Small(u8),
    Large(u8),
    EncasedCogwheel(crate::encased_cogwheel::Cogwheel),
    /// Facing.
    Motor(u8),
    WaterWheel(u8),
    LargeWaterWheel(u8),
    HandCrank(u8),
    ValveHandle(u8),
    Crafter(crate::crafter::CrafterBlock),
    DisplayBoard(u8),
    Gearbox(u8),
    Gauge(crate::kinetic_gauge::Gauge),
    CuckooClock(u8, bool),
    WeightedEjector(u8),
    SpeedController(u8),
    ChainDrive(Drive),
    ChainConveyor,
    /// Axis and `powered`.
    Clutch(u8, bool),
    Gearshift(u8, bool),
    SequencedGearshift(crate::sequenced_gearshift::Gearshift),
    EncasedShaft(u8),
    Flywheel(u8),
    Turntable,
    Arm(bool),
    Press(u8),
    Deployer {
        facing: u8,
        along_first: bool,
    },
    Mixer,
    /// Mechanical pump axis derived from FACING, powered by small-cog meshing.
    Pump(u8),
    HosePulley(u8),
    Valve(u8),
    Fan(u8),
    Bearing(u8),
    Windmill(u8),
    Drill(u8),
    Saw(crate::saw::SawBlock),
    Clockwork(u8),
    Piston(crate::piston::PistonBlock),
    GantryShaft(crate::gantry::Shaft),
    GantryCarriage(crate::gantry::Carriage),
    Pulley(u8),
    Elevator(u8),
    Millstone,
    Backtank,
    Wheel(u8),
    Belt(Belt),
}

/// Indexed buckets for kinetic block kinds queried by per-tick subsystems.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum KindBucket {
    Addon = 0,
    Arm,
    Bearing,
    Crafter,
    Wheel,
    Deployer,
    DrillOrSaw,
    Elevator,
    Pulley,
    Fan,
    HosePulley,
    Pump,
    Valve,
    GantryShaft,
    GantryCarriage,
    ChainConveyor,
    Millstone,
    Mixer,
    Piston,
    Press,
    SpeedController,
    PoweredShaft,
    FluidWheel,
    Belt,
    WeightedEjector,
}

impl KindBucket {
    const COUNT: usize = 25;
}

impl Kind {
    pub const fn bucket(self) -> Option<KindBucket> {
        match self {
            Self::Addon { .. } => Some(KindBucket::Addon),
            Self::Arm(_) => Some(KindBucket::Arm),
            Self::Bearing(_) | Self::Windmill(_) | Self::Clockwork(_) => Some(KindBucket::Bearing),
            Self::Crafter(_) => Some(KindBucket::Crafter),
            Self::Wheel(_) => Some(KindBucket::Wheel),
            Self::Deployer { .. } => Some(KindBucket::Deployer),
            Self::Drill(_) | Self::Saw(_) => Some(KindBucket::DrillOrSaw),
            Self::Elevator(_) => Some(KindBucket::Elevator),
            Self::Pulley(_) => Some(KindBucket::Pulley),
            Self::Fan(_) => Some(KindBucket::Fan),
            Self::HosePulley(_) => Some(KindBucket::HosePulley),
            Self::Pump(_) => Some(KindBucket::Pump),
            Self::Valve(_) => Some(KindBucket::Valve),
            Self::GantryShaft(_) => Some(KindBucket::GantryShaft),
            Self::GantryCarriage(_) => Some(KindBucket::GantryCarriage),
            Self::ChainConveyor => Some(KindBucket::ChainConveyor),
            Self::Millstone => Some(KindBucket::Millstone),
            Self::Mixer => Some(KindBucket::Mixer),
            Self::Piston(_) => Some(KindBucket::Piston),
            Self::Press(_) => Some(KindBucket::Press),
            Self::SpeedController(_) => Some(KindBucket::SpeedController),
            Self::PoweredShaft(_) => Some(KindBucket::PoweredShaft),
            Self::WaterWheel(_) | Self::LargeWaterWheel(_) => Some(KindBucket::FluidWheel),
            Self::Belt(_) => Some(KindBucket::Belt),
            Self::WeightedEjector(_) => Some(KindBucket::WeightedEjector),
            _ => None,
        }
    }
}

/// `BeltSlope`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slope {
    Horizontal,
    Upward,
    Downward,
    Vertical,
    Sideways,
}

impl Slope {
    pub const ALL: [Self; 5] = [
        Self::Horizontal,
        Self::Upward,
        Self::Downward,
        Self::Vertical,
        Self::Sideways,
    ];

    pub const fn name(self) -> &'static str {
        crate::release_block_defaults::BELT_SLOPE[self as usize]
    }

    pub const fn diagonal(self) -> bool {
        matches!(self, Self::Upward | Self::Downward)
    }
}

/// `BeltPart`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part {
    Start,
    Middle,
    End,
    Pulley,
}

impl Part {
    pub const ALL: [Self; 4] = [Self::Start, Self::Middle, Self::End, Self::Pulley];

    pub const fn name(self) -> &'static str {
        crate::release_block_defaults::BELT_PART[self as usize]
    }
}

#[cfg(test)]
#[test]
fn released_belt_state_names_keep_native_variant_order() {
    assert_eq!(
        Slope::ALL.map(Slope::name),
        ["horizontal", "upward", "downward", "vertical", "sideways"]
    );
    assert_eq!(
        Part::ALL.map(Part::name),
        ["start", "middle", "end", "pulley"]
    );
}

/// A belt segment's `HORIZONTAL_FACING`, `SLOPE` and `PART`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Belt {
    pub facing: u8,
    pub slope: Slope,
    pub part: Part,
}

impl Belt {
    /// `BeltBlock.nextSegmentPosition`.
    pub const fn next_segment(self, pos: Pos, forward: bool) -> Option<Pos> {
        if matches!(
            (self.part, forward),
            (Part::End, true) | (Part::Start, false)
        ) {
            return None;
        }
        let offset = if forward { 1 } else { -1 };
        if matches!(self.slope, Slope::Vertical) {
            let up = if positive(self.facing) {
                offset
            } else {
                -offset
            };
            return Some(Pos {
                y: pos.y + up,
                ..pos
            });
        }
        let [x, _, z] = FACES[self.facing as usize];
        let pos = Pos {
            x: pos.x + x * offset,
            y: pos.y,
            z: pos.z + z * offset,
        };
        Some(match self.slope {
            Slope::Upward => Pos {
                y: pos.y + offset,
                ..pos
            },
            Slope::Downward => Pos {
                y: pos.y - offset,
                ..pos
            },
            _ => pos,
        })
    }

    /// `BeltBlockEntity.hasPulley`.
    pub const fn has_pulley(self) -> bool {
        !matches!(self.part, Part::Middle)
    }
}

impl Kind {
    /// `IRotate.getRotationAxis`.
    pub const fn axis(self) -> u8 {
        match self {
            Self::Addon { axis, .. } => axis,
            Self::EncasedCogwheel(cog) => cog.axis,
            Self::Shaft(axis)
            | Self::PoweredShaft(axis)
            | Self::Small(axis)
            | Self::Large(axis)
            | Self::Gearbox(axis)
            | Self::SpeedController(axis)
            | Self::Clutch(axis, _)
            | Self::Gearshift(axis, _)
            | Self::EncasedShaft(axis)
            | Self::Flywheel(axis)
            | Self::Wheel(axis)
            | Self::LargeWaterWheel(axis)
            | Self::Pulley(axis)
            | Self::Valve(axis) => axis,
            Self::ChainDrive(drive) => drive.axis,
            Self::SequencedGearshift(gear) => gear.axis(),
            Self::Deployer {
                facing,
                along_first,
            } => directional_shaft_axis(facing, along_first),
            Self::Pump(facing) => face_axis(facing),
            Self::DisplayBoard(facing) | Self::CuckooClock(facing, _) => face_axis(facing),
            Self::WeightedEjector(facing) => 2 - face_axis(facing),
            Self::Saw(block) => block.axis(),
            Self::Gauge(gauge) => gauge.axis(),
            Self::Crafter(crafter) => face_axis(crafter.facing),
            Self::HosePulley(facing) => face_axis(crate::fluids::hose_pulley::shaft_side(facing)),
            Self::Motor(f) => crate::release_stress::CREATIVE_MOTOR_SHAFT[f as usize].0,
            Self::HandCrank(f) => crate::release_stress::HAND_CRANK_SHAFT[f as usize].0,
            Self::Fan(f) => crate::release_stress::ENCASED_FAN_SHAFT[f as usize].0,
            Self::Press(axis) => crate::release_stress::MECHANICAL_PRESS_SHAFT[axis as usize].0,
            Self::WaterWheel(facing)
            | Self::ValveHandle(facing)
            | Self::Bearing(facing)
            | Self::Windmill(facing)
            | Self::Drill(facing)
            | Self::Clockwork(facing) => face_axis(facing),
            Self::Elevator(facing) => crate::elevator::shaft_axis(facing),
            Self::Turntable
            | Self::Millstone
            | Self::Backtank
            | Self::Mixer
            | Self::Arm(_)
            | Self::ChainConveyor => 1,
            Self::Piston(block) => block.shaft_axis(),
            Self::GantryShaft(shaft) => face_axis(shaft.facing),
            Self::GantryCarriage(carriage) => carriage.axis(),
            // BeltBlock.getRotationAxis: sideways belts turn on Y, others on the facing's
            // clockwise axis.
            Self::Belt(belt) => match belt.slope {
                Slope::Sideways => 1,
                _ if face_axis(belt.facing) == 2 => 0,
                _ => 2,
            },
        }
    }

    /// `IRotate.hasShaftTowards`.
    pub const fn has_shaft_towards(self, face: u8) -> bool {
        match self {
            Self::Addon { shaft_faces, .. } => shaft_faces & (1 << face) != 0,
            Self::EncasedCogwheel(cog) => cog.has_shaft(face),
            Self::Motor(f) => {
                crate::release_stress::CREATIVE_MOTOR_SHAFT[f as usize].1 & (1 << face) != 0
            }
            Self::HandCrank(f) => {
                crate::release_stress::HAND_CRANK_SHAFT[f as usize].1 & (1 << face) != 0
            }
            Self::Fan(f) => {
                crate::release_stress::ENCASED_FAN_SHAFT[f as usize].1 & (1 << face) != 0
            }
            Self::Press(axis) => {
                crate::release_stress::MECHANICAL_PRESS_SHAFT[axis as usize].1 & (1 << face) != 0
            }
            Self::Pump(_)
            | Self::Mixer
            | Self::Crafter(_)
            | Self::DisplayBoard(_)
            | Self::Arm(_) => false,
            Self::HosePulley(facing) => crate::fluids::hose_pulley::shaft_side(facing) == face,
            Self::ValveHandle(facing)
            | Self::Bearing(facing)
            | Self::Windmill(facing)
            | Self::Drill(facing)
            | Self::Clockwork(facing)
            | Self::CuckooClock(facing, _) => facing ^ 1 == face,
            Self::Saw(block) if block.horizontal() => block.facing ^ 1 == face,
            Self::Gearbox(axis) => face_axis(face) != axis,
            Self::Turntable | Self::Millstone => face == DOWN,
            Self::Backtank => face == UP,
            Self::Belt(belt) => face_axis(face) == self.axis() && belt.has_pulley(),
            _ => face_axis(face) == self.axis(),
        }
    }

    pub(crate) const fn small_cog(self) -> bool {
        matches!(
            self,
            Self::Small(_)
                | Self::Pump(_)
                | Self::Millstone
                | Self::Mixer
                | Self::Crafter(_)
                | Self::DisplayBoard(_)
                | Self::Arm(_)
        ) || matches!(self, Self::EncasedCogwheel(cog) if !cog.large())
    }

    pub(crate) const fn large_cog(self) -> bool {
        matches!(self, Self::Large(_)) || matches!(self, Self::EncasedCogwheel(cog) if cog.large())
    }

    /// `DirectionalShaftHalvesBlockEntity`: the blocks whose axis modifier depends on the source.
    const fn shaft_halves(self) -> bool {
        matches!(
            self,
            Self::Gearbox(_) | Self::Clutch(..) | Self::Gearshift(..) | Self::SequencedGearshift(_)
        )
    }

    /// Per-block capacity from the original Registrate provider.
    pub fn capacity(self) -> f32 {
        use crate::release_stress as released;
        match self {
            Self::Motor(_) => released::CREATIVE_MOTOR_CAPACITY.value(),
            Self::WaterWheel(_) => released::WATER_WHEEL_CAPACITY.value(),
            Self::LargeWaterWheel(_) => released::LARGE_WATER_WHEEL_CAPACITY.value(),
            Self::HandCrank(_) => released::HAND_CRANK_CAPACITY.value(),
            Self::ValveHandle(_) => released::COPPER_VALVE_HANDLE_CAPACITY.value(),
            Self::Windmill(_) => released::WINDMILL_BEARING_CAPACITY.value(),
            _ => 0.0,
        }
    }

    const fn generator(self) -> bool {
        self.fluid_wheel()
            || matches!(
                self,
                Self::Motor(_)
                    | Self::HandCrank(_)
                    | Self::ValveHandle(_)
                    | Self::Windmill(_)
                    | Self::PoweredShaft(_)
                    | Self::Addon {
                        generator: true,
                        ..
                    }
            )
    }

    pub(crate) const fn is_crank(self) -> bool {
        matches!(self, Self::HandCrank(_) | Self::ValveHandle(_))
    }

    pub const fn fluid_wheel(self) -> bool {
        matches!(self, Self::WaterWheel(_) | Self::LargeWaterWheel(_))
    }

    pub const fn is_bearing(self) -> bool {
        matches!(
            self,
            Self::Bearing(_) | Self::Windmill(_) | Self::Clockwork(_)
        )
    }

    pub(crate) fn same_block(self, other: Self) -> bool {
        match (self, other) {
            (Self::ChainDrive(a), Self::ChainDrive(b)) => {
                a.powered.is_some() == b.powered.is_some()
            }
            (Self::EncasedCogwheel(a), Self::EncasedCogwheel(b)) => a.family == b.family,
            _ => std::mem::discriminant(&self) == std::mem::discriminant(&other),
        }
    }

    /// `KineticBlock.areStatesKineticallyEquivalent`; belts also keep their `PART`.
    pub fn equivalent(self, other: Self) -> bool {
        let same_part = match (self, other) {
            (Self::Belt(a), Self::Belt(b)) => a.part == b.part,
            (Self::EncasedCogwheel(a), Self::EncasedCogwheel(b)) => a == b,
            (Self::Fan(a), Self::Fan(b))
            | (Self::Bearing(a), Self::Bearing(b))
            | (Self::Windmill(a), Self::Windmill(b))
            | (Self::Drill(a), Self::Drill(b))
            | (Self::HosePulley(a), Self::HosePulley(b))
            | (Self::Clockwork(a), Self::Clockwork(b))
            | (Self::ValveHandle(a), Self::ValveHandle(b)) => a == b,
            (Self::Saw(a), Self::Saw(b)) => a.facing == b.facing,
            (Self::Piston(a), Self::Piston(b)) => a == b,
            (Self::GantryShaft(a), Self::GantryShaft(b)) => {
                a.facing == b.facing && a.powered == b.powered
            }
            (Self::GantryCarriage(a), Self::GantryCarriage(b)) => a == b,
            _ => true,
        };
        self.same_block(other) && self.axis() == other.axis() && same_part
    }

    /// `canPropagateDiagonally`: small cogs and sloped belts.
    const fn propagates_diagonally(self) -> bool {
        match self {
            Self::Small(_) | Self::Millstone => true,
            Self::EncasedCogwheel(cog) => !cog.large(),
            Self::Belt(belt) => belt.slope.diagonal(),
            _ => false,
        }
    }

    /// `getPotentialNeighbourLocations` offsets: the six faces, then `addPropagationLocations`
    /// (small cogs: their in-plane diagonals; large cogs: every edge neighbour).
    fn neighbour_offsets(self) -> Vec<[i32; 3]> {
        let mut offsets = FACES.to_vec();
        if self.propagates_diagonally() || self.large_cog() {
            // BlockPos.betweenClosedStream order: x fastest, then y, then z.
            for z in -1..=1 {
                for y in -1..=1 {
                    for x in -1..=1 {
                        let step = [x, y, z];
                        if x * x + y * y + z * z != 2 {
                            continue;
                        }
                        if !self.large_cog() && step[usize::from(self.axis())] != 0 {
                            continue;
                        }
                        offsets.push(step);
                    }
                }
            }
        }
        offsets
    }
}

/// `BeltMovementHandler.TransportedEntityInfo`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Passenger {
    pub ticks_since_last_collision: i32,
    pub last_pos: Pos,
    pub last_state: u32,
}

impl Passenger {
    pub const fn new(collision: Pos, belt: u32) -> Self {
        Self {
            ticks_since_last_collision: 0,
            last_pos: collision,
            last_state: belt,
        }
    }
}

/// The saved and live fields of one `KineticBlockEntity`.
#[derive(Clone, Debug)]
pub struct Be {
    pub kind: Kind,
    // The registry block is more specific than Kind (e.g. the two Backtanks).
    // Set at load/physical replacement, never serialized or looked up on ticks.
    registered_impact: f32,
    pub(crate) advancement_owner: Option<Box<crate::advancements::MachineOwner>>,
    pub(crate) addon: Option<crate::addon_kinetics::Node>,
    pub(crate) serial: u64,
    pub speed: f32,
    pub(crate) sequence: Option<crate::sequenced_gearshift::Context>,
    pub(crate) gearshift: Option<Box<crate::sequenced_gearshift::Program>>,
    pub(crate) valve_handle: Option<crate::valve_handle::Turn>,
    pub source: Option<Pos>,
    pub network: Option<i64>,
    pub capacity: f32,
    pub stress: f32,
    pub network_size: i32,
    pub overstressed: bool,
    pub last_stress_applied: f32,
    pub last_capacity_provided: f32,
    /// The generator's input, such as a motor's scroll value or a wheel's flow score.
    pub generated: i32,
    pub(crate) chain_signal: u8,
    pub(crate) conveyor: Option<Box<crate::logistics_chain::Conveyor>>,
    chain_signal_ticks: u8,
    flicker_tally: i32,
    update_speed: bool,
    validation_countdown: i32,
    network_dirty: bool,
    re_activate_source: bool,
    initialized: bool,
    /// Changed since the last save: write the NBT and the rendered speed.
    pub dirty: bool,
    /// `BeltBlockEntity` chain fields; `controller` is `None` before `initBelt`.
    pub controller: Option<Pos>,
    pub belt_length: i32,
    pub belt_index: i32,
    pub(crate) belt_casing: crate::belt_casing::Casing,
    /// A belt controller's entities by id, created on its first moving tick.
    pub passengers: Option<HashMap<i32, Passenger>>,
    /// A belt controller's items, created when the first one arrives.
    pub inventory: Option<BeltInventory>,
    pub press: Option<crate::press::PressingBehaviour>,
    pub deployer: Option<Box<crate::deployer::Deployer>>,
    pub(crate) arm: Option<Box<crate::arm::Arm>>,
    pub(crate) crafter: Option<Box<crate::crafter::Crafter>>,
    pub mixer: Option<Box<crate::mixer::Mixer>>,
    pub valve: Option<crate::fluids::valve::Pointer>,
    pub(crate) powered_shaft: Option<Box<crate::steam_engine::PoweredShaftData>>,
    pub fan: Option<Box<crate::fan::AirCurrent>>,
    pub bearing: Option<Box<crate::bearing::MechanicalBearing>>,
    pub piston: Option<Box<crate::piston::MechanicalPiston>>,
    pub gantries: Vec<crate::gantry::GantryContraption>,
    pub last_gantry_shaft: Option<(crate::gantry::Shaft, f32)>,
    pub pulley: Option<Box<crate::pulley::RopePulley>>,
    pub millstone: Option<Box<crate::millstone::Millstone>>,
    pub(crate) block_breaking: Option<crate::drill::Stationary>,
    pub(crate) saw_processing: Option<Box<crate::saw_processing::Processing>>,
}

impl Be {
    /// A block entity as constructed, before its first tick.
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            registered_impact: 0.0,
            advancement_owner: None,
            addon: None,
            serial: 0,
            speed: 0.0,
            sequence: None,
            gearshift: matches!(kind, Kind::SequencedGearshift(_)).then(Box::default),
            valve_handle: matches!(kind, Kind::ValveHandle(_)).then(Default::default),
            source: None,
            network: None,
            capacity: 0.0,
            stress: 0.0,
            network_size: 0,
            overstressed: false,
            last_stress_applied: 0.0,
            last_capacity_provided: 0.0,
            generated: if kind.fluid_wheel() || kind.is_crank() || matches!(kind, Kind::Windmill(_))
            {
                0
            } else if matches!(kind, Kind::SpeedController(_)) {
                crate::speed_controller::DEFAULT_SPEED
            } else {
                DEFAULT_SPEED
            },
            chain_signal: 0,
            conveyor: matches!(kind, Kind::ChainConveyor).then(Box::default),
            chain_signal_ticks: 0,
            flicker_tally: 0,
            update_speed: true,
            validation_countdown: 0,
            network_dirty: false,
            re_activate_source: false,
            initialized: false,
            dirty: true,
            controller: None,
            belt_length: 0,
            belt_index: 0,
            belt_casing: crate::belt_casing::Casing::None,
            inventory: None,
            arm: None,
            passengers: None,
            fan: None,
            bearing: None,
            piston: None,
            gantries: Vec::new(),
            last_gantry_shaft: None,
            pulley: None,
            millstone: None,
            block_breaking: None,
            saw_processing: None,
            valve: None,
            powered_shaft: matches!(kind, Kind::PoweredShaft(_)).then(Box::default),
            mixer: None,
            press: if matches!(kind, Kind::Press(_)) {
                Some(crate::press::PressingBehaviour::new(
                    crate::press::PressingData::EMPTY,
                ))
            } else {
                None
            },
            deployer: None,
            crafter: matches!(kind, Kind::Crafter(_)).then(Box::default),
        }
    }

    /// `BeltBlockEntity.getController`.
    pub fn controller_or(&self, pos: Pos) -> Pos {
        self.controller.unwrap_or(pos)
    }

    /// `CreativeMotorBlockEntity.getGeneratedSpeed`: `convertToDirection(value, facing)`.
    pub fn generated_speed(&self) -> f32 {
        match self.kind {
            Kind::Addon { .. } => self.addon.map_or(0.0, |node| node.drive.generated_rpm),
            Kind::Motor(facing) if positive(facing) => self.generated as f32,
            Kind::Motor(_) => -(self.generated as f32),
            Kind::Windmill(_) => self.generated as f32,
            Kind::PoweredShaft(_) => self
                .powered_shaft
                .as_ref()
                .map_or(0.0, |shaft| shaft.output().0 as f32),
            Kind::HandCrank(facing) | Kind::ValveHandle(facing) => {
                let direction = if positive(facing) { 1 } else { -1 };
                (self.generated.signum() * direction * crate::hand_crank::SPEED) as f32
            }
            Kind::WaterWheel(_) => (self.generated.signum() * crate::water_wheel::SPEED) as f32,
            Kind::LargeWaterWheel(_) => {
                (self.generated.signum() * crate::large_water_wheel::SPEED) as f32
            }
            _ => 0.0,
        }
    }

    fn is_source(&self) -> bool {
        self.generated_speed() != 0.0
    }

    /// `getSpeed`: zero while the network is overstressed.
    pub const fn get_speed(&self) -> f32 {
        if self.overstressed { 0.0 } else { self.speed }
    }

    /// Only the BeltBlockEntity at the saved physical controller position pays stress.
    /// A noncontroller (including an uninitialized segment) still transmits rotation.
    pub(crate) fn effective_impact(&self, pos: Pos) -> f32 {
        if matches!(self.kind, Kind::Belt(_)) && self.controller != Some(pos) {
            return 0.0;
        }
        self.addon
            .map_or(self.registered_impact, |node| node.drive.impact)
    }

    fn calculate_stress_applied(&mut self, pos: Pos) -> f32 {
        self.last_stress_applied = self.effective_impact(pos);
        self.last_stress_applied
    }

    fn calculate_added_stress_capacity(&mut self) -> f32 {
        self.last_capacity_provided = self.addon.map_or_else(
            || {
                self.powered_shaft
                    .as_ref()
                    .map_or_else(|| self.kind.capacity(), |shaft| shaft.output().1)
            },
            |node| node.drive.capacity,
        );
        self.last_capacity_provided
    }

    fn on_speed_changed(&mut self, previous: f32) {
        let from_or_to_zero = (previous == 0.0) != (self.get_speed() == 0.0);
        let direction_swap = !from_or_to_zero && signum(previous) != signum(self.get_speed());
        if from_or_to_zero || direction_swap {
            self.flicker_tally += 5;
        }
        if let Kind::Bearing(_) = self.kind
            && let Some(bearing) = &mut self.bearing
        {
            bearing.data.sequenced_angle_limit = self
                .sequence
                .and_then(|sequence| sequence.angle(self.speed));
        }
        let distance = self
            .sequence
            .and_then(|sequence| sequence.distance(self.speed));
        if let Some(piston) = &mut self.piston {
            piston.data.sequenced_offset_limit = distance;
        }
        if let Kind::Pulley(_) = self.kind
            && let Some(pulley) = &mut self.pulley
        {
            pulley.data.sequenced_offset_limit = distance;
        }
        self.dirty = true;
    }

    /// `clearKineticInformation`.
    fn clear(&mut self) {
        self.speed = 0.0;
        self.sequence = None;
        self.source = None;
        self.network = None;
        self.overstressed = false;
        self.stress = 0.0;
        self.capacity = 0.0;
        self.last_stress_applied = 0.0;
        self.last_capacity_provided = 0.0;
        // BeltBlockEntity.clearKineticInformation
        if matches!(self.kind, Kind::Belt(_)) {
            self.belt_length = 0;
            self.belt_index = 0;
            self.controller = None;
        }
    }
}

/// Java's `Math.signum` for the comparisons the propagator makes.
const fn signum(value: f32) -> i8 {
    if value > 0.0 {
        1
    } else if value < 0.0 {
        -1
    } else {
        0
    }
}

#[derive(Default)]
struct Network {
    initialized: bool,
    /// Position to (block entity serial, capacity or impact at 1 RPM).
    sources: HashMap<Pos, (u64, f32)>,
    members: HashMap<Pos, (u64, f32)>,
    current_capacity: f32,
    current_stress: f32,
    unloaded_capacity: f32,
    unloaded_stress: f32,
    unloaded_members: i32,
}

impl Network {
    fn size(&self) -> i32 {
        self.unloaded_members + self.members.len() as i32
    }
}

/// What the propagator needs from the world beyond the kinetic blocks it tracks.
pub trait Level {
    /// `Level.destroyBlock(pos, true)`.
    fn destroy(&mut self, pos: Pos);
    fn has_neighbor_signal(&self, pos: Pos) -> bool;
    fn best_neighbor_signal(&self, pos: Pos) -> u8;
    fn is_loaded(&self, pos: Pos) -> bool;
    /// Replace the block state with `kind` without neighbor updates (clutch and gearshift
    /// `POWERED` toggles).
    fn set_kind(&mut self, pos: Pos, kind: Kind);
    /// `Level.setBlock(pos, state, UPDATE_ALL)` with `kind`'s default state (keeping water),
    /// or air.
    fn replace(&mut self, pos: Pos, kind: Option<Kind>);
}

/// The kinetic block entities and networks of one world.
#[derive(Default)]
pub struct Kinetics {
    pub(crate) rail_updates: crate::trains::RailUpdates,
    pub(crate) signal_updates: crate::trains::signal::SignalUpdates,
    pub(crate) train_runtime: crate::trains::TrainRuntime,
    pub(crate) mounted_carts: crate::cart_assembler_mounted::MountedCarts,
    pub(crate) pending_wheel_parts: HashSet<Pos>,
    pub blaze_burners: HashMap<Pos, crate::blaze_burner::Burner>,
    pub depots: HashMap<Pos, crate::depot::DepotBehaviour>,
    pub(crate) basin_visuals: crate::basin::Visuals,
    pub(crate) threshold_switches: HashMap<Pos, crate::threshold_switch::Switch>,
    pub(crate) content_observers: HashMap<Pos, crate::content_observer::Observer>,
    pub(crate) redstone_links: HashMap<Pos, crate::redstone_link::Link>,
    pub(crate) analog_lever_visuals: HashMap<Pos, crate::analog_lever::Visual>,
    pub(crate) brass_diodes: HashMap<Pos, crate::brass_diodes::Data>,
    pub(crate) redstone_memory: HashMap<Pos, u64>,
    pub(crate) desk_bells: crate::desk_bell::Active,
    pub(crate) large_bells: crate::large_bells::Active,
    pub(crate) vaults: crate::item_vault::Connectivity,
    pub(crate) placards: crate::placard::Active,
    pub(crate) hatches: crate::item_hatch::Active,
    pub(crate) creative_crates: crate::creative_crate::Visuals,
    pub(crate) nixies: crate::nixie_tube::Active,
    pub(crate) display_links: crate::display_link::Active,
    pub(crate) display_boards: crate::display_board::Active,
    pub(crate) clipboards: crate::clipboard::Active,
    pub(crate) sliding_doors: crate::sliding_door_visual::StationaryDoors,
    pub(crate) addon_doors: crate::sliding_door_visual::StationaryDoors,
    pub item_drains: HashMap<Pos, crate::fluids::item_drain::ItemDrain>,
    pub hose_pulleys: crate::fluids::hose_pulley::HosePulleys,
    pub spouts: HashMap<Pos, crate::fluids::spout::Spout>,
    pub fluid_tanks: crate::fluids::tank_connectivity::Connectivity,
    pub(crate) smart_pipes: HashMap<Pos, crate::fluids::smart_pipe::SmartPipe>,
    pub(crate) pipe_fittings: crate::fluids::fittings::Active,
    pub(crate) portable_interfaces: crate::portable_interface::Stationary,
    pub(crate) valve_pointers: HashMap<Pos, crate::fluids::valve::PointerDisplay>,
    pub(crate) boilers: crate::fluids::boiler::Boilers,
    pub(crate) steam_engines: HashMap<Pos, crate::steam_engine::Engine>,
    pub(crate) steam_displays: HashMap<Pos, crate::steam_engine::SteamDisplays>,
    pub(crate) steam_whistles: HashMap<Pos, crate::steam_whistle::Whistle>,
    pub(crate) backtanks: crate::backtank::Runtime,
    pub(crate) kinetic_gauges: crate::kinetic_gauge_visual::Visuals,
    pub(crate) cuckoo_clocks: crate::cuckoo_clock::Clocks,
    pub chutes: crate::chute::Chutes,
    pub funnels: crate::funnel::Funnels,
    pub(crate) tunnels: HashMap<Pos, crate::belt_tunnel::Tunnel>,
    pub(crate) brass_tunnels: HashMap<Pos, crate::brass_tunnel::TunnelData>,
    pub(crate) pending_tunnel_casings: Vec<Pos>,
    pub crushers: HashMap<Pos, crate::crusher::Controller>,
    pub(crate) crusher_wheel_displays: rustc_hash::FxHashMap<Pos, crate::crusher::WheelDisplay>,
    pub recipes: Option<std::sync::Arc<crate::processing_recipes::RecipeBook>>,
    /// Every subsystem scans this each tick, so it uses a fast hasher.
    pub(crate) bes: rustc_hash::FxHashMap<Pos, Be>,
    pub(crate) weighted_ejector_views: rustc_hash::FxHashMap<Pos, crate::weighted_ejector::View>,
    /// Tick order, `(position, serial)`, in insertion order like the level's ticker list.
    order: Vec<(Pos, u64)>,
    /// Reusable tick-order scratch buffer to avoid a per-tick Vec allocation.
    scratch_order: Vec<(Pos, u64)>,
    /// Reusable position scratch buffer to avoid per-tick Vec<Pos> allocations.
    scratch_positions: Vec<Pos>,
    /// Per-kind position indices in ascending serial (ticker) order for O(k) subsystem ticks.
    by_kind: [Vec<(Pos, u64)>; KindBucket::COUNT],
    networks: HashMap<i64, Network>,
    next_serial: u64,
    /// Block ticks scheduled one tick ahead (gearshift and clutch re-attach).
    scheduled: Vec<Pos>,
    /// Belt inventories whose controller left since the last tick.
    dropped: Vec<Dropped>,
    pub dropped_millstones: Vec<(Pos, Box<crate::millstone::Millstone>)>,
    pub(crate) deployer_displays: HashMap<Pos, crate::deployer::HandDisplays>,
    pub(crate) deployer_actors: HashMap<Pos, moddedmc_api::connectionless_player::Actor>,
    pub(crate) belt_casing_displays: HashMap<Pos, crate::belt_casing::CasingDisplay>,
    pub dropped_deployers: Vec<(Pos, fastnbt::Value)>,
    pub(crate) dropped_arms: Vec<(Pos, fastnbt::Value)>,
    pub(crate) arm_displays: HashMap<Pos, crate::arm_display::ArmDisplay>,
    pub(crate) saw_blades: HashMap<Pos, crate::display_model::ModelDisplay>,
    pub(crate) speed_controller_brackets: HashMap<Pos, (u8, crate::display_model::ModelDisplay)>,
    pub(crate) brackets: crate::bracket::Active,
    pub(crate) encased_cogwheel_visuals: crate::encased_cogwheel::Visuals,
    pub(crate) gearshift_visuals: crate::sequenced_gearshift::Visuals,
    pub(crate) contraption_control_views: crate::contraption_controls::Stationary,
    pub(crate) chain_package_visuals: crate::logistics_chain::PackageVisuals,
    pub(crate) chain_riders: HashMap<i32, crate::logistics_chain::Rider>,
    pub(crate) pending_arm_points: HashMap<(i32, Pos), crate::arm::PendingPoints>,
    pub(crate) placed_arm_points: Vec<(Pos, Vec<crate::arm::Selection>)>,
    pub(crate) machine_placers: HashMap<Pos, [u8; 16]>,
    pub dropped_bearings: Vec<(Pos, u8, Box<crate::bearing::MechanicalBearing>)>,
    pub dropped_gantries: Vec<crate::gantry::GantryContraption>,
    pub dropped_pulleys: Vec<(Pos, Box<crate::pulley::RopePulley>)>,
    pub dropped_pistons: Vec<(
        Pos,
        crate::piston::PistonBlock,
        Box<crate::piston::MechanicalPiston>,
    )>,
}

/// A belt inventory whose controller was removed (`eject`, as `BeltBlockEntity.destroy`) or
/// unloaded.
pub struct Dropped {
    pub chain: Chain,
    pub inventory: BeltInventory,
    pub eject: bool,
}

enum Step {
    Continue,
    Return,
    /// Recurse into the position, then continue this loop.
    Descend(Pos),
    /// Recurse into the position, then return.
    Replace(Pos),
}

struct Frame {
    pos: Pos,
    serial: u64,
    neighbours: Vec<Pos>,
    index: usize,
}

/// `BlockPos.asLong`.
pub const fn packed(pos: Pos) -> i64 {
    ((pos.x as i64 & 0x3ff_ffff) << 38)
        | ((pos.z as i64 & 0x3ff_ffff) << 12)
        | (pos.y as i64 & 0xfff)
}

impl Kinetics {
    pub fn get(&self, pos: Pos) -> Option<&Be> {
        self.bes.get(&pos)
    }

    pub fn get_mut(&mut self, pos: Pos) -> Option<&mut Be> {
        self.bes.get_mut(&pos)
    }

    pub fn has_kind(&self, bucket: KindBucket) -> bool {
        !self.by_kind[bucket as usize].is_empty()
    }

    pub fn iter_kind(&self, bucket: KindBucket) -> impl Iterator<Item = Pos> + '_ {
        self.by_kind[bucket as usize].iter().map(|&(pos, _)| pos)
    }

    pub fn take_positions_of(&mut self, bucket: KindBucket) -> Vec<Pos> {
        let entries = &self.by_kind[bucket as usize];
        if entries.is_empty() {
            return Vec::new();
        }
        let mut buf = std::mem::take(&mut self.scratch_positions);
        buf.clear();
        buf.extend(entries.iter().map(|&(pos, _)| pos));
        buf
    }

    pub fn take_positions_of_two(&mut self, a: KindBucket, b: KindBucket) -> Vec<Pos> {
        let ea = &self.by_kind[a as usize];
        let eb = &self.by_kind[b as usize];
        if ea.is_empty() && eb.is_empty() {
            return Vec::new();
        }
        let mut out = std::mem::take(&mut self.scratch_positions);
        out.clear();
        if ea.is_empty() {
            out.extend(eb.iter().map(|&(pos, _)| pos));
            return out;
        }
        if eb.is_empty() {
            out.extend(ea.iter().map(|&(pos, _)| pos));
            return out;
        }
        out.reserve(ea.len() + eb.len());
        let (mut i, mut j) = (0, 0);
        while i < ea.len() && j < eb.len() {
            if ea[i].1 <= eb[j].1 {
                out.push(ea[i].0);
                i += 1;
            } else {
                out.push(eb[j].0);
                j += 1;
            }
        }
        out.extend(ea[i..].iter().map(|&(pos, _)| pos));
        out.extend(eb[j..].iter().map(|&(pos, _)| pos));
        out
    }

    pub fn recycle_positions(&mut self, mut buf: Vec<Pos>) {
        if buf.capacity() > self.scratch_positions.capacity() {
            buf.clear();
            self.scratch_positions = buf;
        }
    }

    #[allow(dead_code)]
    pub fn positions_of(&self, bucket: KindBucket) -> Vec<Pos> {
        let entries = &self.by_kind[bucket as usize];
        if entries.is_empty() {
            return Vec::new();
        }
        entries.iter().map(|&(pos, _)| pos).collect()
    }

    #[allow(dead_code)]
    pub fn positions_of_two(&self, a: KindBucket, b: KindBucket) -> Vec<Pos> {
        let ea = &self.by_kind[a as usize];
        let eb = &self.by_kind[b as usize];
        if ea.is_empty() {
            return eb.iter().map(|&(pos, _)| pos).collect();
        }
        if eb.is_empty() {
            return ea.iter().map(|&(pos, _)| pos).collect();
        }
        let mut out = Vec::with_capacity(ea.len() + eb.len());
        let (mut i, mut j) = (0, 0);
        while i < ea.len() && j < eb.len() {
            if ea[i].1 <= eb[j].1 {
                out.push(ea[i].0);
                i += 1;
            } else {
                out.push(eb[j].0);
                j += 1;
            }
        }
        out.extend(ea[i..].iter().map(|&(pos, _)| pos));
        out.extend(eb[j..].iter().map(|&(pos, _)| pos));
        out
    }

    fn index_insert(&mut self, kind: Kind, pos: Pos, serial: u64) {
        if let Some(bucket) = kind.bucket() {
            let entries = &mut self.by_kind[bucket as usize];
            if entries.last().is_none_or(|&(_, last)| last < serial) {
                entries.push((pos, serial));
            } else {
                let idx = entries.partition_point(|&(_, s)| s < serial);
                entries.insert(idx, (pos, serial));
            }
        }
    }

    fn index_remove(&mut self, kind: Kind, pos: Pos, serial: u64) {
        if let Some(bucket) = kind.bucket() {
            let entries = &mut self.by_kind[bucket as usize];
            if let Ok(idx) = entries.binary_search_by_key(&serial, |&(_, s)| s)
                && entries[idx].0 == pos
            {
                entries.remove(idx);
                return;
            }
            entries.retain(|&(p, s)| p != pos || s != serial);
        }
    }

    fn index_update_kind(&mut self, old: Kind, new: Kind, pos: Pos, serial: u64) {
        if old.bucket() != new.bucket() {
            self.index_remove(old, pos, serial);
            self.index_insert(new, pos, serial);
        }
    }

    /// Belt controllers with active passengers and non-zero speed, in ticker order.
    pub fn take_belt_passenger_controllers(&mut self) -> Vec<Pos> {
        let entries = &self.by_kind[KindBucket::Belt as usize];
        if entries.is_empty() {
            return Vec::new();
        }
        let mut active = std::mem::take(&mut self.scratch_positions);
        active.clear();
        for &(pos, serial) in entries {
            if let Some(be) = self.bes.get(&pos)
                && be.serial == serial
                && be.controller == Some(pos)
                && be.get_speed() != 0.0
                && be.passengers.as_ref().is_some_and(|p| !p.is_empty())
            {
                active.push(pos);
            }
        }
        active
    }

    /// Belt controllers whose inventory has items or queued insertions, in ticker order.
    ///
    /// Empty belt inventories are updated in place (slope disassembly / direction flip)
    /// without allocating or invoking full tick + display rendering.
    pub fn take_belt_inventory_controllers(&mut self) -> Vec<Pos> {
        let entries = &self.by_kind[KindBucket::Belt as usize];
        if entries.is_empty() {
            return Vec::new();
        }
        let mut active = std::mem::take(&mut self.scratch_positions);
        active.clear();
        for &(pos, serial) in entries {
            let Some(be) = self.bes.get_mut(&pos) else {
                continue;
            };
            if be.serial != serial || be.controller != Some(pos) {
                continue;
            }
            let Kind::Belt(belt) = be.kind else {
                continue;
            };
            let speed = be.get_speed();
            // The released controller ticks its lazily created inventory even
            // when empty. Keep our idle fast path, but remember its first
            // running direction before an item is ever inserted.
            if be.inventory.is_none()
                && be.belt_length >= 2
                && be.belt_index == 0
                && speed.is_finite()
                && speed != 0.0
                && crate::belt_movement::can_transport_objects(belt)
            {
                be.inventory = Some(BeltInventory::default());
            }
            let Some(inv) = be.inventory.as_mut() else {
                continue;
            };
            if inv.is_idle() {
                if !crate::belt_movement::can_transport_objects(belt) {
                    be.inventory = None;
                    be.dirty = true;
                } else if speed != 0.0 {
                    let positive_order =
                        crate::belt_inventory::direction_aware_speed_positive(belt, speed);
                    if inv.positive_order != positive_order {
                        inv.positive_order = positive_order;
                        be.dirty = true;
                    }
                }
                continue;
            }
            active.push(pos);
        }
        active
    }

    pub fn kind(&self, pos: Pos) -> Option<Kind> {
        self.bes.get(&pos).map(|be| be.kind)
    }

    /// Changed block entities awaiting a successful save, reusing `scratch_positions`.
    /// Call `recycle_positions` when done to keep the buffer warm.
    pub fn take_dirty_positions(&mut self) -> Vec<Pos> {
        let mut dirty = std::mem::take(&mut self.scratch_positions);
        dirty.clear();
        for (&pos, be) in &self.bes {
            if be.dirty {
                dirty.push(pos);
            }
        }
        dirty
    }

    /// Take the reusable scratch position buffer (cleared) for temporary per-tick lists.
    /// Call `recycle_positions` when done to keep the allocation warm.
    pub fn take_scratch_positions(&mut self) -> Vec<Pos> {
        let mut buf = std::mem::take(&mut self.scratch_positions);
        buf.clear();
        buf
    }

    pub fn finish_save(&mut self, pos: Pos, saved: bool) {
        if saved && let Some(be) = self.bes.get_mut(&pos) {
            be.dirty = false;
        }
    }

    /// A block entity created by placement or loaded with its saved fields.
    pub fn insert(&mut self, pos: Pos, mut be: Be) {
        if matches!(be.kind, Kind::Arm(_)) && be.arm.is_none() {
            be.arm = Some(Box::default());
        }
        if matches!(be.kind, Kind::Deployer { .. }) && be.deployer.is_none() {
            be.deployer = Some(Box::default());
        }
        if be.kind.is_bearing() && be.bearing.is_none() {
            be.bearing = Some(Box::default());
        }
        if matches!(be.kind, Kind::Piston(_)) && be.piston.is_none() {
            be.piston = Some(Box::default());
        }
        if matches!(be.kind, Kind::Pulley(_) | Kind::Elevator(_)) && be.pulley.is_none() {
            be.pulley = Some(Box::default());
        }
        if be.kind == Kind::Millstone && be.millstone.is_none() {
            be.millstone = Some(Box::default());
        }
        self.next_serial += 1;
        be.serial = self.next_serial;
        let serial = be.serial;
        let kind = be.kind;
        self.order.push((pos, serial));
        if let Some(old) = self.bes.insert(pos, be) {
            self.index_remove(old.kind, pos, old.serial);
        }
        self.index_insert(kind, pos, serial);
    }

    /// Chunk unload: the block entity leaves without `remove()`, as `SmartBlockEntity` skips it.
    pub fn unload(&mut self, pos: Pos) {
        if let Some(be) = self.bes.remove(&pos) {
            self.index_remove(be.kind, pos, be.serial);
            self.drop_inventory(pos, be, false);
        }
    }

    fn drop_inventory(&mut self, pos: Pos, mut be: Be, eject: bool) {
        if eject && let Some(item) = be.arm.take().and_then(|arm| arm.take_held()) {
            self.dropped_arms.push((pos, item));
        }
        self.deployer_actors.remove(&pos);
        if eject && let Some(deployer) = be.deployer.take() {
            if !deployer.busy
                && let Some(item) = deployer.held_item
            {
                self.dropped_deployers.push((pos, item));
            }
            self.dropped_deployers
                .extend(deployer.overflow.into_iter().map(|item| (pos, item)));
        }
        if eject && let Some(millstone) = be.millstone.take() {
            self.dropped_millstones.push((pos, millstone));
        }
        if eject && let Some(bearing) = be.bearing.take() {
            self.dropped_bearings.push((pos, be.kind.axis(), bearing));
        }
        if eject && let (Kind::Piston(block), Some(piston)) = (be.kind, be.piston.take()) {
            self.dropped_pistons.push((pos, block, piston));
        }
        if eject {
            self.dropped_gantries.append(&mut be.gantries);
            if let Some(pulley) = be.pulley.take() {
                self.dropped_pulleys.push((pos, pulley));
            }
        }
        let (Kind::Belt(belt), Some(inventory)) = (be.kind, be.inventory.take()) else {
            return;
        };
        let chain = Chain {
            pos,
            belt,
            length: be.belt_length,
            speed: be.get_speed(),
        };
        self.dropped.push(Dropped {
            chain,
            inventory,
            eject,
        });
    }

    pub fn take_dropped(&mut self) -> Vec<Dropped> {
        std::mem::take(&mut self.dropped)
    }

    /// `KineticBlockEntity.remove()` after its block is gone: leave the network, then
    /// `detachKinetics`.
    pub fn remove(&mut self, level: &mut dyn Level, pos: Pos) {
        let Some(be) = self.detach_removed(level, pos) else {
            return;
        };
        let kind = be.kind;
        self.drop_inventory(pos, be, true);
        if let Kind::Belt(belt) = kind {
            self.remove_belt_neighbours(level, pos, belt);
        }
    }

    /// `BeltBlock.onRemove` skips the chain breakup when `isMoving` is true.
    pub fn remove_moved(&mut self, level: &mut dyn Level, pos: Pos) {
        if let Some(be) = self.detach_removed(level, pos) {
            self.drop_inventory(pos, be, false);
        }
    }

    fn detach_removed(&mut self, level: &mut dyn Level, pos: Pos) -> Option<Be> {
        let be = self.bes.remove(&pos)?;
        self.index_remove(be.kind, pos, be.serial);
        if let Some(id) = be.network {
            self.network_remove(id, pos, be.serial, be.is_source());
        }
        self.handle_removed(level, pos, &be);
        Some(be)
    }

    /// Re-read a coefficient only when a different physical block is placed or loaded.
    pub(crate) fn set_registered_impact(&mut self, pos: Pos, block: &str) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        let impact = crate::release_stress::impact(block);
        if be.registered_impact != impact {
            be.registered_impact = impact;
            self.refresh_member_impact(pos);
        }
    }

    fn refresh_member_impact(&mut self, pos: Pos) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        let Some(id) = be.network else { return };
        // On cold load the saved network id does not imply live membership.
        // silent_add must reconcile its old bookkeeping before the first charge.
        if self
            .networks
            .get(&id)
            .and_then(|n| n.members.get(&pos))
            .is_some_and(|(serial, _)| *serial == be.serial)
        {
            let impact = be.calculate_stress_applied(pos);
            self.update_stress_for(id, pos, impact);
        }
    }

    /// A state change that keeps the block entity (same block, same axis).
    pub fn set_kind(&mut self, pos: Pos, kind: Kind) {
        if let Some(be) = self.bes.get_mut(&pos) {
            let old = be.kind;
            let serial = be.serial;
            be.kind = kind;
            self.index_update_kind(old, kind, pos, serial);
        }
    }

    /// `KineticBlock.updateIndirectNeighbourShapes` after the block changed axis in place.
    pub fn reset(&mut self, pos: Pos, kind: Kind) {
        if let Some(be) = self.bes.get_mut(&pos) {
            let old = be.kind;
            let serial = be.serial;
            be.kind = kind;
            be.clear();
            be.update_speed = true;
            be.dirty = true;
            self.index_update_kind(old, kind, pos, serial);
        }
    }

    /// `GearshiftBlock.neighborChanged` and `ClutchBlock.neighborChanged`.
    pub fn neighbor_changed(&mut self, level: &mut dyn Level, pos: Pos) {
        let Some(kind) = self.kind(pos) else { return };
        let (axis, powered, clutch) = match kind {
            Kind::Clutch(axis, powered) => (axis, powered, true),
            Kind::Gearshift(axis, powered) => (axis, powered, false),
            Kind::ChainDrive(drive) if drive.powered.is_some() => {
                if let Some(be) = self.bes.get_mut(&pos) {
                    be.chain_signal_ticks = 0;
                }
                return;
            }
            _ => return,
        };
        if powered == level.has_neighbor_signal(pos) {
            return;
        }
        let cycled = if clutch {
            Kind::Clutch(axis, !powered)
        } else {
            Kind::Gearshift(axis, !powered)
        };
        if clutch {
            level.set_kind(pos, cycled);
            self.set_kind(pos, cycled);
            self.detach(level, pos, powered);
        } else {
            self.detach(level, pos, true);
            level.set_kind(pos, cycled);
            self.set_kind(pos, cycled);
        }
    }

    /// `GearshiftBlock.detachKinetics`.
    pub(crate) fn detach(&mut self, level: &mut dyn Level, pos: Pos, re_attach_next_tick: bool) {
        let Some(be) = self.bes.get(&pos).cloned() else {
            return;
        };
        self.handle_removed(level, pos, &be);
        if re_attach_next_tick {
            self.scheduled.push(pos);
        }
    }

    /// The creative motor's scroll value changed: `ScrollValueBehaviour` calls
    /// `updateGeneratedRotation`.
    pub fn set_generated(&mut self, level: &mut dyn Level, pos: Pos, rpm: i32) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        be.generated = rpm;
        be.dirty = true;
        self.update_generated_rotation(level, pos);
    }

    /// Change an add-on node's inputs through the same Java generator and
    /// network stress update paths as the built-in sources and consumers.
    pub(crate) fn update_addon(
        &mut self,
        level: &mut dyn Level,
        pos: Pos,
        drive: moddedmc_api::services::create_kinetics::Drive,
    ) -> bool {
        let Some(be) = self.bes.get_mut(&pos) else {
            return false;
        };
        let Some(node) = be.addon.as_mut() else {
            return false;
        };
        let old = node.drive;
        if old.axis != drive.axis
            || old.shaft_faces != drive.shaft_faces
            || old.generator != drive.generator
        {
            return false;
        }
        if old == drive {
            return true;
        }
        node.drive = drive;
        be.dirty = true;
        if drive.generator {
            self.update_generated_rotation(level, pos);
        }
        if old.impact != drive.impact
            && let Some(be) = self.bes.get_mut(&pos)
            && let Some(id) = be.network
        {
            let impact = be.calculate_stress_applied(pos);
            self.update_stress_for(id, pos, impact);
        }
        self.bes.contains_key(&pos)
    }

    pub(crate) fn set_controller_speed(&mut self, level: &mut dyn Level, pos: Pos, rpm: i32) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        if be.generated == rpm {
            return;
        }
        let previous = be.clone();
        be.generated = rpm;
        be.dirty = true;
        self.set_network(pos, None);
        self.handle_removed(level, pos, &previous);
        self.remove_source(pos);
        self.handle_added(level, pos);
    }

    pub(crate) fn reconfigure_chain(&mut self, level: &mut dyn Level, pos: Pos, drive: Drive) {
        let Some(previous) = chain_drive::from_kind(self.kind(pos)) else {
            return;
        };
        if !previous.same_topology(drive) {
            self.reconfigure(level, pos, Kind::ChainDrive(drive));
        } else {
            self.set_kind(pos, Kind::ChainDrive(drive));
        }
    }

    /// KineticBlockEntity.switchToBlockState when a block changes its connections.
    pub(crate) fn reconfigure(&mut self, level: &mut dyn Level, pos: Pos, kind: Kind) {
        self.detach_kinetics(level, pos);
        self.remove_source(pos);
        if let Some(be) = self.bes.get_mut(&pos) {
            let old = be.kind;
            let serial = be.serial;
            be.kind = kind;
            be.update_speed = true;
            be.dirty = true;
            self.index_update_kind(old, kind, pos, serial);
        }
    }

    /// ChainGearshiftBlockEntity.analogSignalChanged.
    fn update_chain_signal(&mut self, level: &mut dyn Level, pos: Pos, mut drive: Drive) {
        let signal = level.best_neighbor_signal(pos);
        let powered = Some(signal != 0);
        if drive.powered != powered {
            drive.powered = powered;
            level.set_kind(pos, Kind::ChainDrive(drive));
            self.set_kind(pos, Kind::ChainDrive(drive));
        }
        if self.bes[&pos].chain_signal != signal {
            self.detach_kinetics(level, pos);
            self.remove_source(pos);
            if let Some(be) = self.bes.get_mut(&pos) {
                be.chain_signal = signal;
                be.dirty = true;
                be.update_speed = true;
            }
        }
    }

    /// One server tick: due block ticks, then every block entity's `tick` in ticker order.
    pub fn tick(&mut self, level: &mut dyn Level) {
        for pos in std::mem::take(&mut self.scheduled) {
            // GearshiftBlock.tick
            if self.bes.contains_key(&pos) {
                self.handle_added(level, pos);
            }
        }
        let mut order = std::mem::take(&mut self.order);
        let mut kept = std::mem::take(&mut self.scratch_order);
        kept.clear();
        for &(pos, serial) in &order {
            let Some(be) = self.bes.get_mut(&pos) else {
                continue;
            };
            if be.serial != serial {
                continue;
            }
            kept.push((pos, serial));
            let is_powered_chain = matches!(
                be.kind,
                Kind::ChainDrive(drive) if drive.powered.is_some()
            );
            if (!is_powered_chain || be.chain_signal_ticks > 0)
                && be.initialized
                && !be.update_speed
                && be.validation_countdown > 0
                && !be.network_dirty
                && !be.re_activate_source
                && !matches!(be.kind, Kind::SequencedGearshift(_))
                && !(matches!(be.kind, Kind::Belt(_)) && be.belt_length == 0)
                && !be.kind.is_crank()
                && be.valve_handle.is_none()
            {
                if is_powered_chain {
                    be.chain_signal_ticks -= 1;
                }
                be.validation_countdown -= 1;
                if be.flicker_tally > 0 {
                    be.flicker_tally -= 1;
                }
            } else {
                self.tick_be(level, pos, serial);
            }
        }
        // Block entities created during this tick were pushed onto the emptied list.
        kept.append(&mut self.order);
        order.clear();
        self.order = kept;
        self.scratch_order = order;
    }

    fn alive(&self, pos: Pos, serial: u64) -> bool {
        self.bes.get(&pos).is_some_and(|be| be.serial == serial)
    }

    fn tick_be(&mut self, level: &mut dyn Level, pos: Pos, serial: u64) {
        // BeltBlockEntity.tick runs initBelt before KineticBlockEntity.tick.
        if matches!(self.bes[&pos].kind, Kind::Belt(_)) && self.bes[&pos].belt_length == 0 {
            self.init_belt(level, pos);
            if !self.alive(pos, serial) {
                return;
            }
        }
        if let Some(be) = self.bes.get_mut(&pos)
            && let Kind::ChainDrive(drive) = be.kind
            && drive.powered.is_some()
        {
            if be.chain_signal_ticks == 0 {
                be.chain_signal_ticks = CHAIN_GEARSHIFT_LAZY_TICK_RATE - 1;
                self.update_chain_signal(level, pos, drive);
                if !self.alive(pos, serial) {
                    return;
                }
            } else {
                be.chain_signal_ticks -= 1;
            }
        }
        // KineticBlockEntity.tick
        if self.bes[&pos].update_speed {
            self.attach(level, pos);
        }
        if !self.alive(pos, serial) {
            return;
        }
        // SmartBlockEntity.tick: initialize on the first tick.
        if !self.bes[&pos].initialized {
            if let Some(be) = self.bes.get_mut(&pos) {
                be.initialized = true;
            }
            self.initialize(level, pos);
            if !self.alive(pos, serial) {
                return;
            }
        }
        let be = self.bes.get_mut(&pos).expect("alive");
        be.validation_countdown -= 1;
        if be.validation_countdown < 0 {
            be.validation_countdown = KINETIC_VALIDATION_FREQUENCY;
            self.validate(level, pos);
            if !self.alive(pos, serial) {
                return;
            }
        }
        let be = self.bes.get_mut(&pos).expect("alive");
        if be.flicker_tally > 0 {
            be.flicker_tally -= 1;
        }
        if be.network_dirty {
            if let Some(id) = be.network {
                self.update_network(id);
            }
            if let Some(be) = self.bes.get_mut(&pos) {
                be.network_dirty = false;
            }
        }
        // GeneratingKineticBlockEntity.tick
        if self.bes.get(&pos).is_some_and(|be| be.re_activate_source) {
            self.update_generated_rotation(level, pos);
            if let Some(be) = self.bes.get_mut(&pos) {
                be.re_activate_source = false;
            }
        }
        if let Some(be) = self.bes.get_mut(&pos)
            && be.kind.is_crank()
            && be.generated != 0
        {
            be.generated -= be.generated.signum();
            be.dirty = true;
            if be.generated == 0 {
                if be.valve_handle.is_some() {
                    be.sequence = None;
                }
                self.update_generated_rotation(level, pos);
            }
        }
        if let Some(be) = self.bes.get_mut(&pos)
            && be.generated == 0
            && let Some(turn) = &mut be.valve_handle
        {
            turn.cooldown = turn.cooldown.saturating_sub(1);
        }
        if matches!(self.kind(pos), Some(Kind::SequencedGearshift(_))) {
            self.tick_gearshift(level, pos);
        }
    }

    fn tick_gearshift(&mut self, level: &mut dyn Level, pos: Pos) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        let Kind::SequencedGearshift(mut gear) = be.kind else {
            return;
        };
        let effective = be.get_speed();
        let Some(program) = &mut be.gearshift else {
            return;
        };
        let previous = program.stamp();
        let active = program.active_index();
        let had_output = program.output_multiplier() != 0.0;
        let edited = program.has_edit();
        let state = program.tick(
            level.has_neighbor_signal(pos),
            gear.state,
            effective,
            be.speed,
        );
        let changed = program.active_index() != active;
        let reconnect = changed && (program.active_index() >= 0 || had_output);
        if changed {
            be.sequence = program.context(be.speed);
        }
        be.dirty |= edited || previous != program.stamp();
        if state != gear.state {
            gear.state = state;
            be.kind = Kind::SequencedGearshift(gear);
            level.set_kind(pos, be.kind);
            be.dirty = true;
        }
        if reconnect {
            self.detach_kinetics(level, pos);
            self.attach(level, pos);
        }
    }

    /// `KineticBlockEntity.initialize`, plus `CreativeMotorBlockEntity.initialize`.
    fn initialize(&mut self, level: &mut dyn Level, pos: Pos) {
        let be = &self.bes[&pos];
        if let Some(id) = be.network {
            let (capacity, stress, size) = (be.capacity, be.stress, be.network_size);
            let initialized = self.networks.get(&id).is_some_and(|n| n.initialized);
            if !initialized {
                self.init_from_te(id, capacity, stress, size);
            }
            self.add_silently(id, pos);
            // Independent DLLs register restored nodes after Create's own
            // tick. A native shaft may already have validated its source and
            // updated totals before the restored add-on joins. Reconcile the
            // real network once this late member is accounted for rather than
            // relying on Java's simultaneous block-entity loading order.
            if self.bes[&pos].addon.is_some() {
                self.update_network(id);
            }
        }
        let be = &self.bes[&pos];
        if be.kind.generator() && (be.source.is_none() || be.generated_speed() > be.speed) {
            self.update_generated_rotation(level, pos);
        }
    }

    fn validate(&mut self, level: &mut dyn Level, pos: Pos) {
        let be = &self.bes[&pos];
        if let Some(source) = be.source {
            if be.network.is_none() {
                self.remove_source(pos);
                return;
            }
            if !level.is_loaded(source) {
                return;
            }
            if self
                .bes
                .get(&source)
                .is_none_or(|source| source.speed == 0.0)
            {
                self.remove_source(pos);
                self.detach_kinetics(level, pos);
            }
            return;
        }
        if be.speed != 0.0 && be.generated_speed() == 0.0 {
            self.bes.get_mut(&pos).expect("validated").speed = 0.0;
        }
    }

    fn attach(&mut self, level: &mut dyn Level, pos: Pos) {
        if let Some(be) = self.bes.get_mut(&pos) {
            be.update_speed = false;
        }
        self.handle_added(level, pos);
    }

    fn detach_kinetics(&mut self, level: &mut dyn Level, pos: Pos) {
        if let Some(be) = self.bes.get(&pos).cloned() {
            self.handle_removed(level, pos, &be);
        }
    }

    // RotationPropagator

    /// `getRotationSpeedModifier`.
    fn rotation_speed_modifier(&self, from: Pos, to: Pos) -> f32 {
        let (Some(from_be), Some(to_be)) = (self.bes.get(&from), self.bes.get(&to)) else {
            return 0.0;
        };
        let (state_from, state_to) = (from_be.kind, to_be.kind);
        let diff = diff(from, to);
        if state_from == Kind::ChainConveyor
            && state_to == Kind::ChainConveyor
            && from_be.conveyor.as_ref().is_some_and(|c| c.connected(diff))
            && to_be
                .conveyor
                .as_ref()
                .is_some_and(|c| c.connected(diff.map(|v| -v)))
        {
            return 1.0;
        }
        let direction = nearest(diff);
        let direction_axis = usize::from(face_axis(direction));
        let aligned_axes = (0..3).all(|axis| axis == direction_axis || diff[axis] == 0);
        let connected_by_axis = aligned_axes
            && state_from.has_shaft_towards(direction)
            && state_to.has_shaft_towards(direction ^ 1);
        let connected_by_gears = state_from.small_cog() && state_to.small_cog();

        // BeltBlockEntity.propagateRotationTo: segments of one belt turn together.
        if let (Kind::Belt(_), Kind::Belt(_)) = (state_from, state_to)
            && !connected_by_axis
            && from_be.controller_or(from) == to_be.controller_or(to)
        {
            return 1.0;
        }

        if connected_by_axis {
            let mut axis_modifier = Self::axis_modifier(to, to_be, direction ^ 1);
            if axis_modifier != 0.0 {
                axis_modifier = 1.0 / axis_modifier;
            }
            return Self::axis_modifier(from, from_be, direction) * axis_modifier;
        }

        match (state_from, state_to) {
            (Kind::GantryShaft(shaft), Kind::GantryCarriage(carriage))
                if shaft.powered && carriage.facing == direction =>
            {
                return crate::gantry::pinion_modifier(shaft, carriage);
            }
            (Kind::GantryCarriage(carriage), Kind::GantryShaft(shaft))
                if shaft.powered && carriage.facing == (direction ^ 1) =>
            {
                return crate::gantry::pinion_modifier(shaft, carriage);
            }
            _ => {}
        }

        if let (Kind::ChainDrive(a), Kind::ChainDrive(b)) = (state_from, state_to) {
            return if a.connects(b, direction) {
                chain_drive::modifier(from_be.chain_signal)
                    / chain_drive::modifier(to_be.chain_signal)
            } else {
                0.0
            };
        }

        if large_to_large(state_from, state_to, diff) {
            let source_axis_diff = diff[usize::from(state_from.axis())];
            let target_axis_diff = diff[usize::from(state_to.axis())];
            return if (source_axis_diff > 0) ^ (target_axis_diff > 0) {
                -1.0
            } else {
                1.0
            };
        }

        if state_from.large_cog()
            && state_to.small_cog()
            && large_to_small(state_from, state_to, diff)
        {
            return -2.0;
        }
        if state_to.large_cog()
            && state_from.small_cog()
            && large_to_small(state_to, state_from, diff)
        {
            return -0.5;
        }

        if connected_by_gears {
            if diff.iter().map(|d| d.abs()).sum::<i32>() != 1 {
                return 0.0;
            }
            if state_to.large_cog() {
                return 0.0;
            }
            if face_axis(direction) == state_from.axis() {
                return 0.0;
            }
            if state_from.axis() == state_to.axis() {
                return -1.0;
            }
        }
        0.0
    }

    /// `getAxisModifier`: gearboxes and split shafts turn some faces against their source.
    pub(crate) fn axis_modifier(pos: Pos, be: &Be, direction: u8) -> f32 {
        if !(be.source.is_some() || be.is_source()) || !be.kind.shaft_halves() {
            return 1.0;
        }
        let Some(source) = be.source else {
            return 1.0;
        };
        // DirectionalShaftHalvesBlockEntity.getSourceFacing
        let source = nearest(diff(pos, source));
        match be.kind {
            Kind::Gearbox(_) => {
                if face_axis(direction) == face_axis(source) {
                    if direction == source { 1.0 } else { -1.0 }
                } else if positive(direction) == positive(source) {
                    -1.0
                } else {
                    1.0
                }
            }
            // ClutchBlockEntity and GearshiftBlockEntity.getRotationSpeedModifier
            Kind::Clutch(_, true) if direction != source => 0.0,
            Kind::Gearshift(_, true) if direction != source => -1.0,
            Kind::SequencedGearshift(_) if direction != source => be
                .gearshift
                .as_deref()
                .map_or(0.0, crate::sequenced_gearshift::Program::output_multiplier),
            _ => 1.0,
        }
    }

    /// `getConveyedSpeed`.
    fn conveyed_speed(&self, from: Pos, to: Pos) -> f32 {
        let source = &self.bes[&from];
        let target = &self.bes[&to];
        if crate::speed_controller::is_pair(from, source.kind, to, target.kind) {
            crate::speed_controller::conveyed(from, source, target, true)
        } else if crate::speed_controller::is_pair(to, target.kind, from, source.kind) {
            crate::speed_controller::conveyed(to, target, source, false)
        } else {
            source.speed * self.rotation_speed_modifier(from, to)
        }
    }

    fn is_connected(&self, from: Pos, to: Pos) -> bool {
        crate::speed_controller::is_pair(from, self.bes[&from].kind, to, self.bes[&to].kind)
            || self.rotation_speed_modifier(from, to) != 0.0
    }

    /// `getPotentialNeighbourLocations` for a block of `kind` at `pos`.
    fn potential_neighbours(kind: Kind, pos: Pos) -> impl Iterator<Item = Pos> {
        kind.neighbour_offsets()
            .into_iter()
            .map(move |step| offset(pos, step))
    }

    /// `getConnectedNeighbours`.
    fn connected_neighbours(&self, pos: Pos) -> Vec<Pos> {
        let Some(be) = self.bes.get(&pos) else {
            return Vec::new();
        };
        Self::potential_neighbours(be.kind, pos)
            .chain(
                be.conveyor
                    .iter()
                    .flat_map(|c| c.connections())
                    .map(|step| offset(pos, step)),
            )
            .filter(|&neighbour| {
                self.bes.contains_key(&neighbour)
                    && (self.is_connected(pos, neighbour) || self.is_connected(neighbour, pos))
            })
            .collect()
    }

    fn handle_added(&mut self, level: &mut dyn Level, pos: Pos) {
        if self.bes.contains_key(&pos) {
            self.propagate_new_source(level, pos);
        }
    }

    fn frame(&self, pos: Pos) -> Option<Frame> {
        Some(Frame {
            pos,
            serial: self.bes.get(&pos)?.serial,
            neighbours: self.connected_neighbours(pos),
            index: 0,
        })
    }

    /// `propagateNewSource`. Create recurses; this keeps the same visiting order on an explicit
    /// stack so long lines can't overflow the server thread.
    fn propagate_new_source(&mut self, level: &mut dyn Level, start: Pos) {
        let mut stack: Vec<Frame> = self.frame(start).into_iter().collect();
        while let Some(frame) = stack.last_mut() {
            let (current, serial) = (frame.pos, frame.serial);
            let Some(&neighbour) = frame.neighbours.get(frame.index) else {
                stack.pop();
                continue;
            };
            frame.index += 1;
            // A block destroyed deeper in the walk ends its own loop.
            if !self.alive(current, serial) {
                stack.pop();
                continue;
            }
            if !self.bes.contains_key(&neighbour) {
                continue;
            }
            match self.propagate_step(level, current, neighbour) {
                Step::Continue => {}
                Step::Return => {
                    stack.pop();
                }
                Step::Descend(next) => stack.extend(self.frame(next)),
                Step::Replace(next) => {
                    stack.pop();
                    stack.extend(self.frame(next));
                }
            }
        }
    }

    fn propagate_step(&mut self, level: &mut dyn Level, current: Pos, neighbour: Pos) -> Step {
        let speed_of_current = self.bes[&current].speed;
        let speed_of_neighbour = self.bes[&neighbour].speed;
        let new_speed = self.conveyed_speed(current, neighbour);
        let opposite_speed = self.conveyed_speed(neighbour, current);

        if new_speed == 0.0 && opposite_speed == 0.0 {
            return Step::Continue;
        }

        let incompatible = signum(new_speed) != signum(speed_of_neighbour)
            && (new_speed != 0.0 && speed_of_neighbour != 0.0);

        let too_fast =
            new_speed.abs() > MAX_ROTATION_SPEED || opposite_speed.abs() > MAX_ROTATION_SPEED;
        let speed_changed_too_often = self.bes[&current].flicker_tally > MAX_FLICKER_SCORE;
        if too_fast || speed_changed_too_often || incompatible {
            self.destroy(level, current);
            return Step::Return;
        }

        // Neighbour faster, overpower the incoming tree
        if opposite_speed.abs() > speed_of_current.abs() {
            let previous = self.bes[&current].get_speed();
            self.set_source(current, neighbour);
            let speed = self.conveyed_speed(neighbour, current);
            if let Some(be) = self.bes.get_mut(&current) {
                be.speed = speed;
                be.on_speed_changed(previous);
            }
            return Step::Replace(current);
        }

        // Current faster, overpower the neighbours' tree
        if new_speed.abs() >= speed_of_neighbour.abs() {
            // Do not overpower your own network -> cycle
            let (current_network, neighbour_network) =
                (self.bes[&current].network, self.bes[&neighbour].network);
            if current_network.is_none() || current_network == neighbour_network {
                let epsilon = speed_of_neighbour.abs() / 256.0 / 256.0;
                if new_speed.abs() > speed_of_neighbour.abs() + epsilon {
                    // Create keeps looping with the removed block entity; nothing it does there
                    // survives the next validation, so the walk stops here.
                    self.destroy(level, current);
                    return Step::Return;
                }
                return Step::Continue;
            }

            if self.bes[&current].source == Some(neighbour) {
                self.remove_source(current);
            }

            let previous = self.bes[&neighbour].get_speed();
            self.set_source(neighbour, current);
            let speed = self.conveyed_speed(current, neighbour);
            if let Some(be) = self.bes.get_mut(&neighbour) {
                be.speed = speed;
                be.on_speed_changed(previous);
            }
            return Step::Descend(neighbour);
        }

        if (self.bes[&neighbour].speed - new_speed).abs() <= 1e-4 {
            return Step::Continue;
        }

        let previous = self.bes[&neighbour].get_speed();
        self.bes.get_mut(&neighbour).expect("neighbour").speed = new_speed;
        self.set_source(neighbour, current);
        if let Some(be) = self.bes.get_mut(&neighbour) {
            be.on_speed_changed(previous);
        }
        Step::Descend(neighbour)
    }

    /// `handleRemoved`, with the removed block entity's last fields.
    fn handle_removed(&mut self, level: &mut dyn Level, pos: Pos, removed: &Be) {
        if removed.speed == 0.0 {
            return;
        }
        for neighbour in Self::potential_neighbours(removed.kind, pos).chain(
            removed
                .conveyor
                .iter()
                .flat_map(|c| c.connections())
                .map(|step| offset(pos, step)),
        ) {
            if self
                .bes
                .get(&neighbour)
                .is_some_and(|be| be.source == Some(pos))
            {
                self.propagate_missing_source(level, neighbour);
            }
        }
    }

    pub(crate) fn can_connect_conveyors(&self, a: Pos, b: Pos) -> bool {
        let step = diff(a, b);
        let back = step.map(|v| -v);
        self.bes
            .get(&a)
            .and_then(|be| be.conveyor.as_ref())
            .is_some_and(|c| c.can_connect(step))
            && self
                .bes
                .get(&b)
                .and_then(|be| be.conveyor.as_ref())
                .is_some_and(|c| c.can_connect(back))
    }

    pub(crate) fn connect_conveyors(&mut self, level: &mut dyn Level, a: Pos, b: Pos) -> bool {
        if !self.can_connect_conveyors(a, b) {
            return false;
        }
        let step = diff(a, b);
        let back = step.map(|v| -v);
        for (pos, direction) in [(a, step), (b, back)] {
            self.detach_kinetics(level, pos);
            if let Some(be) = self.bes.get_mut(&pos) {
                if let Some(c) = &mut be.conveyor {
                    c.connect(direction);
                }
                be.dirty = true;
                be.update_speed = true;
            }
        }
        true
    }

    pub(super) fn disconnect_conveyors(
        &mut self,
        level: &mut dyn Level,
        a: Pos,
        b: Pos,
    ) -> Option<Vec<(Pos, crate::logistics_chain::ChainPackage)>> {
        let step = diff(a, b);
        let back = step.map(|v| -v);
        for (pos, direction) in [(a, step), (b, back)] {
            if !self.get(pos)?.conveyor.as_ref()?.connected(direction) {
                return None;
            }
        }
        let mut dropped = Vec::new();
        // Remove both edges before propagation so the old link cannot
        // immediately reconnect the now independent kinetic networks.
        for (pos, direction) in [(a, step), (b, back)] {
            let be = self.bes.get_mut(&pos).expect("validated conveyor");
            let conveyor = be.conveyor.as_mut().expect("validated conveyor");
            dropped.extend(conveyor.disconnect(direction).into_iter().map(|p| (pos, p)));
            be.dirty = true;
            be.update_speed = true;
        }
        for (pos, former_source) in [(a, b), (b, a)] {
            if self
                .get(pos)
                .is_some_and(|be| be.source == Some(former_source))
            {
                self.propagate_missing_source(level, pos);
            }
        }
        Some(dropped)
    }

    /// `propagateMissingSource`.
    fn propagate_missing_source(&mut self, level: &mut dyn Level, start: Pos) {
        let mut potential_new_sources = Vec::new();
        let mut frontier = VecDeque::from([start]);
        let missing_source = self.bes.get(&start).and_then(|be| be.source);

        while let Some(pos) = frontier.pop_front() {
            if !self.bes.contains_key(&pos) {
                continue;
            }
            self.remove_source(pos);

            for neighbour in self.connected_neighbours(pos) {
                if Some(neighbour) == missing_source {
                    continue;
                }
                let be = &self.bes[&neighbour];
                let Some(source) = be.source else {
                    continue;
                };
                if source != pos {
                    potential_new_sources.push(neighbour);
                    continue;
                }
                if be.is_source() {
                    potential_new_sources.push(neighbour);
                }
                frontier.push_back(neighbour);
            }
        }

        for new_source in potential_new_sources {
            if self
                .bes
                .get(&new_source)
                .is_some_and(|be| be.source.is_some() || be.is_source())
            {
                self.propagate_new_source(level, new_source);
                return;
            }
        }
    }

    /// `BeltBlock.getBeltChain` from the controller.
    pub fn belt_chain(&self, controller: Pos) -> Vec<Pos> {
        let mut chain = Vec::new();
        let mut current = Some(controller);
        for _ in 0..MAX_CHAIN_WALK {
            let Some(pos) = current else { break };
            let Some(Kind::Belt(belt)) = self.kind(pos) else {
                break;
            };
            chain.push(pos);
            current = belt.next_segment(pos, true);
        }
        chain
    }

    /// `BeltBlock.initBelt`: find the controller walking backwards, then number the chain.
    fn init_belt(&mut self, level: &mut dyn Level, pos: Pos) {
        let mut current = pos;
        for _ in 0..MAX_CHAIN_WALK {
            let Some(Kind::Belt(belt)) = self.kind(current) else {
                self.destroy(level, pos);
                return;
            };
            let Some(next) = belt.next_segment(current, false) else {
                break;
            };
            if !level.is_loaded(next) {
                return;
            }
            current = next;
        }
        let chain = self.belt_chain(current);
        if chain.len() < 2 {
            self.destroy(level, current);
            return;
        }
        let length = chain.len() as i32;
        for (index, belt) in chain.into_iter().enumerate() {
            let Some(be) = self.bes.get_mut(&belt) else {
                self.destroy(level, current);
                return;
            };
            let was_controller = be.controller == Some(belt);
            be.controller = Some(current);
            be.belt_length = length;
            be.belt_index = index as i32;
            be.dirty = true;
            if was_controller != (belt == current) {
                self.refresh_member_impact(belt);
            }
            self.attach(level, belt);
        }
    }

    /// `BeltBlock.onRemove`: the segments on either side turn back into shafts (pulleys) or
    /// air, which removes the rest of the chain the same way.
    fn remove_belt_neighbours(&mut self, level: &mut dyn Level, pos: Pos, belt: Belt) {
        for forward in [true, false] {
            let Some(next) = belt.next_segment(pos, forward) else {
                continue;
            };
            let Some(Kind::Belt(next_belt)) = self.kind(next) else {
                continue;
            };
            let shaft = next_belt
                .has_pulley()
                .then(|| Kind::Shaft(Kind::Belt(next_belt).axis()));
            level.replace(next, shaft);
            self.remove(level, next);
        }
    }

    /// `Level.destroyBlock(pos, true)`: the block entity's `remove()` runs inside it.
    fn destroy(&mut self, level: &mut dyn Level, pos: Pos) {
        level.destroy(pos);
        self.remove(level, pos);
    }

    // KineticBlockEntity source and network bookkeeping

    fn set_source(&mut self, pos: Pos, source: Pos) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        be.source = Some(source);
        let Some(source_be) = self.bes.get(&source) else {
            self.remove_source(pos);
            return;
        };
        let (network, source_speed, sequence) =
            (source_be.network, source_be.get_speed(), source_be.sequence);
        if let Some(be) = self.bes.get_mut(&pos)
            && be.gearshift.is_none()
            && be.valve_handle.is_none()
        {
            be.sequence = sequence;
        }
        self.set_network(pos, network);
        // GeneratingKineticBlockEntity.setSource
        if let Some(be) = self.bes.get_mut(&pos)
            && be.re_activate_source
            && source_speed.abs() >= be.generated_speed().abs()
        {
            be.re_activate_source = false;
        }
    }

    fn remove_source(&mut self, pos: Pos) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        // GeneratingKineticBlockEntity.removeSource
        if be.source.is_some() && be.is_source() {
            be.re_activate_source = true;
        }
        let previous = be.get_speed();
        be.speed = 0.0;
        be.source = None;
        be.sequence = None;
        self.set_network(pos, None);
        if let Some(be) = self.bes.get_mut(&pos) {
            be.on_speed_changed(previous);
        }
    }

    fn set_network(&mut self, pos: Pos, network: Option<i64>) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        if be.network == network {
            return;
        }
        let (old, serial, is_source) = (be.network, be.serial, be.is_source());
        if let Some(old) = old {
            self.network_remove(old, pos, serial, is_source);
        }
        let be = self.bes.get_mut(&pos).expect("still present");
        be.network = network;
        be.dirty = true;
        let Some(id) = network else { return };
        self.networks.entry(id).or_default().initialized = true;
        self.network_add(id, pos);
    }

    // KineticNetwork

    fn init_from_te(&mut self, id: i64, max_stress: f32, current_stress: f32, members: i32) {
        let network = self.networks.entry(id).or_default();
        network.unloaded_capacity = max_stress;
        network.unloaded_stress = current_stress;
        network.unloaded_members = members;
        network.initialized = true;
        self.update_stress(id);
        self.update_capacity(id);
    }

    fn add_silently(&mut self, id: i64, pos: Pos) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        let network = self.networks.entry(id).or_default();
        if network
            .members
            .get(&pos)
            .is_some_and(|(serial, _)| *serial == be.serial)
        {
            return;
        }
        if be.is_source() {
            network.unloaded_capacity -= be.last_capacity_provided * be.generated_speed().abs();
            let capacity = be.calculate_added_stress_capacity();
            network.sources.insert(pos, (be.serial, capacity));
        }
        network.unloaded_stress -= be.last_stress_applied * be.speed.abs();
        let size_before = network.size();
        let stress = be.calculate_stress_applied(pos);
        network.members.insert(pos, (be.serial, stress));
        network.unloaded_members = (network.unloaded_members - 1).max(0);
        network.unloaded_capacity = network.unloaded_capacity.max(0.0);
        network.unloaded_stress = network.unloaded_stress.max(0.0);
        let size = network.size();
        be.network_dirty |= size != size_before || size != be.network_size;
    }

    fn network_add(&mut self, id: i64, pos: Pos) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        let network = self.networks.entry(id).or_default();
        if network
            .members
            .get(&pos)
            .is_some_and(|(serial, _)| *serial == be.serial)
        {
            return;
        }
        if be.is_source() {
            let capacity = be.calculate_added_stress_capacity();
            network.sources.insert(pos, (be.serial, capacity));
        }
        let stress = be.calculate_stress_applied(pos);
        network.members.insert(pos, (be.serial, stress));
        let (capacity, stress, size) = (
            network.current_capacity,
            network.current_stress,
            network.size(),
        );
        self.update_from_network(pos, capacity, stress, size);
        if let Some(be) = self.bes.get_mut(&pos) {
            be.network_dirty = true;
        }
    }

    fn network_remove(&mut self, id: i64, pos: Pos, serial: u64, is_source: bool) {
        let Some(network) = self.networks.get_mut(&id) else {
            return;
        };
        if network
            .members
            .get(&pos)
            .is_none_or(|(member, _)| *member != serial)
        {
            return;
        }
        if is_source {
            network.sources.remove(&pos);
        }
        network.members.remove(&pos);
        let first = network.members.keys().next().copied();
        if self.alive(pos, serial) {
            self.update_from_network(pos, 0.0, 0.0, 0);
        }
        match first {
            None => {
                self.networks.remove(&id);
            }
            Some(first) => {
                if let Some(be) = self.bes.get_mut(&first) {
                    be.network_dirty = true;
                }
            }
        }
    }

    fn update_capacity_for(&mut self, id: i64, pos: Pos, capacity: f32) {
        let serial = self.bes[&pos].serial;
        self.networks
            .entry(id)
            .or_default()
            .sources
            .insert(pos, (serial, capacity));
        self.update_capacity(id);
    }

    fn update_stress_for(&mut self, id: i64, pos: Pos, stress: f32) {
        let serial = self.bes[&pos].serial;
        self.networks
            .entry(id)
            .or_default()
            .members
            .insert(pos, (serial, stress));
        self.update_stress(id);
    }

    fn sync(&mut self, id: i64) {
        let Some(network) = self.networks.get(&id) else {
            return;
        };
        let (capacity, stress, size) = (
            network.current_capacity,
            network.current_stress,
            network.size(),
        );
        let members: Vec<_> = network.members.keys().copied().collect();
        for pos in members {
            self.update_from_network(pos, capacity, stress, size);
        }
    }

    fn update_capacity(&mut self, id: i64) {
        let capacity = self.calculate_capacity(id);
        let network = self.networks.entry(id).or_default();
        if network.current_capacity != capacity {
            network.current_capacity = capacity;
            self.sync(id);
        }
    }

    fn update_stress(&mut self, id: i64) {
        let stress = self.calculate_stress(id);
        let network = self.networks.entry(id).or_default();
        if network.current_stress != stress {
            network.current_stress = stress;
            self.sync(id);
        }
    }

    fn update_network(&mut self, id: i64) {
        let stress = self.calculate_stress(id);
        let capacity = self.calculate_capacity(id);
        let network = self.networks.entry(id).or_default();
        network.current_stress = stress;
        network.current_capacity = capacity;
        // A dirty network can have new members even at the same stress and capacity.
        self.sync(id);
    }

    fn calculate_capacity(&mut self, id: i64) -> f32 {
        let bes = &self.bes;
        let network = self.networks.entry(id).or_default();
        network
            .sources
            .retain(|pos, (serial, _)| bes.get(pos).is_some_and(|be| be.serial == *serial));
        let present: f32 = network
            .sources
            .iter()
            .map(|(pos, (_, capacity))| capacity * bes[pos].generated_speed().abs())
            .sum();
        present + network.unloaded_capacity
    }

    fn calculate_stress(&mut self, id: i64) -> f32 {
        let bes = &self.bes;
        let network = self.networks.entry(id).or_default();
        network
            .members
            .retain(|pos, (serial, _)| bes.get(pos).is_some_and(|be| be.serial == *serial));
        let present: f32 = network
            .members
            .iter()
            .map(|(pos, (_, impact))| impact * bes[pos].speed.abs())
            .sum();
        present + network.unloaded_stress
    }

    /// `KineticBlockEntity.updateFromNetwork`.
    fn update_from_network(&mut self, pos: Pos, max_stress: f32, current_stress: f32, size: i32) {
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        be.network_dirty = false;
        be.capacity = max_stress;
        be.stress = current_stress;
        be.network_size = size;
        let overstressed = crate::server_settings::overstressed(max_stress, current_stress);
        be.dirty = true;
        if overstressed != be.overstressed {
            let previous = be.get_speed();
            be.overstressed = overstressed;
            be.on_speed_changed(previous);
        }
    }

    // GeneratingKineticBlockEntity

    pub(crate) fn update_generated_rotation(&mut self, level: &mut dyn Level, pos: Pos) {
        let Some(be) = self.bes.get(&pos) else {
            return;
        };
        let speed = be.generated_speed();
        let previous = be.speed;
        if previous != speed {
            self.apply_new_speed(level, pos, previous, speed);
        }
        let Some(be) = self.bes.get_mut(&pos) else {
            return;
        };
        if let Some(id) = be.network
            && speed != 0.0
        {
            let capacity = be.calculate_added_stress_capacity();
            let impact = be.calculate_stress_applied(pos);
            self.update_capacity_for(id, pos, capacity);
            self.update_stress_for(id, pos, impact);
            self.update_stress(id);
        }
        if let Some(be) = self.bes.get_mut(&pos) {
            be.on_speed_changed(previous);
        }
    }

    fn apply_new_speed(&mut self, level: &mut dyn Level, pos: Pos, previous: f32, speed: f32) {
        let be = &self.bes[&pos];
        let (source, network) = (be.source, be.network);
        // Speed changed to 0
        if speed == 0.0 {
            if source.is_some() {
                if let Some(id) = network {
                    self.update_capacity_for(id, pos, 0.0);
                    let impact = self
                        .bes
                        .get_mut(&pos)
                        .expect("generator")
                        .calculate_stress_applied(pos);
                    self.update_stress_for(id, pos, impact);
                }
                return;
            }
            self.detach_kinetics(level, pos);
            self.bes.get_mut(&pos).expect("generator").speed = 0.0;
            self.set_network(pos, None);
            return;
        }
        // Now turning - create a new Network
        if previous == 0.0 {
            self.bes.get_mut(&pos).expect("generator").speed = speed;
            self.set_network(pos, Some(packed(pos)));
            self.attach(level, pos);
            return;
        }
        // Change speed when overpowered by other generator
        if source.is_some() {
            // Staying below Overpowered speed
            if previous.abs() >= speed.abs() {
                if signum(previous) != signum(speed) {
                    self.destroy(level, pos);
                }
                return;
            }
            // Faster than attached network -> become the new source
            self.detach_kinetics(level, pos);
            let be = self.bes.get_mut(&pos).expect("generator");
            be.speed = speed;
            be.source = None;
            self.set_network(pos, Some(packed(pos)));
            self.attach(level, pos);
            return;
        }
        // Reapply source
        self.detach_kinetics(level, pos);
        self.bes.get_mut(&pos).expect("generator").speed = speed;
        self.attach(level, pos);
    }
}

/// `isLargeToLargeGear`.
fn large_to_large(from: Kind, to: Kind, diff: [i32; 3]) -> bool {
    if !from.large_cog() || !to.large_cog() || from.axis() == to.axis() {
        return false;
    }
    (0..3u8).all(|axis| {
        let axis_diff = diff[usize::from(axis)];
        if axis == from.axis() || axis == to.axis() {
            axis_diff != 0
        } else {
            axis_diff == 0
        }
    })
}

/// `isLargeToSmallCog`.
fn large_to_small(from: Kind, to: Kind, diff: [i32; 3]) -> bool {
    let axis_from = from.axis();
    if axis_from != to.axis() || diff[usize::from(axis_from)] != 0 {
        return false;
    }
    (0..3u8)
        .filter(|&axis| axis != axis_from)
        .all(|axis| diff[usize::from(axis)].abs() == 1)
}

#[cfg(test)]
mod empty_belt_order_tests {
    use super::*;

    fn controller(pos: Pos, slope: Slope, speed: f32) -> Be {
        let mut be = Be::new(Kind::Belt(Belt {
            facing: 3,
            slope,
            part: Part::Start,
        }));
        be.controller = Some(pos);
        be.belt_length = 4;
        be.speed = speed;
        be.dirty = false;
        be
    }

    fn stopped_order(kinetics: &Kinetics, pos: Pos) -> (Option<bool>, bool) {
        let be = kinetics.get(pos).unwrap();
        (
            be.inventory.as_ref().map(|inventory| inventory.positive_order),
            be.dirty,
        )
    }

    #[test]
    fn fresh_running_empty_controller_records_direction_without_active_tick() {
        let pos = Pos { x: 5, y: 150, z: 4 };
        let mut kinetics = Kinetics::default();
        kinetics.insert(pos, controller(pos, Slope::Horizontal, 0.0));
        assert!(kinetics.take_belt_inventory_controllers().is_empty());
        assert_eq!(stopped_order(&kinetics, pos), (None, false));

        kinetics.get_mut(pos).unwrap().speed = 120.0;
        assert!(kinetics.take_belt_inventory_controllers().is_empty());
        assert_eq!(stopped_order(&kinetics, pos), (Some(true), true));
        kinetics.finish_save(pos, true);
        kinetics.get_mut(pos).unwrap().speed = 0.0;
        assert!(kinetics.take_belt_inventory_controllers().is_empty());
        assert_eq!(stopped_order(&kinetics, pos), (Some(true), false));

        kinetics.get_mut(pos).unwrap().speed = -120.0;
        assert!(kinetics.take_belt_inventory_controllers().is_empty());
        assert_eq!(stopped_order(&kinetics, pos), (Some(false), true));
        kinetics.finish_save(pos, true);
        kinetics.get_mut(pos).unwrap().speed = 0.0;
        assert!(kinetics.take_belt_inventory_controllers().is_empty());
        assert_eq!(stopped_order(&kinetics, pos), (Some(false), false));
    }

    #[test]
    fn stopped_nontransporting_and_noncontroller_remain_lazy() {
        let mut kinetics = Kinetics::default();
        let stopped = Pos { x: 0, y: 0, z: 0 };
        let vertical = Pos { x: 1, ..stopped };
        let sideways = Pos { x: 2, ..stopped };
        let noncontroller = Pos { x: 3, ..stopped };
        let negative = Pos { x: 4, ..stopped };
        let short = Pos { x: 5, ..stopped };
        let indexed = Pos { x: 6, ..stopped };
        let invalid_speed = Pos { x: 7, ..stopped };
        kinetics.insert(stopped, controller(stopped, Slope::Horizontal, 0.0));
        kinetics.insert(vertical, controller(vertical, Slope::Vertical, 120.0));
        kinetics.insert(sideways, controller(sideways, Slope::Sideways, 120.0));
        kinetics.insert(noncontroller, controller(stopped, Slope::Horizontal, 120.0));
        kinetics.insert(negative, controller(negative, Slope::Horizontal, -120.0));
        let mut short_link = controller(short, Slope::Horizontal, 120.0);
        short_link.belt_length = 1;
        kinetics.insert(short, short_link);
        let mut indexed_link = controller(indexed, Slope::Horizontal, 120.0);
        indexed_link.belt_index = 1;
        kinetics.insert(indexed, indexed_link);
        kinetics.insert(invalid_speed, controller(invalid_speed, Slope::Horizontal, f32::NAN));
        assert!(kinetics.take_belt_inventory_controllers().is_empty());
        for pos in [stopped, vertical, sideways, noncontroller, short, indexed, invalid_speed] {
            assert_eq!(stopped_order(&kinetics, pos), (None, false));
        }
        assert_eq!(stopped_order(&kinetics, negative), (Some(false), false));
    }

    #[test]
    fn populated_controller_is_left_for_the_existing_full_tick() {
        let pos = Pos { x: 5, y: 150, z: 4 };
        let mut be = controller(pos, Slope::Horizontal, -120.0);
        let inventory: BeltInventory = fastnbt::from_value(&fastnbt::nbt!({
            "Items": [{
                "Item": {"id": "minecraft:copper_ingot", "count": 1i32},
                "Pos": 0.4375f32,
                "PrevPos": 0.4375f32,
            }],
            "PositiveOrder": 1i8,
        }))
        .unwrap();
        be.inventory = Some(inventory);
        let mut kinetics = Kinetics::default();
        kinetics.insert(pos, be);
        assert_eq!(kinetics.take_belt_inventory_controllers(), vec![pos]);
        assert_eq!(stopped_order(&kinetics, pos), (Some(true), false));
        let inventory = kinetics.get(pos).unwrap().inventory.as_ref().unwrap();
        assert_eq!(inventory.items.len(), 1);
        assert_eq!(inventory.items[0].pos.to_bits(), 0.4375f32.to_bits());
    }
}

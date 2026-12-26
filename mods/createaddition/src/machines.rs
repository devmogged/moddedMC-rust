//! Live electric motor, alternator, and creative FE source.
//!
//! Source: 1.7.2 ElectricMotorBlock(Entity), AlternatorBlock(Entity),
//! CreativeEnergyBlock(Entity), InternalEnergyStorage and CommonConfig.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Pos, RegistrationError, Registry,
    commands::{self, Argument, Commands, Node},
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World,
    },
    multi_entity_cas::{self, Participant},
    services::create_bearings::{Action as BearingAction, ActionResult as BearingResult},
    services::create_contraption,
    services::create_fluid_pumps::{self, Pumps},
    services::create_kinetics::{self, Drive, Kinetics},
    services::create_value_settings as api,
    services::stationary_energy::{
        self, BOTH, EXTRACT, RECEIVE, Sink, StationaryEnergy, StoreQuote, settlement,
    },
};

use crate::{
    electricity::{Motor, alternator_production, motor_consumption},
    energy_storage::EnergyStore,
    release_layouts::{
        ELECTRIC_MOTOR_SCROLL, ELECTRIC_MOTOR_TARGET, ELECTRIC_PUMP_SCROLL, ELECTRIC_PUMP_TARGET,
    },
    release_saved_fields::SavedFields as Charge,
    wire_graph::{BlockPos, NodeRotation},
};

pub(crate) const MOTOR: &str = crate::release_machine_owners::ELECTRIC_MOTOR[0];
pub(crate) const ALTERNATOR: &str = crate::release_machine_owners::ALTERNATOR[0];
const CREATIVE: &str = crate::release_machine_owners::CREATIVE_ENERGY[0];
pub(crate) const PUMP: &str = crate::release_machine_owners::ELECTRIC_PUMP[0];
pub(crate) const SERVO: &str = crate::release_machine_owners::SERVO_MOTOR[0];
pub(crate) const MOUNTED_KINETIC_IDS: [&str; 2] = [MOTOR, ALTERNATOR];
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const OFFSETS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Motor {
        facing: u8,
        powered: bool,
    },
    Pump {
        facing: u8,
        powered: bool,
        wet: bool,
    },
    Servo {
        facing: u8,
        powered: bool,
        roll: u8,
    },
    Alternator {
        facing: u8,
    },
    Creative,
}

impl Kind {
    fn scroll(self) -> Option<(api::ScrollBoard, i32)> {
        let cfg = crate::config::get();
        match self {
            Self::Motor { .. } => Some((ELECTRIC_MOTOR_SCROLL, cfg.motor_rpm_range)),
            Self::Pump { .. } => Some((ELECTRIC_PUMP_SCROLL, cfg.pump_rpm_range)),
            _ => None,
        }
    }

    // CenteredSideValueBoxTransform: voxel (8,8,15.5) rotated to the
    // active side, hit radius half of the released half-block scale.
    fn scroll_hit(self, face: u8, hit: [f32; 3]) -> bool {
        match self {
            Self::Motor { facing, .. } => ELECTRIC_MOTOR_TARGET.matches(facing, face, hit),
            Self::Pump { facing, .. } => ELECTRIC_PUMP_TARGET.matches(facing, face, hit),
            _ => false,
        }
    }

    fn clamp_rpm(self, rpm: i32) -> i32 {
        let cfg = crate::config::get();
        if matches!(self, Self::Pump { .. }) {
            rpm.clamp(0, cfg.pump_rpm_range)
        } else {
            rpm.clamp(-cfg.motor_rpm_range, cfg.motor_rpm_range)
        }
    }

    /// DirectionalKineticBlock uses IWrenchable's axis rotation. PumpBlock
    /// overrides it with an unconditional facing reversal.
    fn wrenched(self, face: u8) -> Option<Self> {
        if face > 5 {
            return None;
        }
        let rotate = |facing| crate::servo::clockwise(facing, face);
        match self {
            Self::Motor { facing, powered } => Some(Self::Motor {
                facing: rotate(facing),
                powered,
            }),
            Self::Alternator { facing } => Some(Self::Alternator {
                facing: rotate(facing),
            }),
            Self::Pump {
                facing,
                powered,
                wet,
            } => Some(Self::Pump {
                facing: facing ^ 1,
                powered,
                wet,
            }),
            _ => None,
        }
    }

    fn same_block(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Motor { .. }, Self::Motor { .. })
                | (Self::Pump { .. }, Self::Pump { .. })
                | (Self::Servo { .. }, Self::Servo { .. })
                | (Self::Alternator { .. }, Self::Alternator { .. })
                | (Self::Creative, Self::Creative)
        )
    }

    fn mounted_id(self) -> Option<&'static str> {
        match self {
            Self::Motor { .. } => Some(MOTOR),
            Self::Alternator { .. } => Some(ALTERNATOR),
            _ => None,
        }
    }

    fn mounted_rotation(self, axis: u8, turns: u8) -> Option<Self> {
        let rotation = NodeRotation::from_create_turns(axis, turns)?;
        let rotated_face = |facing: u8| {
            let &[x, y, z] = OFFSETS.get(usize::from(facing))?;
            let BlockPos(x, y, z) = rotation.apply(BlockPos(x, y, z));
            OFFSETS
                .iter()
                .position(|&direction| direction == [x, y, z])
                .map(|index| index as u8)
        };
        Some(match self {
            Self::Motor { facing, powered } => Self::Motor {
                facing: rotated_face(facing)?,
                powered,
            },
            Self::Alternator { facing } => Self::Alternator {
                facing: rotated_face(facing)?,
            },
            _ => return None,
        })
    }

    fn selector(self) -> String {
        match self {
            Self::Motor { facing, powered } => format!(
                "{MOTOR}[facing={},powered={powered}]",
                FACES[usize::from(facing)]
            ),
            Self::Pump {
                facing,
                powered,
                wet,
            } => format!(
                "{PUMP}[facing={},powered={powered},waterlogged={wet}]",
                FACES[usize::from(facing)]
            ),
            Self::Alternator { facing } => {
                format!("{ALTERNATOR}[facing={}]", FACES[usize::from(facing)])
            }
            Self::Servo {
                facing,
                powered,
                roll,
            } => format!(
                "{SERVO}[facing={},powered={powered},roll={roll}]",
                FACES[usize::from(facing)]
            ),
            Self::Creative => CREATIVE.to_owned(),
        }
    }

    fn drive(self, active: bool, rpm: i32) -> Option<Drive> {
        let cfg = crate::config::get();
        match self {
            Self::Motor { facing, .. } => {
                let (axis, mask) = crate::release_stress::ELECTRIC_MOTOR_SHAFT[usize::from(facing)];
                Some(Drive::generator(
                    axis,
                    mask,
                    if !active {
                        0.0
                    } else if facing % 2 == 1 {
                        rpm as f32
                    } else {
                        -(rpm as f32)
                    },
                    crate::release_stress::electric_motor_capacity(cfg),
                ))
            }
            Self::Alternator { facing } => {
                let (axis, mask) = crate::release_stress::ALTERNATOR_SHAFT[usize::from(facing)];
                Some(Drive::consumer(
                    axis,
                    mask,
                    crate::release_stress::impact(ALTERNATOR, cfg),
                ))
            }
            Self::Creative | Self::Pump { .. } | Self::Servo { .. } => None,
        }
    }
}

const fn axis(face: u8) -> u8 {
    match face {
        0 | 1 => 1,
        2 | 3 => 2,
        _ => 0,
    }
}

fn offset(pos: Pos, face: u8) -> Pos {
    let [x, y, z] = OFFSETS[usize::from(face)];
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn mounted_payload(kind: Kind, captured: &[u8]) -> Option<Vec<u8>> {
    let id = kind.mounted_id()?;
    let mut saved = fastnbt::from_bytes::<HashMap<String, Value>>(captured).ok()?;
    if !matches!(saved.get("id"), Some(Value::String(actual)) if actual == id) {
        return None;
    }
    // The release writes FE and the motor's setting into its safe capture.
    // Create's native network cache, in contrast, can name the old source and
    // network coordinates. Rebuild that topology where the block settles.
    saved.remove("CreateKinetics");
    fastnbt::to_bytes(&saved).ok()
}

pub(crate) fn transform_mounted(
    offer: create_contraption::Offer<'_>,
) -> Option<create_contraption::Replacement> {
    let kind = *states().get(&offer.state)?;
    let rotated = kind.mounted_rotation(offer.axis, offer.turns)?;
    Some(create_contraption::Replacement {
        state: CONTENT.get()?.state(&rotated.selector())?,
        nbt: mounted_payload(kind, offer.nbt)?,
    })
}

#[derive(Clone, Copy, Debug)]
struct Machine {
    kind: Kind,
    energy: EnergyStore,
    active: bool,
    rpm: i32,
    incarnation: u64,
    dirty: bool,
    registered: bool,
    restore_pending: bool,
    servo: crate::servo::Servo,
    ambient: Option<crate::ambient::Source>,
}

impl Machine {
    fn new(kind: Kind, incarnation: u64) -> Self {
        let cfg = crate::config::get();
        let energy = match kind {
            Kind::Motor { .. } | Kind::Servo { .. } => {
                EnergyStore::new(cfg.motor_capacity, cfg.motor_max_input, 0)
            }
            Kind::Pump { .. } => EnergyStore::new(cfg.pump_capacity, cfg.pump_max_input, 0),
            Kind::Alternator { .. } => {
                EnergyStore::new(cfg.generator_capacity, 0, cfg.generator_max_output)
            }
            Kind::Creative => EnergyStore::new(i32::MAX, 0, i32::MAX),
        };
        Self {
            kind,
            energy,
            active: false,
            rpm: kind.clamp_rpm(kind.scroll().map_or(32, |(s, _)| s.default)),
            incarnation,
            dirty: true,
            registered: false,
            restore_pending: false,
            ambient: None,
            servo: crate::servo::Servo {
                rpm: kind.clamp_rpm(32),
                ..Default::default()
            },
        }
    }

    fn restore(kind: Kind, incarnation: u64, nbt: &[u8]) -> Self {
        let mut machine = Self::new(kind, incarnation);
        machine.restore_pending = true;
        if let Ok(data) = fastnbt::from_bytes::<HashMap<String, Value>>(nbt) {
            machine.energy.energy = Charge::read(&data).charge;
            if let Some(Value::Int(rpm)) = data.get("ScrollValue") {
                machine.rpm = kind.clamp_rpm(*rpm);
            }
            let key = if matches!(kind, Kind::Pump { .. }) {
                "Active"
            } else {
                "active"
            };
            machine.active = matches!(data.get(key), Some(Value::Byte(value)) if *value != 0);
            if matches!(kind, Kind::Servo { .. }) {
                machine.servo = crate::servo::Servo::load(&data);
                machine.active = machine.servo.active;
                machine.rpm = machine.servo.rpm;
            }
        }
        machine
    }

    fn save_fields(self, data: &mut HashMap<String, Value>) {
        if matches!(self.kind, Kind::Servo { .. }) {
            self.servo.save(data);
        }
        if !matches!(self.kind, Kind::Creative) {
            Charge {
                charge: self.energy.energy,
            }
            .write_to(data);
        }
        if matches!(self.kind, Kind::Motor { .. }) {
            data.insert("ScrollValue".into(), Value::Int(self.rpm));
            data.insert("active".into(), Value::Byte(i8::from(self.active)));
        }
        if matches!(self.kind, Kind::Pump { .. }) {
            data.insert("ScrollValue".into(), Value::Int(self.rpm));
            data.insert("Active".into(), Value::Byte(i8::from(self.active)));
            data.insert(
                "Speed".into(),
                Value::Float(if self.active { self.rpm as f32 } else { 0.0 }),
            );
        }
    }

    fn motor_tick(&mut self) -> bool {
        let Kind::Motor { powered, .. } = self.kind else {
            return false;
        };
        let mut motor = Motor {
            energy: self.energy.energy,
            active: self.active,
        };
        let transition = motor.tick(
            motor_consumption(
                self.rpm as f32,
                crate::config::get().fe_at_max_rpm,
                crate::config::get().motor_min_consumption,
            ),
            powered,
        );
        self.dirty |= transition || motor.energy != self.energy.energy;
        self.active = motor.active;
        self.energy.energy = motor.energy;
        transition
    }

    fn produce(&mut self, rpm: f32) {
        let before = self.energy.energy;
        self.energy.produce_internal(alternator_production(
            rpm as i32,
            crate::config::get().fe_at_max_rpm,
            crate::config::get().generator_efficiency,
        ));
        self.dirty |= before != self.energy.energy;
    }

    fn pump_tick(&mut self, powered: bool) -> bool {
        let before = (self.energy.energy, self.active);
        self.active = crate::electricity::pump_tick(
            &mut self.energy.energy,
            crate::electricity::pump_consumption(self.rpm, crate::config::get().pump_fe_at_max_rpm),
            powered,
        );
        self.dirty |= before != (self.energy.energy, self.active);
        before.1 != self.active
    }

    // Registration can fail while the provider or block entity is not ready.
    // Keep the actual machine state and retry rather than dropping its FE or
    // incorrectly treating it as permanently attached to a kinetic network.
    fn ensure_kinetics(&mut self, world: World<'_>, pos: Pos, kinetics: Kinetics) -> bool {
        if matches!(self.kind, Kind::Pump { .. }) {
            if !self.registered {
                self.registered = PUMPS.get().is_some_and(|p| {
                    p.set_speed(world, pos, if self.active { self.rpm as f32 } else { 0.0 })
                });
                if self.registered {
                    self.restore_pending = false;
                }
            }
            return self.registered;
        }
        let Some(drive) = self.kind.drive(self.active, self.rpm) else {
            return true;
        };
        if !self.registered {
            self.registered = kinetics.register(world, pos, drive, self.restore_pending);
            if self.registered {
                self.restore_pending = false;
            }
        }
        self.registered
    }

    fn update_kinetics(&mut self, world: World<'_>, pos: Pos, kinetics: Kinetics) {
        if matches!(self.kind, Kind::Pump { .. }) {
            self.registered = false;
            self.ensure_kinetics(world, pos, kinetics);
            return;
        }
        if let Some(drive) = self.kind.drive(self.active, self.rpm) {
            if self.registered {
                self.registered = kinetics.update(world, pos, drive);
            }
            if !self.registered {
                self.ensure_kinetics(world, pos, kinetics);
            }
        }
    }
}

struct DeferredServo {
    token: u64,
    action: BearingAction,
    hand: content::DeferredBlockHand,
}

#[derive(Default)]
struct Machines {
    by_pos: HashMap<Pos, Machine>,
    order: Vec<(Pos, u64)>,
    pending_actions: content::DeferredBlockActions<DeferredServo>,
}

impl Machines {
    fn output(&mut self, world: World<'_>, from: Pos, face: u8, deferred: &mut Vec<(Pos, u8)>) {
        let to = offset(from, face);
        if self.by_pos.contains_key(&to) {
            self.transfer(world, from, to);
            return;
        }
        // Foreign owners may use other mod services. Do not call them with
        // the machine cache mutex held.
        deferred.push((from, face));
    }

    /// NeoForge alternator simulation followed by extraction and insertion;
    /// creative sources supply an unbounded request without stored FE debit.
    fn transfer(&mut self, world: World<'_>, from: Pos, to: Pos) -> i32 {
        if from == to {
            return 0;
        }
        let Some(source) = self.by_pos.get(&from) else {
            return 0;
        };
        let requested = match source.kind {
            Kind::Creative => i32::MAX,
            Kind::Alternator { .. } => source.energy.max_extract,
            _ => return 0,
        };
        let Some(sink) = self.by_pos.get_mut(&to) else {
            return 0;
        };
        let accepted = sink.energy.receive(requested, true);
        if accepted <= 0 {
            return 0;
        }
        let source = self.by_pos.get_mut(&from).expect("existing source");
        if source.kind == Kind::Creative {
            let sink = self.by_pos.get_mut(&to).expect("existing sink");
            let received = sink.energy.receive(accepted, false);
            sink.dirty |= received != 0;
            return received;
        }
        let sent = source.energy.extract(accepted, true);
        if sent == 0
            || !flush_checked(world, from, source)
            || !flush_checked(world, to, self.by_pos.get_mut(&to).expect("existing sink"))
        {
            return 0;
        }
        if self.settle_pair(world, from, to, sent, |cells| {
            multi_entity_cas::require().is_ok_and(|cas| cas.compare(world, cells))
        }) {
            sent
        } else {
            0
        }
    }

    fn settle_pair(
        &mut self,
        world: World<'_>,
        from: Pos,
        to: Pos,
        amount: i32,
        commit: impl FnOnce(&[Participant<'_>]) -> bool,
    ) -> bool {
        if from == to {
            return false;
        }
        let [Some(source), Some(target)] = self.by_pos.get_disjoint_mut([&from, &to]) else {
            return false;
        };
        let Some(debit) = MachineEdit::prepare(world, source, from, amount, false) else {
            return false;
        };
        let Some(credit) = MachineEdit::prepare(world, target, to, amount, true) else {
            return false;
        };
        if !commit(&[debit.cell(), credit.cell()]) {
            return false;
        }
        source.energy = debit.next;
        target.energy = credit.next;
        true
    }
}

static CONTENT: OnceLock<Content> = OnceLock::new();
static SETTINGS: OnceLock<api::ValueSettingsV2> = OnceLock::new();
static COMMANDS: OnceLock<Commands> = OnceLock::new();
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static PUMPS: OnceLock<Pumps> = OnceLock::new();
static STATIONARY: OnceLock<StationaryEnergy> = OnceLock::new();
static BEARINGS: OnceLock<moddedmc_api::services::create_bearings::Bearings> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, Kind>> = OnceLock::new();
static WORLDS: Mutex<Option<HashMap<usize, Machines>>> = Mutex::new(None);
static HAS_MACHINES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn require(api: Content) -> Result<(), InterfaceUnavailable> {
    api.require_extension(content::WorldExtension::NeighborSignal)?;
    api.require_extension(content::WorldExtension::ContentEntityTransaction)?;
    api.require_extension(content::WorldExtension::CompareTransition)?;
    api.require_extension(content::WorldExtension::Survival)?;
    api.require_extension(content::WorldExtension::BlastResistance)?;
    let _ = CONTENT.set(api);
    let _ = KINETICS.set(create_kinetics::require()?);
    let _ = PUMPS.set(create_fluid_pumps::require()?);
    let _ = SETTINGS.set(api::require_v2()?);
    let _ = STATIONARY.set(stationary_energy::require_extraction()?);
    let _ = BEARINGS.set(moddedmc_api::services::create_bearings::require()?);
    let _ = COMMANDS.set(commands::require()?);
    crate::ambient::init();
    crate::rolling_runtime::require(api)?;
    crate::wire_runtime::require(api)?;
    crate::accumulator::require(api)?;
    crate::portable_energy::require(api)?;
    crate::tesla::require(api)?;
    crate::barbed_wire::require(api)?;
    crate::cake::require(api)?;
    crate::liquid_burner::require(api)?;
    Ok(())
}

fn states() -> &'static HashMap<u32, Kind> {
    STATES.get_or_init(|| {
        let content = CONTENT.get().unwrap();
        let mut result = HashMap::new();
        for facing in 0..6 {
            for powered in [false, true] {
                let kind = Kind::Motor { facing, powered };
                result.insert(content.state(&kind.selector()).expect("motor state"), kind);
                for roll in 0..4 {
                    let kind = Kind::Servo {
                        facing,
                        powered,
                        roll,
                    };
                    result.insert(content.state(&kind.selector()).expect("servo state"), kind);
                }
                for wet in [false, true] {
                    let kind = Kind::Pump {
                        facing,
                        powered,
                        wet,
                    };
                    result.insert(content.state(&kind.selector()).expect("pump state"), kind);
                }
            }
            let kind = Kind::Alternator { facing };
            result.insert(
                content.state(&kind.selector()).expect("alternator state"),
                kind,
            );
        }
        result.insert(
            content.state(CREATIVE).expect("creative energy state"),
            Kind::Creative,
        );
        result
    })
}

fn with_world<T>(world: World<'_>, f: impl FnOnce(&mut Machines) -> T) -> T {
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let all = worlds.get_or_insert_with(HashMap::new);
    let out = f(all.entry(world.id()).or_default());
    HAS_MACHINES.store(
        all.values().any(|m| !m.by_pos.is_empty() || !m.pending_actions.is_empty()),
        std::sync::atomic::Ordering::Relaxed,
    );
    out
}

pub(crate) enum PowerReadout {
    Motor { capacity: f32, rate: i32 },
    Alternator { impact: f32, rate: i32 },
    Pump { rate: i32 },
}

/// Read a live machine without creating cache entries or holding the cache
/// lock across the cross-DLL kinetic query.
pub(crate) fn power_readout(world: World<'_>, pos: Pos) -> Option<PowerReadout> {
    let machine = {
        let worlds = WORLDS.try_lock().ok()?;
        *worlds.as_ref()?.get(&world.id())?.by_pos.get(&pos)?
    };
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.incarnation != machine.incarnation
        || !states()
            .get(&snapshot.state)
            .is_some_and(|kind| kind.same_block(machine.kind))
    {
        return None;
    }
    let cfg = crate::config::get();
    match machine.kind {
        Kind::Motor { .. } => {
            let reading = KINETICS.get()?.read(world, pos)?;
            // GeneratingKineticBlockEntity uses theoretical speed, adjusting
            // the capacity to generated speed when a stronger source drives it.
            let drive = machine.kind.drive(machine.active, machine.rpm)?;
            let capacity = if reading.theoretical_rpm == 0.0 {
                0.0
            } else {
                drive.capacity * drive.generated_rpm.abs()
            };
            Some(PowerReadout::Motor {
                capacity,
                rate: motor_consumption(
                    machine.rpm as f32,
                    cfg.fe_at_max_rpm,
                    cfg.motor_min_consumption,
                ),
            })
        }
        Kind::Alternator { .. } => {
            let reading = KINETICS.get()?.read(world, pos)?;
            Some(PowerReadout::Alternator {
                impact: crate::release_stress::impact(ALTERNATOR, cfg)
                    * reading.theoretical_rpm.abs(),
                rate: alternator_production(
                    reading.rpm as i32,
                    cfg.fe_at_max_rpm,
                    cfg.generator_efficiency,
                ),
            })
        }
        Kind::Pump { .. } => Some(PowerReadout::Pump {
            rate: crate::electricity::pump_consumption(machine.rpm, cfg.pump_fe_at_max_rpm),
        }),
        Kind::Servo { .. } => Some(PowerReadout::Motor {
            // The released servo inherits the generator tooltip. It has no
            // external kinetic shaft; its generated speed is active ? rpm : 0.
            capacity: if machine.servo.active {
                crate::release_stress::servo_motor_capacity(cfg) * (machine.servo.rpm as f32).abs()
            } else {
                0.0
            },
            rate: motor_consumption(
                machine.servo.rpm as f32,
                cfg.fe_at_max_rpm,
                cfg.motor_min_consumption,
            ),
        }),
        Kind::Creative => None,
    }
}

fn looking(yaw: f32, pitch: f32) -> u8 {
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    let (x, y, z) = (-sy * cp, -sp, cy * cp);
    if x.abs() >= y.abs() && x.abs() >= z.abs() {
        if x > 0.0 { 5 } else { 4 }
    } else if z.abs() >= y.abs() {
        if z > 0.0 { 3 } else { 2 }
    } else if y > 0.0 {
        1
    } else {
        0
    }
}

fn placement(args: Placement<'_>) -> Option<u32> {
    // The SDK owns one placement trampoline per DLL. Dispatch here, rather
    // than registering a different callback for each family of blocks.
    if crate::wire_runtime::handles_state(args.state) {
        return crate::wire_runtime::placement(args);
    }
    if crate::tesla::handles_state(args.state) {
        return crate::tesla::place(args);
    }
    if crate::portable_energy::handles(args.state) {
        let look = looking(args.yaw, args.pitch);
        return crate::portable_energy::place(args, look);
    }
    if crate::barbed_wire::handles_state(args.state) {
        return crate::barbed_wire::place(args);
    }
    if crate::cake::handles_state(args.state) {
        return crate::cake::place(args);
    }
    let Some(&kind) = states().get(&args.state) else {
        return crate::rolling_runtime::placement(args, *KINETICS.get()?);
    };
    if kind == Kind::Creative {
        return Some(args.state);
    }
    if matches!(kind, Kind::Pump { .. }) {
        let p = PUMPS.get()?.placement(
            args.world,
            args.position,
            looking(args.yaw, args.pitch),
            args.sneak,
        )?;
        return CONTENT.get()?.state(
            &Kind::Pump {
                facing: p.facing,
                powered: args.world.has_neighbor_signal(args.position),
                wet: p.waterlogged,
            }
            .selector(),
        );
    }
    let kinetics = KINETICS.get()?;
    use crate::release_stress as r;
    let placement = match kind {
        Kind::Motor { .. } => r::ELECTRIC_MOTOR_PLACEMENT,
        Kind::Alternator { .. } => r::ALTERNATOR_PLACEMENT,
        Kind::Servo { .. } => r::SERVO_MOTOR_PLACEMENT,
        Kind::Creative | Kind::Pump { .. } => unreachable!(),
    };
    let facing = placement.facing(looking(args.yaw, args.pitch), args.sneak, |face| {
        kinetics.shaft_faces(args.world, offset(args.position, face)) & (1 << (face ^ 1)) != 0
    });
    let state = match kind {
        Kind::Motor { .. } => Kind::Motor {
            facing,
            powered: false,
        },
        Kind::Alternator { .. } => Kind::Alternator { facing },
        Kind::Servo { .. } => Kind::Servo {
            facing,
            powered: false,
            roll: 0,
        },
        Kind::Creative | Kind::Pump { .. } => unreachable!(),
    };
    CONTENT.get()?.state(&state.selector())
}

const fn orientation(facing: u8) -> [f32; 4] {
    match facing {
        0 => [HALF, 0.0, 0.0, HALF],
        1 => [-HALF, 0.0, 0.0, HALF],
        2 => [0.0, 1.0, 0.0, 0.0],
        4 => [0.0, -HALF, 0.0, HALF],
        5 => [0.0, HALF, 0.0, HALF],
        _ => [0.0, 0.0, 0.0, 1.0],
    }
}

fn shape_box(min: [i16; 3], max: [i16; 3], facing: u8) -> ShapeBox {
    let a = usize::from(axis(facing));
    let mut lo = min;
    let mut hi = max;
    lo.swap(1, a);
    hi.swap(1, a);
    if facing.is_multiple_of(2) {
        (lo[a], hi[a]) = (16 - hi[a], 16 - lo[a]);
    }
    ShapeBox { min: lo, max: hi }
}

fn register_servo(content: &Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // Released servo_motor.json, facing order down/up/north/south/west/east.
    let rotations = [
        [
            (270, 270, false),
            (270, 0, false),
            (270, 90, false),
            (270, 180, false),
        ],
        [
            (90, 90, false),
            (90, 180, false),
            (90, 270, false),
            (90, 0, false),
        ],
        [
            (0, 180, false),
            (0, 180, true),
            (180, 0, false),
            (180, 0, true),
        ],
        [
            (0, 0, false),
            (180, 180, true),
            (180, 180, false),
            (0, 0, true),
        ],
        [
            (0, 90, false),
            (0, 90, true),
            (180, 270, false),
            (180, 270, true),
        ],
        [
            (0, 270, false),
            (180, 90, true),
            (180, 90, false),
            (0, 270, true),
        ],
    ];
    let mut rows = Vec::with_capacity(48);
    for facing in 0..6 {
        for powered in [false, true] {
            for roll in 0..4 {
                let selector = Kind::Servo {
                    facing,
                    powered,
                    roll,
                }
                .selector();
                let props = selector
                    .split_once('[')
                    .unwrap()
                    .1
                    .trim_end_matches(']')
                    .to_owned();
                let (x, y, rolled) = rotations[usize::from(facing)][usize::from(roll)];
                rows.push((
                    props,
                    x,
                    y,
                    rolled,
                    [shape_box([0, 0, 0], [16, 12, 16], facing)],
                ));
            }
        }
    }
    let states: Vec<_> = rows
        .iter()
        .map(|(props, x, y, rolled, shape)| State {
            properties: props,
            physical: "minecraft:gold_block",
            model: if *rolled {
                "createaddition:block/servo_motor/block_rolled"
            } else {
                "createaddition:block/servo_motor/block"
            },
            rotating_model: "",
            x: *x,
            y: *y,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: SERVO,
            display_name: "Servo Motor",
            entity: SERVO,
            item_model: "createaddition:item/servo_motor",
            states: &states,
        },
        Some(placement),
    )
}

fn register_pump(content: &Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let pumps = PUMPS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let mut rows = Vec::with_capacity(24);
    // Default PumpBlock faces north and is not waterlogged or powered.
    for facing in [2, 0, 1, 3, 4, 5] {
        for powered in [false, true] {
            for wet in [false, true] {
                let kind = Kind::Pump {
                    facing,
                    powered,
                    wet,
                };
                let selector = kind.selector();
                if !pumps.declare_state(&selector, facing, wet) {
                    return Err(RegistrationError::InvalidDefinition);
                }
                let props = selector
                    .split_once('[')
                    .unwrap()
                    .1
                    .trim_end_matches(']')
                    .to_owned();
                let shape = [
                    shape_box([0, 5, 0], [16, 11, 16], facing),
                    shape_box([4, 0, 4], [12, 16, 12], facing),
                ];
                rows.push((facing, wet, props, shape));
            }
        }
    }
    let states: Vec<_> = rows
        .iter()
        .map(|(facing, wet, props, shape)| {
            // Released electric_pump.json blockstate rotations (model faces up).
            let (x, y) =
                [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)][usize::from(*facing)];
            State {
                properties: props,
                physical: if *wet {
                    "minecraft:iron_chain[axis=y,waterlogged=true]"
                } else {
                    "minecraft:iron_chain[axis=y,waterlogged=false]"
                },
                model: "createaddition:block/electric_pump/block",
                rotating_model: "",
                x,
                y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape,
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: PUMP,
            display_name: "Electric Pump",
            entity: PUMP,
            // The release item model has four unresolved faces fully inside
            // the housing/end caps. The port model omits only those faces.
            item_model: "createaddition:block/electric_pump/port_item",
            states: &states,
        },
        Some(placement),
    )
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let content = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let settings = SETTINGS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, spec) in [(MOTOR, ELECTRIC_MOTOR_SCROLL), (PUMP, ELECTRIC_PUMP_SCROLL)] {
        settings.register(
            registry,
            id,
            spec.clipboard_key,
            "Speed",
            if spec.requires_wrench {
                api::REQUIRE_WRENCH
            } else {
                0
            },
            api::read_board::<SettingsOwner>,
            api::write_board::<SettingsOwner>,
        )?;
    }
    for (id, display, motor) in [
        (MOTOR, "Electric Motor", true),
        (ALTERNATOR, "Alternator", false),
    ] {
        let kinds: Vec<_> = (0..6)
            .flat_map(|facing| {
                if motor {
                    vec![
                        Kind::Motor {
                            facing,
                            powered: false,
                        },
                        Kind::Motor {
                            facing,
                            powered: true,
                        },
                    ]
                } else {
                    vec![Kind::Alternator { facing }]
                }
            })
            .collect();
        let props: Vec<_> = kinds
            .iter()
            .map(|kind| {
                kind.selector()
                    .split_once('[')
                    .unwrap()
                    .1
                    .trim_end_matches(']')
                    .to_owned()
            })
            .collect();
        let shapes: Vec<_> = kinds
            .iter()
            .map(|kind| {
                let facing = match kind {
                    Kind::Motor { facing, .. } | Kind::Alternator { facing } => *facing,
                    _ => unreachable!(),
                };
                if motor {
                    [
                        shape_box([0, 5, 0], [16, 11, 16], facing),
                        shape_box([3, 0, 3], [13, 14, 13], facing),
                    ]
                } else {
                    [
                        shape_box([0, 3, 0], [16, 13, 16], facing),
                        shape_box([2, 2, 2], [14, 14, 14], facing),
                    ]
                }
            })
            .collect();
        let item_model = if motor {
            "createaddition:item/electric_motor"
        } else {
            "createaddition:item/alternator"
        };
        let states: Vec<_> = kinds
            .iter()
            .zip(&props)
            .zip(&shapes)
            .map(|((kind, properties), shape)| {
                let facing = match kind {
                    Kind::Motor { facing, .. } | Kind::Alternator { facing } => *facing,
                    _ => unreachable!(),
                };
                // Powered is a native simulation flag; both values use the original facing selector.
                let released = properties
                    .split_once(',')
                    .map_or(properties.as_str(), |(face, _)| face);
                let (model, x, y) = crate::release_models::pose(id, released)?;
                Some(State {
                    properties,
                    physical: "minecraft:gold_block",
                    model,
                    rotating_model: "create:block/shaft_half",
                    x,
                    y,
                    orientation: orientation(facing),
                    shape,
                })
            })
            .collect::<Option<_>>()
            .ok_or(RegistrationError::InvalidDefinition)?;
        content.add_block(
            registry,
            &Block {
                id,
                display_name: display,
                entity: id,
                item_model,
                states: &states,
            },
            Some(placement),
        )?;
    }
    content.add_block(
        registry,
        &Block {
            id: CREATIVE,
            display_name: "Creative Energy",
            entity: CREATIVE,
            item_model: "createaddition:item/creative_energy",
            states: &[State {
                properties: "",
                physical: "minecraft:gold_block",
                model: "createaddition:block/creative_energy/block",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[
                    ShapeBox {
                        min: [1, 0, 1],
                        max: [15, 16, 15],
                    },
                    ShapeBox {
                        min: [0, 2, 0],
                        max: [16, 14, 16],
                    },
                ],
            }],
        },
        Some(placement),
    )?;
    register_pump(content, registry)?;
    register_servo(content, registry)?;
    crate::rolling_runtime::register(registry, placement)?;
    crate::wire_runtime::register(registry, placement)?;
    crate::accumulator::register(registry)?;
    crate::portable_energy::register(registry, placement)?;
    crate::tesla::register(registry, placement)?;
    crate::barbed_wire::register(registry, placement)?;
    crate::cake::register(registry, placement)?;
    crate::liquid_burner::register(registry)?;
    for block in [
        MOTOR,
        ALTERNATOR,
        CREATIVE,
        crate::release_machine_owners::ELECTRIC_PUMP_ENERGY_PORTS[0],
        SERVO,
        "createaddition:modular_accumulator",
        crate::release_machine_owners::PORTABLE_ENERGY_INTERFACE_ENERGY_PORTS[0],
        crate::release_machine_owners::TESLA_COIL_ENERGY_PORTS[0],
        "createaddition:connector",
        "createaddition:small_light_connector",
        "createaddition:large_connector",
    ] {
        if !STATIONARY.get().unwrap().declare_identified(
            block,
            energy_access,
            energy_transfer,
            energy_quote,
        ) || (block != CREATIVE && !settlement::declare::<EnergyOwner>(block))
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        if matches!(
            block,
            ALTERNATOR
                | CREATIVE
                | "createaddition:modular_accumulator"
                | "createaddition:portable_energy_interface"
                | "createaddition:connector"
                | "createaddition:small_light_connector"
                | "createaddition:large_connector"
        ) && !STATIONARY
            .get()
            .unwrap()
            .declare_extractor(block, extract_to)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    if !settlement::group::declare::<EnergyOwner>(&[MOTOR, ALTERNATOR, PUMP, SERVO])
        || !settlement::group::declare::<crate::portable_energy::Docks>(&[
            "createaddition:portable_energy_interface",
        ])
        || !settlement::group::declare::<crate::wire_runtime::Networks>(&[
            "createaddition:connector",
            "createaddition:small_light_connector",
            "createaddition:large_connector",
        ])
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    content.on_tick(registry, tick)?;
    COMMANDS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add(
            registry,
            "createaddition_energy",
            "Inspect a machine or change motor/pump RPM",
            2,
            &[
                number(None, "x", -30_000_000, 30_000_000, None),
                number(Some(0), "y", -2048, 2047, None),
                number(Some(1), "z", -30_000_000, 30_000_000, Some(0)),
                number(
                    Some(2),
                    "rpm",
                    -crate::config::get().motor_rpm_range,
                    crate::config::get()
                        .motor_rpm_range
                        .max(crate::config::get().pump_rpm_range),
                    Some(1),
                ),
            ],
        )?;
    COMMANDS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add(
            registry,
            "createaddition_wire",
            "Inspect a connector's state and energy network",
            2,
            &[
                number(None, "x", -30_000_000, 30_000_000, None),
                number(Some(0), "y", -2048, 2047, None),
                number(Some(1), "z", -30_000_000, 30_000_000, Some(2)),
            ],
        )?;
    COMMANDS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add(
            registry,
            "cca_wires",
            "Inspect, verify or rebuild the wire graph",
            2,
            &[("stats", 4), ("verify", 5), ("rebuild", 6)].map(|(name, tag)| Node {
                parent: None,
                name,
                argument: Argument::Literal,
                tag: Some(tag),
            }),
        )?;
    COMMANDS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add(
            registry,
            "createaddition_material",
            "Inspect loaded block hardness and blast resistance",
            2,
            &[
                number(None, "x", -30_000_000, 30_000_000, None),
                number(Some(0), "y", -2048, 2047, None),
                number(Some(1), "z", -30_000_000, 30_000_000, Some(3)),
            ],
        )
}

const fn number(parent: Option<u32>, name: &str, min: i32, max: i32, tag: Option<u64>) -> Node<'_> {
    Node {
        parent,
        name,
        argument: Argument::Integer { min, max },
        tag,
    }
}

fn flush(world: World<'_>, pos: Pos, machine: &mut Machine) {
    flush_checked(world, pos, machine);
}

fn flush_checked(world: World<'_>, pos: Pos, machine: &mut Machine) -> bool {
    if !machine.dirty {
        return true;
    }
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    if snapshot.incarnation != machine.incarnation {
        return false;
    }
    let Ok(mut data) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) else {
        return false;
    };
    machine.save_fields(&mut data);
    let Ok(nbt) = fastnbt::to_bytes(&data) else {
        return false;
    };
    if world.compare_entity(pos, &snapshot, &nbt) {
        machine.dirty = false;
        true
    } else {
        false
    }
}

fn attach(world: World<'_>, machines: &mut Machines, pos: Pos, kind: Kind, restore: bool) {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    let kinetics = KINETICS.get().unwrap();
    if let Some(existing) = machines.by_pos.get_mut(&pos) {
        if existing.incarnation == snapshot.incarnation && existing.kind.same_block(kind) {
            let previous = existing.kind.drive(existing.active, existing.rpm);
            let old_kind = existing.kind;
            existing.kind = kind;
            let next = kind.drive(existing.active, existing.rpm);
            if let (Some(previous), Some(next)) = (previous, next) {
                if previous.axis != next.axis || previous.shaft_faces != next.shaft_faces {
                    kinetics.remove(world, pos);
                    existing.registered = false;
                    existing.restore_pending = false;
                    existing.ensure_kinetics(world, pos, *kinetics);
                } else {
                    existing.update_kinetics(world, pos, *kinetics);
                }
            }
            if matches!(kind, Kind::Pump { .. }) && old_kind != kind {
                existing.registered = false;
            }
            return;
        }
        detach(world, pos, existing.kind, existing.incarnation, false);
    }
    let mut machine = if restore {
        Machine::restore(kind, snapshot.incarnation, &snapshot.nbt)
    } else {
        Machine::new(kind, snapshot.incarnation)
    };
    if !matches!(kind, Kind::Pump { .. }) {
        machine.ensure_kinetics(world, pos, *kinetics);
    }
    machines.order.push((pos, machine.incarnation));
    machines.by_pos.insert(pos, machine);
}

// Validate the same live machine and keep COPY independent of its editor hit box.
fn board_state(
    machine: &Machine,
    snapshot: &EntitySnapshot,
    ctx: &api::Context,
) -> Option<(api::ScrollBoard, i32, api::Reading)> {
    if ctx.size < std::mem::size_of::<api::Context>()
        || snapshot.state != ctx.state
        || snapshot.incarnation != ctx.incarnation
        || machine.incarnation != ctx.incarnation
        || states().get(&ctx.state) != Some(&machine.kind)
        || (ctx.purpose == api::EDIT && !machine.kind.scroll_hit(ctx.face, ctx.hit))
    {
        return None;
    }
    let (spec, limit) = machine.kind.scroll()?;
    Some((spec, limit, spec.reading(machine.rpm, limit, ctx.purpose)?))
}

struct SettingsOwner;
impl api::BoardOwner for SettingsOwner {
    fn read(world: World<'_>, ctx: &api::Context) -> Option<api::Reading> {
        let snapshot = world.entity_snapshot(ctx.position)?;
        with_world(world, |machines| {
            board_state(machines.by_pos.get(&ctx.position)?, &snapshot, ctx).map(|(_, _, r)| r)
        })
    }

    fn write(
        world: World<'_>,
        ctx: &api::Context,
        expected: api::Reading,
        row: i32,
        value: i32,
    ) -> Option<bool> {
        let snapshot = world.entity_snapshot(ctx.position)?;
        with_world(world, |machines| {
            let machine = machines.by_pos.get_mut(&ctx.position)?;
            let (spec, limit, actual) = board_state(machine, &snapshot, ctx)?;
            if actual != expected {
                return None;
            }
            let next = spec.selection(limit, ctx.purpose, row, value)?;
            if matches!(machine.kind, Kind::Pump { .. }) {
                return Some(request_pump_rpm(world, ctx.position, machine, next));
            }
            // No energy is generated by a setting write. Persist the requested
            // speed on the exact entity before notifying the existing kinetic owner.
            let mut tag = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt).ok()?;
            let mut proposal = *machine;
            proposal.rpm = next;
            proposal.save_fields(&mut tag);
            let nbt = fastnbt::to_bytes(&tag).ok()?;
            if !world.compare_entity(ctx.position, &snapshot, &nbt) {
                return Some(false);
            }
            machine.rpm = next;
            machine.dirty = false;
            machine.update_kinetics(world, ctx.position, *KINETICS.get()?);
            Some(true)
        })
    }
}

pub(crate) fn use_machine(
    args: &mut moddedmc_api::interaction::UseBlock<'_>,
) -> moddedmc_api::interaction::BlockUseResult {
    use moddedmc_api::interaction::BlockUseResult;
    let Some(&kind) = states().get(&args.state) else {
        return BlockUseResult::Pass;
    };
    if args.stack.read().is_none() {
        if kind.scroll().is_none() || !args.main_hand || args.sneaking {
            return BlockUseResult::Pass;
        }
        // Vanilla sends the item-phase callback even with an empty main hand.
        // Ask the real block dispatcher to run useWithoutItem, where V2 admits
        // the empty-hand board. Pass would skip that second phase.
        if args.with_item {
            return BlockUseResult::TryEmptyHand;
        }
        return if SETTINGS.get().is_some_and(|s| s.open_empty(args)) {
            BlockUseResult::Success
        } else {
            BlockUseResult::Pass
        };
    }
    let Some(next) = kind.wrenched(args.face) else {
        return BlockUseResult::Pass;
    };
    if args.sneaking || !args.with_item || !args.player.is_some_and(|p| p.may_build()) {
        return BlockUseResult::Pass;
    }
    let wrench = args
        .stack
        .read()
        .and_then(|raw| fastnbt::from_bytes::<HashMap<String, Value>>(&raw).ok())
        .is_some_and(
            |data| matches!(data.get("id"), Some(Value::String(id)) if id == "create:wrench"),
        );
    if !wrench {
        return BlockUseResult::Pass;
    }
    let Some(state) = CONTENT.get().and_then(|c| c.state(&next.selector())) else {
        return BlockUseResult::Fail;
    };
    if state != args.state
        && args.world.write(&[BlockUpdate {
            position: args.position,
            state,
            flags: content::UPDATE_ALL,
        }]) != 1
    {
        return BlockUseResult::Fail;
    }
    BlockUseResult::Success
}

/// Shared block-use dispatcher for the servo. Running structures retain their
/// original rotation axis until successfully placed.
pub(crate) fn use_servo(
    args: &mut moddedmc_api::interaction::UseBlock<'_>,
) -> moddedmc_api::interaction::BlockUseResult {
    use moddedmc_api::interaction::BlockUseResult;
    let Some(&Kind::Servo {
        facing,
        powered,
        roll,
    }) = states().get(&args.state)
    else {
        return BlockUseResult::Pass;
    };
    if args.sneaking || !args.player.is_some_and(|p| p.may_build()) {
        return BlockUseResult::Fail;
    }
    // Vanilla treats an air item as empty even if its raw count is nonzero
    // (for example, `/item replace ... with minecraft:air`). The host's
    // stack count exposes the raw count; defer empty item use to its normal
    // empty-hand callback instead of rejecting a valid manual assembly.
    let held = args.stack.read();
    if args.with_item && held.is_none() {
        return BlockUseResult::TryEmptyHand;
    }
    let wrench = held
        .and_then(|raw| fastnbt::from_bytes::<HashMap<String, Value>>(&raw).ok())
        .is_some_and(
            |data| matches!(data.get("id"), Some(Value::String(id)) if id == "create:wrench"),
        );
    if !wrench && args.with_item {
        return BlockUseResult::Pass;
    }
    let Some(bearings) = BEARINGS.get() else {
        return BlockUseResult::Fail;
    };
    with_world(args.world, |machines| {
        let Some(machine) = machines.by_pos.get_mut(&args.position) else {
            return BlockUseResult::Fail;
        };
        if !args
            .world
            .entity_snapshot(args.position)
            .is_some_and(|s| s.incarnation == machine.incarnation)
        {
            return BlockUseResult::Fail;
        }
        let angle = bearings.read(args.world, args.position);
        if wrench {
            if angle.is_some() || machine.servo.running {
                return BlockUseResult::Fail;
            }
            let (facing, roll) = crate::servo::wrench_orientation(facing, roll, args.face);
            let next = Kind::Servo {
                facing,
                powered,
                roll,
            };
            let Some(state) = CONTENT.get().and_then(|c| c.state(&next.selector())) else {
                return BlockUseResult::Fail;
            };
            if args.world.write(&[BlockUpdate {
                position: args.position,
                state,
                flags: content::UPDATE_ALL,
            }]) != 1
            {
                return BlockUseResult::Fail;
            }
            machine.kind = next;
            machine.servo.last_signal = None;
        } else {
            let action = angle.map_or(BearingAction::Assemble(facing), BearingAction::Disassemble);
            match bearings.action(args.world, args.position, action) {
                BearingResult::Completed => finish_servo_action(machine, action),
                BearingResult::Rejected => return BlockUseResult::Fail,
                BearingResult::NeedsTick(token) => {
                    let pending = args.player.and_then(|actor| {
                        let hand = content::DeferredBlockHand::capture(actor, args.main_hand)?;
                        let actor = content::DeferredBlockActor::capture(args.world, args.position, actor)?;
                        Some((actor, DeferredServo { token, action, hand }))
                    });
                    if !pending.is_some_and(|(actor, request)| machines.pending_actions.push(actor, request)) {
                        bearings.cancel(args.world, args.position, token);
                        args.action_bar("The servo action could not be queued");
                        return BlockUseResult::Fail;
                    }
                    args.action_bar("Servo action queued for the next game tick");
                    return BlockUseResult::Consume;
                }
            }
        }
        machine.dirty = true;
        flush(args.world, args.position, machine);
        BlockUseResult::Success
    })
}
fn finish_servo_action(machine: &mut Machine, action: BearingAction) {
    match action {
        BearingAction::Assemble(_) => machine.servo.assembled(),
        BearingAction::Disassemble(_) => {
            machine.servo.running = false;
            machine.servo.angle = 0.0;
        }
    }
    machine.dirty = true;
}

fn tick_servo_actions(world: World<'_>, machines: &mut Machines) {
    let Some(bearings) = BEARINGS.get() else { return };
    for (actor, request) in machines.pending_actions.take() {
        let position = actor.position();
        let completed = actor.visit(world, |actor| {
            let mut completed = false;
            if request.hand.unchanged(actor)
                && let Some(machine) = machines.by_pos.get_mut(&position)
                && matches!(machine.kind, Kind::Servo { .. })
                && bearings.commit(world, position, request.token)
            {
                finish_servo_action(machine, request.action);
                completed = flush_checked(world, position, machine);
            }
            if let Some(player) = actor.as_player() {
                player.action_bar(if completed { "Servo action completed" }
                    else { "The queued servo action could not be confirmed" });
            }
            completed
        });
        if completed != Some(true) {
            bearings.cancel(world, position, request.token);
        }
    }
}

fn detach(world: World<'_>, pos: Pos, kind: Kind, incarnation: u64, unload: bool) {
    if matches!(kind, Kind::Servo { .. }) {
        if let Some(bearings) = BEARINGS.get() {
            bearings.detach(world, pos, incarnation, unload);
        }
    } else if matches!(kind, Kind::Pump { .. }) {
        if let Some(pumps) = PUMPS.get() {
            pumps.remove(world, pos);
        }
    } else if let Some(kinetics) = KINETICS.get() {
        if unload {
            kinetics.unload(world, pos);
        } else {
            kinetics.remove(world, pos);
        }
    }
}

fn matches_power_state(snapshot: Option<&EntitySnapshot>, state: u32, incarnation: u64) -> bool {
    snapshot.is_some_and(|snapshot| snapshot.state == state && snapshot.incarnation == incarnation)
}

fn commit_motor_power(world: World<'_>, pos: Pos, machine: &mut Machine, next: Kind) -> bool {
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let (Some(old_state), Some(next_state)) = (
        content.state(&machine.kind.selector()),
        content.state(&next.selector()),
    ) else {
        return false;
    };
    // Create can remove both the motor and its power source after the host
    // drains this tick's event queue. Never turn that cached power edge into
    // a placement or apply it to a replacement machine at the same address.
    if !matches_power_state(
        world.entity_snapshot(pos).as_ref(),
        old_state,
        machine.incarnation,
    ) || !world.compare_transition(
        BlockUpdate {
            position: pos,
            state: next_state,
            flags: content::UPDATE_CLIENTS,
        },
        old_state,
        None,
    ) || !matches_power_state(
        world.entity_snapshot(pos).as_ref(),
        next_state,
        machine.incarnation,
    ) {
        return false;
    }
    machine.kind = next;
    true
}

fn tick(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    let kinetics = KINETICS.get().unwrap();
    crate::portable_energy::visual_events(world, events);
    tick_machines(world, events, kinetics);
    crate::rolling_runtime::tick(world, tick, events, *kinetics);
    crate::accumulator::tick(world, tick, events);
    crate::wire_runtime::tick(world, tick, events);
    crate::tesla::tick(world, events);
    crate::liquid_burner::tick(world, tick, events);
    crate::cake::tick(world, events);
    crate::amulet::tick(world, tick);
}

fn tick_machines(world: World<'_>, events: &[ContentEvent], kinetics: &Kinetics) {
    // The other tick handlers own separate block and player state.
    if events.is_empty() && !HAS_MACHINES.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let states = states();
    let deferred = with_world(world, |machines| {
        let mut deferred = Vec::new();
        for event in events {
            let pos = event.position;
            match event.reason {
                content::UNLOADED => {
                    if let Some(machine) = machines.by_pos.remove(&pos) {
                        detach(world, pos, machine.kind, machine.incarnation, true);
                    }
                }
                content::STATE_CHANGED | content::MOVED_STATE_CHANGED | content::LOADED => {
                    if !states.contains_key(&event.state) && !machines.by_pos.contains_key(&pos) {
                        continue;
                    }
                    let mut actual = [content::UNLOADED_STATE];
                    if !world.read(&[pos], &mut actual) {
                        continue;
                    }
                    if let Some(&kind) = states.get(&actual[0]) {
                        let restore = event.reason == content::LOADED
                            || (event.reason == content::MOVED_STATE_CHANGED
                                && kind.mounted_id().is_some());
                        attach(world, machines, pos, kind, restore);
                    } else if let Some(machine) = machines.by_pos.remove(&pos) {
                        detach(world, pos, machine.kind, machine.incarnation, false);
                    }
                }
                _ => {}
            }
        }
        tick_servo_actions(world, machines);
        let mut order = std::mem::take(&mut machines.order);
        order.retain(|(pos, incarnation)| {
            machines
                .by_pos
                .get(pos)
                .is_some_and(|m| m.incarnation == *incarnation)
        });
        for &(pos, _) in &order {
            let Some(machine) = machines.by_pos.get_mut(&pos) else {
                continue;
            };
            if !matches!(machine.kind, Kind::Pump { .. })
                && !machine.ensure_kinetics(world, pos, *kinetics)
            {
                continue;
            }
            match machine.kind {
                Kind::Motor { facing, powered } => {
                    let signal = world.has_neighbor_signal(pos);
                    if signal != powered
                        && !commit_motor_power(
                            world,
                            pos,
                            machine,
                            Kind::Motor {
                                facing,
                                powered: signal,
                            },
                        )
                    {
                        continue;
                    }
                    if machine.motor_tick() {
                        machine.update_kinetics(world, pos, *kinetics);
                    }
                    crate::ambient::update(
                        world,
                        pos,
                        &mut machine.ambient,
                        machine.active.then_some(crate::ambient::DYNAMO),
                    );
                }
                Kind::Pump { .. } => tick_pump(world, pos, machine, *kinetics),
                Kind::Alternator { .. } => {
                    let source = kinetics.read(world, pos).and_then(|reading| {
                        machine.produce(reading.rpm);
                        (reading.rpm != 0.).then_some(crate::ambient::Source::Dynamo(
                            (reading.rpm.abs() / 256. + 0.5).clamp(0.5, 1.5),
                        ))
                    });
                    crate::ambient::update(world, pos, &mut machine.ambient, source);
                    // 1.7.2 iterates Direction.values(), regardless of the neighbor's
                    // provider. Flush first and settle every face in that order;
                    // an in-cache pump must not jump an earlier non-cache receiver.
                    deferred.extend((0..6).map(|face| (pos, face)));
                }
                Kind::Servo {
                    facing,
                    powered,
                    roll,
                } => {
                    let signal = world.has_neighbor_signal(pos);
                    if signal != powered {
                        let next = Kind::Servo {
                            facing,
                            powered: signal,
                            roll,
                        };
                        if let Some(state) = CONTENT.get().and_then(|c| c.state(&next.selector()))
                            && world.write(&[BlockUpdate {
                                position: pos,
                                state,
                                flags: content::UPDATE_CLIENTS,
                            }]) == 1
                        {
                            machine.kind = next;
                        }
                    }
                    let before = machine.servo;
                    let energy = machine.energy.energy;
                    let top = crate::servo::top_face(facing, roll);
                    let bearings = BEARINGS.get().unwrap();
                    if let Some(angle) = bearings.read(world, pos) {
                        machine.servo.running = true;
                        machine.servo.angle = crate::servo::native_angle(facing, angle);
                    } else {
                        machine.servo.running = false;
                    }
                    machine.servo.energy_tick(
                        &mut machine.energy,
                        crate::config::get().fe_at_max_rpm,
                        crate::config::get().motor_min_consumption,
                    );
                    let assemble = machine.servo.signal_tick(
                        world.signal(offset(pos, top), top),
                        world.signal(offset(pos, top ^ 1), top ^ 1),
                    );
                    if assemble && bearings.in_tick_action(world, pos, BearingAction::Assemble(facing)) {
                        machine.servo.assembled();
                    }
                    if machine.servo.running {
                        let previous = machine.servo.angle;
                        machine.servo.step();
                        machine.servo.angle = bearings
                            .rotate(
                                world,
                                pos,
                                crate::servo::native_angle(facing, machine.servo.angle),
                            )
                            .map(|angle| crate::servo::native_angle(facing, angle))
                            .unwrap_or(previous);
                        if let Some(angle) = machine.servo.placement_angle()
                            && bearings.in_tick_action(
                                world,
                                pos,
                                BearingAction::Disassemble(crate::servo::native_angle(facing, angle)),
                            )
                        {
                            machine.servo.running = false;
                            machine.servo.angle = 0.0;
                        }
                    }
                    machine.active = machine.servo.active;
                    machine.dirty |= before != machine.servo || energy != machine.energy.energy;
                }
                Kind::Creative => {
                    for face in 0..6 {
                        machines.output(world, pos, face, &mut deferred);
                    }
                }
            }
        }
        for &(pos, _) in &order {
            if let Some(machine) = machines.by_pos.get_mut(&pos) {
                flush(world, pos, machine);
            }
        }
        machines.order = order;
        deferred
    });
    for (source, face) in deferred {
        output_external(world, source, face);
    }
}

// The release projects POWERED in the neighbor callback, then the block
// entity reads that property, consumes FE and changes its pressure source.
fn tick_pump(world: World<'_>, pos: Pos, machine: &mut Machine, kinetics: Kinetics) {
    let Kind::Pump {
        facing,
        powered,
        wet,
    } = machine.kind
    else {
        return;
    };
    let Some(content) = CONTENT.get() else { return };
    let Some(old_state) = content.state(&machine.kind.selector()) else {
        return;
    };
    if !matches_power_state(
        world.entity_snapshot(pos).as_ref(),
        old_state,
        machine.incarnation,
    ) {
        return;
    }
    let signal = world.has_neighbor_signal(pos);
    let mut expected = old_state;
    if signal != powered {
        let next = Kind::Pump {
            facing,
            powered: signal,
            wet,
        };
        let Some(state) = content.state(&next.selector()) else {
            return;
        };
        if !world.compare_transition(
            BlockUpdate {
                position: pos,
                state,
                flags: content::UPDATE_ALL,
            },
            old_state,
            None,
        ) {
            return;
        }
        if !matches_power_state(
            world.entity_snapshot(pos).as_ref(),
            state,
            machine.incarnation,
        ) {
            return;
        }
        machine.kind = next;
        expected = state;
    }
    // Work on a value copy. The existing dirty buffer can already include
    // same-tick creative FE; a refused debit must preserve that pending
    // credit, but must not publish the proposed running speed.
    let mut proposal = *machine;
    let speed_changed = proposal.pump_tick(signal);
    if !commit_pump_proposal(world, pos, machine, proposal, expected, true) {
        return;
    }
    if speed_changed || !machine.registered {
        machine.update_kinetics(world, pos, kinetics);
    }
    crate::ambient::update(
        world,
        pos,
        &mut machine.ambient,
        machine.active.then_some(crate::ambient::DYNAMO),
    );
}

// Both the speed-control callback and the command stage a requested
// speed. Only the next paid owner tick admits that speed to pipe pressure.
fn request_pump_rpm(world: World<'_>, pos: Pos, machine: &mut Machine, rpm: i32) -> bool {
    let Some(expected) = CONTENT
        .get()
        .and_then(|c| c.state(&machine.kind.selector()))
    else {
        return false;
    };
    let mut proposal = *machine;
    proposal.rpm = rpm;
    proposal.dirty = true;
    proposal.registered = false;
    commit_pump_proposal(world, pos, machine, proposal, expected, false)
}

fn commit_pump_proposal(
    world: World<'_>,
    pos: Pos,
    machine: &mut Machine,
    mut proposal: Machine,
    expected: u32,
    paid_tick: bool,
) -> bool {
    if proposal.dirty {
        let Some(before) = world
            .entity_snapshot(pos)
            .filter(|before| before.state == expected && before.incarnation == machine.incarnation)
        else {
            return false;
        };
        let Ok(mut data) = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt) else {
            return false;
        };
        if paid_tick {
            proposal.save_fields(&mut data);
        } else {
            data.insert("energy".into(), Value::Int(proposal.energy.energy));
            data.insert("ScrollValue".into(), Value::Int(proposal.rpm));
        }
        let Ok(after) = fastnbt::to_bytes(&data) else {
            return false;
        };
        if !world.compare_entity(pos, &before, &after) {
            return false;
        }
        proposal.dirty = false;
    }
    *machine = proposal;
    true
}

fn output_external(world: World<'_>, source: Pos, face: u8) {
    let target = offset(source, face);
    if STATIONARY.get().unwrap().access(world, target, face ^ 1) & RECEIVE == 0 {
        return;
    }
    let Some(amount) = with_world(world, |machines| {
        let machine = machines.by_pos.get_mut(&source)?;
        match machine.kind {
            Kind::Creative => Some(i32::MAX),
            Kind::Alternator { .. } => Some(machine.energy.max_extract),
            _ => None,
        }
    }) else {
        return;
    };
    move_energy(world, source, face, target, face ^ 1, amount);
}

// All six faces expose the released leaf-machine energy capability.
fn energy_access(world: World<'_>, pos: Pos, face: u8) -> u8 {
    if face >= 6 {
        return 0;
    }
    if let Some(access) = crate::wire_runtime::passive_access(world, pos, face) {
        return access;
    }
    if crate::portable_energy::is_interface(world, pos) {
        return BOTH;
    }
    if crate::tesla::is_coil(world, pos) {
        return RECEIVE;
    }
    if crate::accumulator::is_accumulator(world, pos) {
        return BOTH;
    }
    let mut ids = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut ids) {
        return 0;
    }
    match states().get(&ids[0]) {
        Some(Kind::Creative | Kind::Alternator { .. }) => EXTRACT,
        Some(Kind::Motor { .. } | Kind::Pump { .. } | Kind::Servo { .. }) => RECEIVE,
        _ => 0,
    }
}

fn energy_quote(world: World<'_>, pos: Pos, face: u8, receive: bool) -> Option<StoreQuote> {
    let needed = if receive { RECEIVE } else { EXTRACT };
    if energy_access(world, pos, face) & needed == 0 {
        return None;
    }
    if crate::wire_runtime::passive_access(world, pos, face).is_some() {
        let (pos, slot, available) = crate::wire_runtime::passive_quote(world, pos, face, receive)?;
        return Some(StoreQuote {
            pos,
            slot,
            available,
        });
    }
    let (pos, available) = if crate::accumulator::is_accumulator(world, pos) {
        crate::accumulator::energy_quote(world, pos, receive)?
    } else if crate::tesla::is_coil(world, pos) {
        (pos, crate::tesla::energy_quote(world, pos)?)
    } else if crate::portable_energy::is_interface(world, pos) {
        return crate::portable_energy::quote(world, pos, receive);
    } else {
        let worlds = WORLDS.try_lock().ok()?;
        let machine = worlds.as_ref()?.get(&world.id())?.by_pos.get(&pos)?;
        let snapshot = world.entity_snapshot(pos)?;
        if snapshot.incarnation != machine.incarnation
            || !states()
                .get(&snapshot.state)
                .is_some_and(|kind| kind.same_block(machine.kind))
        {
            return None;
        }
        let available = if machine.kind == Kind::Creative {
            if receive { 0 } else { i64::MAX }
        } else if receive {
            i64::from(
                machine
                    .energy
                    .capacity
                    .saturating_sub(machine.energy.energy)
                    .max(0),
            )
        } else {
            i64::from(machine.energy.energy.max(0))
        };
        (pos, available)
    };
    Some(StoreQuote {
        pos,
        slot: 0,
        available,
    })
}

struct EnergyOwner;
impl settlement::Provider for EnergyOwner {
    fn plan(world: World<'_>, request: settlement::Request, decision: settlement::Decision<'_>) {
        let pos = request.port;
        let needed = if request.receive { RECEIVE } else { EXTRACT };
        if energy_access(world, pos, request.face) & needed == 0 {
            return;
        }
        let Ok(amount) = i32::try_from(request.amount) else {
            return;
        };
        if crate::wire_runtime::passive_access(world, pos, request.face).is_some() {
            crate::wire_runtime::settle(world, request, decision);
        } else if crate::accumulator::is_accumulator(world, pos) {
            crate::accumulator::settle(world, request, decision);
        } else if crate::portable_energy::is_interface(world, pos) {
            crate::portable_energy::settle(request, decision);
        } else if request.store.pos == pos && request.store.slot == 0 {
            if request.receive && crate::tesla::is_coil(world, pos) {
                crate::tesla::settle(world, pos, amount, decision);
            } else {
                settle_machine(world, pos, amount, request.receive, decision);
            }
        }
    }
}

struct MachineEdit {
    pos: Pos,
    before: content::EntitySnapshot,
    bytes: Vec<u8>,
    next: EnergyStore,
}

impl MachineEdit {
    fn prepare(
        world: World<'_>,
        machine: &Machine,
        pos: Pos,
        amount: i32,
        receive: bool,
    ) -> Option<Self> {
        let before = world.entity_snapshot(pos)?;
        if machine.dirty
            || machine.kind == Kind::Creative
            || before.incarnation != machine.incarnation
            || !states().get(&before.state)?.same_block(machine.kind)
        {
            return None;
        }
        let mut data = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt).ok()?;
        if data.get("energy") != Some(&Value::Int(machine.energy.energy)) {
            return None;
        }
        let mut next = machine.energy;
        let moved = if receive {
            next.receive(amount, false)
        } else {
            next.extract(amount, false)
        };
        if moved != amount {
            return None;
        }
        data.insert("energy".into(), Value::Int(next.energy));
        let bytes = fastnbt::to_bytes(&data).ok()?;
        Some(Self {
            pos,
            before,
            bytes,
            next,
        })
    }

    fn cell(&self) -> Participant<'_> {
        Participant {
            position: self.pos,
            expected: &self.before,
            replacement: &self.bytes,
        }
    }
}

fn settle_machine(
    world: World<'_>,
    pos: Pos,
    amount: i32,
    receive: bool,
    decision: settlement::Decision<'_>,
) -> Option<()> {
    let mut worlds = WORLDS.try_lock().ok()?;
    let machine = worlds
        .as_mut()?
        .get_mut(&world.id())?
        .by_pos
        .get_mut(&pos)?;
    let change = MachineEdit::prepare(world, machine, pos, amount, receive)?;
    if decision.commit(&[change.cell()], None) {
        machine.energy = change.next;
    }
    Some(())
}

impl settlement::group::Provider for EnergyOwner {
    fn plan(
        world: World<'_>,
        from: settlement::Request,
        to: settlement::Request,
        decision: settlement::group::Decision<'_>,
    ) {
        if [from, to]
            .iter()
            .any(|r| r.port != r.store.pos || r.store.slot != 0)
        {
            return;
        }
        if let Ok(amount) = i32::try_from(from.amount)
            && let Ok(mut lock) = WORLDS.try_lock()
            && let Some(machines) = lock.as_mut().and_then(|worlds| worlds.get_mut(&world.id()))
        {
            machines.settle_pair(world, from.port, to.port, amount, |cells| {
                decision.commit(cells, None)
            });
        }
    }
}

fn extract_to(world: World<'_>, pos: Pos, face: u8, amount: i64, sink: Sink<'_>) -> i64 {
    if energy_access(world, pos, face) & EXTRACT == 0 {
        return 0;
    }
    let amount = amount.min(i64::from(i32::MAX)) as i32;
    if crate::wire_runtime::passive_access(world, pos, face).is_some() {
        return crate::wire_runtime::extract_to(world, pos, face, amount, sink);
    }
    if crate::accumulator::is_accumulator(world, pos) {
        return crate::accumulator::extract_to(world, pos, amount, sink);
    }
    if crate::portable_energy::is_interface(world, pos) {
        return crate::portable_energy::extract_to(world, pos, amount, sink);
    }
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return 0;
    };
    let Some(kind) = states().get(&snapshot.state).copied() else {
        return 0;
    };
    if kind == Kind::Creative {
        return sink.accept(i64::from(amount));
    }
    if !matches!(kind, Kind::Alternator { .. }) {
        return 0;
    }
    let reserved = transfer_machine(world, pos, amount, false, false);
    if reserved <= 0 {
        return 0;
    }
    let accepted = sink.accept(i64::from(reserved));
    let refund = reserved - accepted as i32;
    if refund > 0 {
        let restored = with_world(world, |machines| {
            let Some(machine) = machines.by_pos.get_mut(&pos) else {
                return false;
            };
            if machine.incarnation != snapshot.incarnation
                || !matches!(machine.kind, Kind::Alternator { .. })
            {
                return false;
            }
            let previous = machine.energy;
            let dirty = machine.dirty;
            if machine.energy.produce_internal(refund) == refund {
                machine.dirty = true;
                if flush_checked(world, pos, machine) {
                    return true;
                }
            }
            machine.energy = previous;
            machine.dirty = dirty;
            false
        });
        if !restored {
            moddedmc_api::error("createaddition alternator extraction refund failed");
        }
    }
    accepted
}

fn energy_transfer(
    world: World<'_>,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    let needed = if receive { RECEIVE } else { EXTRACT };
    if amount <= 0 || energy_access(world, pos, face) & needed == 0 {
        return 0;
    }
    let amount = amount.min(i64::from(i32::MAX)) as i32;
    if crate::wire_runtime::passive_access(world, pos, face).is_some() {
        return i64::from(crate::wire_runtime::passive_transfer(
            world, pos, face, amount, receive, simulate,
        ));
    }
    i64::from(if receive {
        connector_receive(world, pos, amount, simulate)
    } else {
        connector_extract(world, pos, amount, simulate)
    })
}

pub(crate) fn connector_mode(world: World<'_>, pos: Pos, face: u8) -> u8 {
    let access = STATIONARY.get().unwrap().access(world, pos, face);
    if access & EXTRACT != 0 {
        1
    } else if access & RECEIVE != 0 {
        2
    } else {
        0
    }
}

pub(crate) fn endpoint_transfer(
    world: World<'_>,
    pos: Pos,
    face: u8,
    amount: i32,
    receive: bool,
    simulate: bool,
) -> i32 {
    STATIONARY
        .get()
        .unwrap()
        .transfer(world, pos, face, i64::from(amount), receive, simulate) as i32
}

pub(crate) fn move_energy(
    world: World<'_>,
    source: Pos,
    source_face: u8,
    target: Pos,
    target_face: u8,
    amount: i32,
) -> i32 {
    STATIONARY.get().unwrap().move_to(
        world,
        source,
        source_face,
        target,
        target_face,
        i64::from(amount),
    ) as i32
}

fn transfer_machine(world: World<'_>, pos: Pos, amount: i32, receive: bool, simulate: bool) -> i32 {
    with_world(world, |machines| {
        let Some(machine) = machines.by_pos.get_mut(&pos) else {
            return 0;
        };
        if amount <= 0
            || world.entity_snapshot(pos).is_none_or(|s| {
                s.incarnation != machine.incarnation
                    || states()
                        .get(&s.state)
                        .is_none_or(|kind| !kind.same_block(machine.kind))
            })
        {
            return 0;
        }
        if machine.kind == Kind::Creative {
            return if receive { 0 } else { amount };
        }
        let previous = machine.energy;
        let dirty = machine.dirty;
        let n = if receive {
            machine.energy.receive(amount, simulate)
        } else {
            machine.energy.extract(amount, simulate)
        };
        if !simulate && n != 0 {
            machine.dirty = true;
            if !flush_checked(world, pos, machine) {
                machine.energy = previous;
                machine.dirty = dirty;
                return 0;
            }
        }
        n
    })
}

pub(crate) fn connector_extract(world: World<'_>, pos: Pos, amount: i32, simulate: bool) -> i32 {
    if crate::portable_energy::is_interface(world, pos) {
        return crate::portable_energy::transfer(world, pos, amount, false, simulate);
    }
    if crate::accumulator::is_accumulator(world, pos) {
        return crate::accumulator::transfer(world, pos, amount, false, simulate);
    }
    transfer_machine(world, pos, amount, false, simulate)
}

pub(crate) fn connector_receive(world: World<'_>, pos: Pos, amount: i32, simulate: bool) -> i32 {
    if crate::portable_energy::is_interface(world, pos) {
        return crate::portable_energy::transfer(world, pos, amount, true, simulate);
    }
    if crate::tesla::is_coil(world, pos) {
        return crate::tesla::receive(world, pos, amount, simulate);
    }
    if crate::accumulator::is_accumulator(world, pos) {
        return crate::accumulator::transfer(world, pos, amount, true, simulate);
    }
    transfer_machine(world, pos, amount, true, simulate)
}

pub fn command(tag: u64, command: Command<'_>) -> i32 {
    let Some(api) = COMMANDS.get() else { return 0 };
    if (4..=6).contains(&tag) {
        let Some(world) = CONTENT.get().and_then(|c| c.command_world(&command)) else {
            return 0;
        };
        return crate::wire_runtime::admin(world, tag, &command);
    }
    let (Some(x), Some(y), Some(z), Some(world)) = (
        api.integer(&command, "x"),
        api.integer(&command, "y"),
        api.integer(&command, "z"),
        CONTENT.get().and_then(|c| c.command_world(&command)),
    ) else {
        return 0;
    };
    let pos = Pos { x, y, z };
    if tag == 2 {
        return crate::wire_runtime::inspect(world, pos, &command);
    }
    if tag == 3 {
        let (Some(hardness), Some(resistance)) =
            (world.destroy_speed(pos), world.blast_resistance(pos))
        else {
            return 0;
        };
        command.reply(&format!(
            "createaddition_material {x} {y} {z} hardness={hardness} resistance={resistance}"
        ));
        return 1;
    }
    with_world(world, |machines| {
        let Some(machine) = machines.by_pos.get_mut(&pos) else {
            command.reply("No loaded electrical machine");
            return 0;
        };
        let kinetics = KINETICS.get().unwrap();
        if let Some(rpm) = api.integer(&command, "rpm") {
            if !matches!(
                machine.kind,
                Kind::Motor { .. } | Kind::Pump { .. } | Kind::Servo { .. }
            ) {
                command.reply("Only an electric motor or pump accepts RPM");
                return 0;
            }
            if machine.kind.clamp_rpm(rpm) != rpm {
                command.reply("RPM outside the configured range for this machine");
                return 0;
            }
            if matches!(machine.kind, Kind::Pump { .. }) {
                if !request_pump_rpm(world, pos, machine, rpm) {
                    command.reply("Electric pump changed before its speed could be saved");
                    return 0;
                }
            } else {
                machine.rpm = rpm;
                if matches!(machine.kind, Kind::Servo { .. }) {
                    machine.servo.rpm = rpm;
                }
                machine.dirty = true;
                machine.update_kinetics(world, pos, *kinetics);
                flush(world, pos, machine);
            }
        }
        let mut reading = kinetics.read(world, pos).unwrap_or_default();
        if matches!(machine.kind, Kind::Pump { .. }) {
            reading.rpm = if machine.active {
                machine.rpm as f32
            } else {
                0.0
            };
        }
        let energy = if machine.kind == Kind::Creative {
            i32::MAX
        } else {
            machine.energy.energy
        };
        command.reply(&format!("createaddition energy={energy} active={} set_rpm={} rpm={} stress={} capacity={} overstressed={}",
            machine.active,machine.rpm,reading.rpm,reading.stress,reading.capacity,reading.overstressed));
        1
    })
}

#[cfg(test)]
mod mounted_tests {
    use super::*;

    #[test]
    fn released_charge_codec_preserves_machine_native_missing_malformed_and_signed_values() {
        for kind in [
            Kind::Motor {
                facing: 2,
                powered: false,
            },
            Kind::Alternator { facing: 2 },
            Kind::Pump {
                facing: 2,
                powered: false,
                wet: false,
            },
            Kind::Servo {
                facing: 2,
                powered: false,
                roll: 0,
            },
            Kind::Creative,
        ] {
            for (raw, expected) in [
                (None, 0),
                (Some(Value::Long(42)), 0),
                (Some(Value::Int(-9)), -9),
                (Some(Value::Int(i32::MAX)), i32::MAX),
            ] {
                let source: HashMap<String, Value> =
                    raw.map(|v| ("energy".into(), v)).into_iter().collect();
                let restored = Machine::restore(kind, 1, &fastnbt::to_bytes(&source).unwrap());
                assert_eq!(restored.energy.energy, expected);
                let mut saved = HashMap::from([
                    ("energy".into(), Value::Int(91)),
                    ("unrelated".into(), Value::Int(77)),
                ]);
                restored.save_fields(&mut saved);
                assert_eq!(
                    saved.get("energy"),
                    Some(&Value::Int(if kind == Kind::Creative {
                        91
                    } else {
                        expected
                    }))
                );
                assert_eq!(saved.get("unrelated"), Some(&Value::Int(77)));
            }
        }
    }

    #[test]
    fn mounted_motor_power_rejects_missing_or_replaced_sources() {
        let snapshot = EntitySnapshot {
            state: 18,
            incarnation: 71,
            nbt: Vec::new(),
        };
        assert!(matches_power_state(Some(&snapshot), 18, 71));
        assert!(!matches_power_state(None, 18, 71));
        assert!(!matches_power_state(Some(&snapshot), 19, 71));
        assert!(!matches_power_state(Some(&snapshot), 18, 72));
    }

    #[test]
    fn mounted_kinetic_directions_follow_create_turns_without_changing_flags() {
        let motor = Kind::Motor {
            facing: 5,
            powered: true,
        };
        let alternator = Kind::Alternator { facing: 2 };
        assert_eq!(
            motor.mounted_rotation(1, 1),
            Some(Kind::Motor {
                facing: 2,
                powered: true,
            })
        );
        assert_eq!(
            alternator.mounted_rotation(1, 1),
            Some(Kind::Alternator { facing: 4 })
        );
        for axis in 0..=2 {
            for facing in 0..=5 {
                let initial = Kind::Alternator { facing };
                let mut kind = initial;
                for _ in 0..4 {
                    kind = kind.mounted_rotation(axis, 1).unwrap();
                }
                assert_eq!(kind, initial);
            }
        }
        assert_eq!(motor.mounted_rotation(3, 1), None);
        assert_eq!(alternator.mounted_rotation(1, 4), None);
        assert_eq!(Kind::Creative.mounted_rotation(1, 1), None);
    }

    #[test]
    fn mounted_payload_retains_owned_values_but_never_the_old_network() {
        let motor = Kind::Motor {
            facing: 5,
            powered: true,
        };
        let mut saved = HashMap::from([
            ("id".into(), Value::String(MOTOR.into())),
            ("energy".into(), Value::Int(4321)),
            ("ScrollValue".into(), Value::Int(-48)),
            ("active".into(), Value::Byte(0)),
            ("MotionGuard".into(), Value::Int(111)),
            (
                "CreateKinetics".into(),
                Value::Compound(HashMap::from([("Speed".into(), Value::Float(128.0))])),
            ),
        ]);
        let bytes = fastnbt::to_bytes(&saved).unwrap();
        let payload = mounted_payload(motor, &bytes).unwrap();
        saved.remove("CreateKinetics");
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&payload).unwrap(),
            saved
        );
        let restored = Machine::restore(motor, 73, &payload);
        assert_eq!(restored.incarnation, 73);
        assert_eq!(restored.energy.energy, 4321);
        assert_eq!(restored.rpm, -48);
        assert!(!restored.active);
        assert!(mounted_payload(Kind::Alternator { facing: 2 }, &bytes).is_none());
        assert!(mounted_payload(motor, &[0, 1, 2]).is_none());
    }
}

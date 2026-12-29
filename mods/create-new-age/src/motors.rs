//! Released electrical motor tiers and their rear-mounted extensions.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, Place, Placement, ShapeBox, State, World,
    },
    services::create_kinetics::{self, Drive, Kinetics},
};

use crate::machines::{FACES, face_axis, incoming_shaft, look_face, relative};

type Tag = HashMap<String, Value>;
const IDS: [&str; 5] = [
    "basic_motor",
    "advanced_motor",
    "reinforced_motor",
    "basic_motor_extension",
    "advanced_motor_extension",
];
const NAMES: [&str; 5] = [
    "Basic Motor",
    "Advanced Motor",
    "Reinforced Motor",
    "Basic Motor Extension",
    "Advanced Motor Extension",
];
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static WORLDS: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Motor>>>> = LazyLock::new(Mutex::default);
static HAS_WORLDS: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Kind {
    tier: usize,
    face: u8,
}

impl Kind {
    fn motor(self) -> bool {
        self.tier < 3
    }
    fn selector(self) -> String {
        format!(
            "create_new_age:{}[facing={}]",
            IDS[self.tier],
            FACES[usize::from(self.face)]
        )
    }
    fn drive(self, speed: f32, stress: f32) -> Drive {
        let capacity = stress / speed;
        use crate::release_stress as r;
        let (axis, mask) = [
            r::BASIC_MOTOR_SHAFT,
            r::ADVANCED_MOTOR_SHAFT,
            r::REINFORCED_MOTOR_SHAFT,
        ][self.tier][usize::from(self.face)];
        Drive::generator(
            axis,
            mask,
            speed,
            if capacity.is_finite() {
                capacity.abs()
            } else {
                0.
            },
        )
    }
}

fn kind(content: Content, state: u32) -> Option<Kind> {
    static STATES: OnceLock<HashMap<u32, Kind>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            (0..IDS.len())
                .flat_map(|tier| (0..6).map(move |face| Kind { tier, face }))
                .filter_map(|kind| content.state(&kind.selector()).map(|state| (state, kind)))
                .collect()
        })
        .get(&state)
        .copied()
}

pub fn is_block(content: Content, state: u32) -> bool {
    kind(content, state).is_some()
}
pub fn is_motor(content: Content, state: u32) -> bool {
    kind(content, state).is_some_and(Kind::motor)
}

pub fn require() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    content::require()?.require_extension(content::WorldExtension::NeighborSignal)?;
    let _ = KINETICS.set(create_kinetics::require()?);
    Ok(())
}

fn shape(kind: Kind) -> ShapeBox {
    let (mut min, mut max) = ([2, 2, 2], [14, 14, 14]);
    let axis = usize::from(face_axis(kind.face));
    if kind.motor() || kind.face & 1 == 0 {
        min[axis] = 0;
    }
    if kind.motor() || kind.face & 1 == 1 {
        max[axis] = 16;
    }
    if !kind.motor() {
        if kind.face & 1 == 0 {
            max[axis] = 12;
        } else {
            min[axis] = 4;
        }
    }
    ShapeBox { min, max }
}

fn shaft_orientation(face: u8) -> [f32; 4] {
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match face {
        0 => [H, 0., 0., H],
        1 => [-H, 0., 0., H],
        2 => [0., 1., 0., 0.],
        4 => [0., -H, 0., H],
        5 => [0., H, 0., H],
        _ => [0., 0., 0., 1.],
    }
}

pub fn register(
    content: Content,
    registry: &mut Registry<'_>,
    placement: Place,
) -> Result<(), RegistrationError> {
    for (tier, name) in IDS.into_iter().enumerate() {
        let id = format!("create_new_age:{name}");
        let item_model = format!("create_new_age:item/{name}");
        let rows = crate::release_models::MOTOR_NATIVE_POSE_ROWS;
        let shapes = rows.map(|(face, _)| [shape(Kind { tier, face })]);
        let states: Vec<_> = rows
            .into_iter()
            .zip(&shapes)
            .map(|((face, properties), shape)| {
                let (model, x, y) = crate::release_models::pose(&id, properties)?;
                Some(State {
                    properties,
                    physical: "minecraft:iron_block",
                    model,
                    rotating_model: if tier < 3 {
                        "create:block/shaft_half"
                    } else {
                        ""
                    },
                    x,
                    y,
                    orientation: shaft_orientation(face),
                    shape,
                })
            })
            .collect::<Option<_>>()
            .ok_or(RegistrationError::InvalidDefinition)?;
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: NAMES[tier],
                entity: &id,
                item_model: &item_model,
                states: &states,
            },
            Some(placement),
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: Some([3., 3.5, 4., 4., 4.][tier]),
                map_color: None,
            },
        )?;
    }
    Ok(())
}

pub fn place(content: Content, context: Placement<'_>) -> Option<u32> {
    let mut kind = kind(content, context.state)?;
    let look = look_face(context.yaw, context.pitch);
    kind.face = if kind.motor() {
        use crate::release_stress as r;
        let placement = [
            r::BASIC_MOTOR_PLACEMENT,
            r::ADVANCED_MOTOR_PLACEMENT,
            r::REINFORCED_MOTOR_PLACEMENT,
        ][kind.tier];
        let kinetics = *KINETICS.get()?;
        placement.facing(look, context.sneak, |face| {
            incoming_shaft(&context, kinetics, face)
        })
    } else if context.sneak {
        context.face ^ 1
    } else {
        let target = |face| {
            let mut state = [content::UNLOADED_STATE];
            context
                .world
                .read(&[relative(context.position, face)], &mut state)
                && is_motor(content, state[0])
        };
        if target(context.face) {
            context.face
        } else {
            (0..6).find(|&f| target(f)).unwrap_or(context.face)
        }
    };
    content.state(&kind.selector())
}

fn number(tag: &Tag, key: &str, default: f32) -> f32 {
    match tag.get(key) {
        Some(Value::Float(v)) if v.is_finite() => *v,
        Some(Value::Int(v)) => *v as f32,
        _ => default,
    }
}

fn energy(tag: &Tag) -> i64 {
    match tag.get("energy") {
        Some(Value::Long(v)) => *v,
        _ => 0,
    }
}

fn needs_power(tag: &Tag) -> bool {
    matches!(tag.get("needsPower"), Some(Value::Byte(n)) if *n != 0)
}

fn extension(content: Content, world: World<'_>, pos: Pos, motor: Kind) -> (f32, i64) {
    let Some(snapshot) = world.entity_snapshot(relative(pos, motor.face ^ 1)) else {
        return (1., 0);
    };
    let Some(ext) = kind(content, snapshot.state).filter(|e| !e.motor() && e.face == motor.face)
    else {
        return (1., 0);
    };
    let tier = ext.tier - 3;
    let multiplier = fastnbt::from_bytes::<Tag>(&snapshot.nbt)
        .ok()
        .map_or(1., |tag| extension_multiplier(tier, &tag));
    (multiplier, crate::config::get().extension_capacity[tier])
}

// The saved ScrollValue is the behavior's integer percent, not an RPM.
fn extension_multiplier(tier: usize, tag: &Tag) -> f32 {
    let old = number(tag, "stressMultiplier", 1.);
    let value = number(tag, "ScrollValue", old * 100.) as i32;
    value.clamp(
        1,
        (crate::config::get().extension_multiplier[tier] * 100.) as i32,
    ) as f32
        / 100.
}

pub(crate) fn tooltip_capacity(
    content: Content,
    world: World<'_>,
    pos: Pos,
    state: u32,
) -> Option<i64> {
    let motor = kind(content, state).filter(|kind| kind.motor())?;
    Some(crate::config::get().motor_capacity[motor.tier] + extension(content, world, pos, motor).1)
}

#[derive(Debug, PartialEq)]
struct Output {
    energy: i64,
    speed: f32,
    stress: f32,
    used: i64,
}

// The installed Create kinetics v1 provider rejects speeds over 256 and
// capacities which cannot be multiplied by its maximum native speed.
const CREATE_MAX_RPM: f32 = 256.;

fn supported_drive(kind: Kind, speed: f32, stress: f32) -> Option<Drive> {
    if !speed.is_finite() || speed.abs() > CREATE_MAX_RPM || !stress.is_finite() || stress < 0. {
        return None;
    }
    let drive = kind.drive(speed, stress);
    ((drive.capacity * CREATE_MAX_RPM).is_finite()).then_some(drive)
}

fn step(
    kind: Kind,
    energy: i64,
    rpm: i32,
    multiplier: f32,
    extra: i64,
    enabled: bool,
    settings: &crate::config::Settings,
) -> Output {
    let tier = kind.tier;
    let total = f64::from(settings.motor_stress[tier] * multiplier) * settings.motor_su;
    // Java narrows Math.ceil to a signed int before asking its i64 store.
    let needed = i64::from((total * settings.su_to_energy).ceil() as i32);
    let stored = energy.clamp(0, settings.motor_capacity[tier] + extra);
    let mut output = Output {
        energy: stored,
        speed: 0.,
        stress: 0.,
        used: 0,
    };
    let used = if enabled {
        stored.min(needed).max(0)
    } else {
        0
    };
    if used == 0 {
        return output;
    }
    let speed = rpm.clamp(-settings.motor_speed[tier], settings.motor_speed[tier]) as f32;
    let stress = (total * f64::from(used as f32 / needed as f32)).ceil() as f32;
    if supported_drive(kind, speed, stress).is_some() {
        output.energy -= used;
        output.speed = speed;
        output.stress = stress;
        output.used = used;
    }
    output
}

pub(crate) fn receive_energy(
    content: Content,
    world: World<'_>,
    pos: Pos,
    amount: i64,
    write: crate::stationary::Write<'_>,
) -> i64 {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return 0;
    };
    let Some(motor) = kind(content, snapshot.state).filter(|k| k.motor()) else {
        return 0;
    };
    let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
        return 0;
    };
    let (_, extra) = extension(content, world, pos, motor);
    let cap = crate::config::get().motor_capacity[motor.tier] + extra;
    let stored = energy(&tag).clamp(0, cap);
    let accepted = amount.clamp(0, cap - stored);
    write.apply(world, pos, &snapshot, accepted, || {
        tag.insert("energy".into(), Value::Long(stored + accepted));
        fastnbt::to_bytes(&tag).ok()
    })
}

pub fn wrench(content: Content, world: World<'_>, pos: Pos) -> bool {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    if !is_motor(content, snapshot.state) {
        return false;
    }
    let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
        return false;
    };
    let value = !needs_power(&tag);
    tag.insert("needsPower".into(), Value::Byte(i8::from(value)));
    fastnbt::to_bytes(&tag).is_ok_and(|nbt| world.compare_entity(pos, &snapshot, &nbt))
}

struct Motor {
    kind: Kind,
    incarnation: u64,
    drive: Option<Drive>,
    restore: bool,
}

pub fn tick(content: Content, world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_WORLDS.load(Ordering::Acquire) {
        return;
    }
    let Some(&kinetics) = KINETICS.get() else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let motors = worlds.entry(world.id()).or_default();
    for event in events {
        if !matches!(
            event.reason,
            content::LOADED
                | content::UNLOADED
                | content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        let pos = event.position;
        if !motors.contains_key(&pos) && !is_motor(content, event.state) {
            continue;
        }
        if event.reason == content::UNLOADED {
            if motors.remove(&pos).is_some() {
                kinetics.unload(world, pos);
            }
            continue;
        }
        let current = world
            .entity_snapshot(pos)
            .and_then(|s| kind(content, s.state).filter(|k| k.motor()).map(|k| (s, k)));
        if let Some((snapshot, kind)) = current {
            if motors
                .get(&pos)
                .is_some_and(|m| m.kind == kind && m.incarnation == snapshot.incarnation)
            {
                continue;
            }
            if motors.remove(&pos).is_some() {
                kinetics.remove(world, pos);
            }
            motors.insert(
                pos,
                Motor {
                    kind,
                    incarnation: snapshot.incarnation,
                    drive: None,
                    restore: event.reason == content::LOADED,
                },
            );
        } else if motors.remove(&pos).is_some() {
            kinetics.remove(world, pos);
        }
    }
    motors.retain(|&pos, motor| {
        let Some((snapshot, current_kind)) = world
            .entity_snapshot(pos)
            .and_then(|s| kind(content, s.state).filter(|k| k.motor()).map(|k| (s, k)))
        else {
            kinetics.remove(world, pos);
            return false;
        };
        // A block-entity NBT reload can replace the entity without changing
        // its block state. Retire the stale kinetic node and adopt the new
        // incarnation rather than dropping the still-present motor forever.
        if snapshot.incarnation != motor.incarnation || current_kind != motor.kind {
            kinetics.remove(world, pos);
            *motor = Motor {
                kind: current_kind,
                incarnation: snapshot.incarnation,
                drive: None,
                restore: false,
            };
        }
        let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&snapshot.nbt) else {
            return true;
        };
        if motor.drive.is_none() {
            let restored = motor
                .restore
                .then(|| {
                    supported_drive(
                        motor.kind,
                        number(&tag, "aSpeed", 0.),
                        number(&tag, "actualStress", 0.),
                    )
                })
                .flatten();
            let drive = restored.unwrap_or_else(|| motor.kind.drive(0., 0.));
            if !kinetics.register(world, pos, drive, restored.is_some()) {
                return true;
            }
            motor.drive = Some(drive);
            motor.restore = false;
            // Registration may change the block entity; use a fresh snapshot next tick.
            return true;
        }
        let (multiplier, extra) = extension(content, world, pos, motor.kind);
        let requested = number(&tag, "ScrollValue", 16.) as i32;
        let output = step(
            motor.kind,
            energy(&tag),
            requested,
            multiplier,
            extra,
            needs_power(&tag) == world.has_neighbor_signal(pos),
            crate::config::get(),
        );
        let drive = motor.kind.drive(output.speed, output.stress);
        let original = tag.clone();
        tag.insert("energy".into(), Value::Long(output.energy));
        tag.insert("aSpeed".into(), Value::Float(output.speed));
        tag.insert("actualStress".into(), Value::Float(output.stress));
        tag.insert("lastGeneratedSpeed".into(), Value::Float(output.speed));
        tag.insert("lastGeneratedStress".into(), Value::Float(output.stress));
        tag.insert("eUse".into(), Value::Float(output.used as f32));
        tag.insert(
            "ScrollValue".into(),
            Value::Int(requested.clamp(
                -crate::config::get().motor_speed[motor.kind.tier],
                crate::config::get().motor_speed[motor.kind.tier],
            )),
        );
        if original != tag
            && !fastnbt::to_bytes(&tag).is_ok_and(|nbt| world.compare_entity(pos, &snapshot, &nbt))
        {
            return true;
        }
        if motor.drive != Some(drive) {
            if !world.entity_snapshot(pos).is_some_and(|current| {
                current.state == snapshot.state && current.incarnation == snapshot.incarnation
            }) {
                return true;
            }
            if kinetics.update(world, pos, drive) {
                motor.drive = Some(drive);
            } else {
                // Re-register before planning another debit rather than
                // repeatedly charging against a missing provider node.
                motor.drive = None;
            }
        }
        true
    });
    HAS_WORLDS.store(
        worlds.values().any(|entries| !entries.is_empty()),
        Ordering::Release,
    );
}

#[cfg(test)]
mod drive_tests {
    use super::*;

    const MOTOR: Kind = Kind { tier: 0, face: 5 };

    #[test]
    fn generated_motor_pose_rows_preserve_native_registration_order() -> Result<(), &'static str> {
        let rows = crate::release_models::MOTOR_NATIVE_POSE_ROWS;
        let old = [2, 3, 4, 5, 1, 0]
            .map(|face: u8| (face, format!("facing={}", FACES[usize::from(face)])));
        assert_eq!(
            rows.map(|(face, selector)| (face, selector.to_owned())),
            old
        );
        for name in IDS {
            let id = format!("create_new_age:{name}");
            for ((face, properties), (old_face, old_selector)) in rows.into_iter().zip(&old) {
                assert_eq!(face, *old_face);
                let actual =
                    crate::release_models::pose(&id, properties).ok_or("generated pose")?;
                assert_eq!(Some(actual), crate::release_models::pose(&id, old_selector));
            }
        }
        assert!(!IDS.contains(&"reinforced_motor_extension"));
        Ok(())
    }

    #[test]
    fn refused_host_drive_preserves_the_electrical_store() {
        let mut config = crate::config::DEFAULT;
        config.motor_speed[0] = 512;
        assert_eq!(
            step(MOTOR, 800, 300, 1., 0, true, &config),
            Output {
                energy: 800,
                speed: 0.,
                stress: 0.,
                used: 0
            },
        );
        config.motor_stress[0] = f32::MAX;
        let huge = step(MOTOR, 800, 1, 8., 0, true, &config);
        assert_eq!((huge.energy, huge.speed, huge.used), (800, 0., 0));
        assert!(supported_drive(MOTOR, 0., 0.).is_some());
    }

    #[test]
    fn signed_supported_drive_keeps_release_partial_and_saturated_debits() {
        let mut config = crate::config::DEFAULT;
        config.motor_speed[0] = 512;
        let partial = step(MOTOR, 1, -256, 1., 0, true, &config);
        assert_eq!(
            partial,
            Output {
                energy: 0,
                speed: -256.,
                stress: 35.,
                used: 1
            }
        );

        config.su_to_energy = 1e9;
        config.motor_capacity[0] = i64::from(i32::MAX);
        let funded = step(
            MOTOR,
            3_000_000_000,
            1,
            1.,
            i64::from(i32::MAX),
            true,
            &config,
        );
        assert_eq!(funded.used, i64::from(i32::MAX));
        assert_eq!(funded.energy, 852_516_353);
        assert_eq!(funded.stress, 512.);
    }
}

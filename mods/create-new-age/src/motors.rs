//! Released electrical motor tiers and their rear-mounted extensions.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, Place, Placement, ShapeBox, State, World,
    },
    services::create_kinetics::{self, Drive, Kinetics},
};

use crate::machines::{FACES, face_axis, look_face, preferred, relative};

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
        Drive::generator(
            face_axis(self.face),
            1 << self.face,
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
        let horizontal = format!("create_new_age:block/{name}/horizontal");
        let vertical = format!("create_new_age:block/{name}/vertical");
        let item_model = format!("create_new_age:item/{name}");
        let faces = [2, 3, 4, 5, 1, 0];
        let properties = faces.map(|f| format!("facing={}", FACES[usize::from(f)]));
        let shapes = faces.map(|face| [shape(Kind { tier, face })]);
        let states: Vec<_> = faces
            .into_iter()
            .enumerate()
            .map(|(i, face)| {
                let (x, y) =
                    [(180, 0), (0, 0), (0, 0), (0, 180), (0, 270), (0, 90)][usize::from(face)];
                State {
                    properties: &properties[i],
                    physical: "minecraft:iron_block",
                    model: if face < 2 { &vertical } else { &horizontal },
                    rotating_model: if tier < 3 {
                        "create:block/shaft_half"
                    } else {
                        ""
                    },
                    x,
                    y,
                    orientation: shaft_orientation(face),
                    shape: &shapes[i],
                }
            })
            .collect();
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
        if context.sneak {
            look
        } else {
            preferred(&context, *KINETICS.get()?).unwrap_or(look ^ 1)
        }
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

fn step(tier: usize, energy: i64, rpm: i32, multiplier: f32, extra: i64, enabled: bool) -> Output {
    let total = f64::from(crate::config::get().motor_stress[tier] * multiplier)
        * crate::config::get().motor_su;
    let needed = (total * crate::config::get().su_to_energy).ceil() as i64;
    let stored = energy.clamp(0, crate::config::get().motor_capacity[tier] + extra);
    let used = if enabled { stored.min(needed) } else { 0 };
    let (speed, stress) = if used > 0 {
        (
            rpm.clamp(
                -crate::config::get().motor_speed[tier],
                crate::config::get().motor_speed[tier],
            ) as f32,
            (total * f64::from(used as f32 / needed as f32)).ceil() as f32,
        )
    } else {
        (0., 0.)
    };
    Output {
        energy: stored - used,
        speed,
        stress,
        used,
    }
}

pub(crate) fn receive_energy(
    content: Content,
    world: World<'_>,
    pos: Pos,
    amount: i64,
    simulate: bool,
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
    if accepted == 0 || simulate {
        return accepted;
    }
    tag.insert("energy".into(), Value::Long(stored + accepted));
    if fastnbt::to_bytes(&tag).is_ok_and(|nbt| world.compare_entity(pos, &snapshot, &nbt)) {
        accepted
    } else {
        0
    }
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

/// The released value box is on every perpendicular face, except the bottom
/// of a horizontal motor. Stock clients use the two halves of that face.
pub fn adjustment(content: Content, state: u32, face: u8, hit: [f32; 3]) -> Option<bool> {
    let kind = kind(content, state)?;
    let axis = face_axis(kind.face);
    if face > 5 || face_axis(face) == axis || (face == 0 && axis != 1) {
        return None;
    }
    let (coordinate, right_positive) = if face == 1 {
        (
            hit[if axis == 0 { 2 } else { 0 }],
            matches!(kind.face, 2 | 5),
        )
    } else {
        (hit[if face < 4 { 0 } else { 2 }], matches!(face, 3 | 4))
    };
    Some((coordinate >= 0.5) == right_positive)
}

pub fn adjust(
    content: Content,
    world: World<'_>,
    pos: Pos,
    increase: bool,
    coarse: bool,
) -> Option<String> {
    let snapshot = world.entity_snapshot(pos)?;
    let kind = kind(content, snapshot.state)?;
    let mut tag = fastnbt::from_bytes::<Tag>(&snapshot.nbt).ok()?;
    let settings = crate::config::get();
    let sign: i32 = if increase { 1 } else { -1 };
    let (value, label) = if kind.motor() {
        let max = settings.motor_speed[kind.tier];
        let old = (number(&tag, "ScrollValue", 16.) as i32).clamp(-max, max);
        let mut next = old
            .saturating_add(sign * if coarse { 16 } else { 1 })
            .clamp(-max, max);
        // The released signed settings board never selects zero RPM.
        if next == 0 {
            next = sign;
        }
        (next, format!("Rotation speed {next} RPM"))
    } else {
        let tier = kind.tier - 3;
        let max = (settings.extension_multiplier[tier] * 100.) as i32;
        let step = settings.extension_step[tier];
        let old = (extension_multiplier(tier, &tag) * 100.).round() as i32;
        let next = old
            .saturating_add(sign.saturating_mul(step.saturating_mul(if coarse { 16 } else { 1 })))
            .clamp(step.min(max), max);
        tag.insert("stressMultiplier".into(), Value::Float(next as f32 / 100.));
        (next, format!("Stress multiplier {next}%"))
    };
    tag.insert("ScrollValue".into(), Value::Int(value));
    let bytes = fastnbt::to_bytes(&tag).ok()?;
    world
        .compare_entity(pos, &snapshot, &bytes)
        .then_some(label)
}

struct Motor {
    kind: Kind,
    incarnation: u64,
    drive: Option<Drive>,
    restore: bool,
}

pub fn tick(content: Content, world: World<'_>, events: &[ContentEvent]) {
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
            let drive = if motor.restore {
                motor
                    .kind
                    .drive(number(&tag, "aSpeed", 0.), number(&tag, "actualStress", 0.))
            } else {
                motor.kind.drive(0., 0.)
            };
            if !kinetics.register(world, pos, drive, motor.restore) {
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
            motor.kind.tier,
            energy(&tag),
            requested,
            multiplier,
            extra,
            needs_power(&tag) == world.has_neighbor_signal(pos),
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
        if motor.drive != Some(drive) && kinetics.update(world, pos, drive) {
            motor.drive = Some(drive);
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tier_defaults_partial_power_and_redstone() {
        assert_eq!(extension_multiplier(0, &Tag::new()), 1.);
        assert_eq!(
            extension_multiplier(0, &Tag::from([("ScrollValue".into(), Value::Int(250))])),
            2.
        );
        assert_eq!(
            extension_multiplier(1, &Tag::from([("ScrollValue".into(), Value::Int(375))])),
            3.75
        );
        for (tier, need) in [15, 60, 240].into_iter().enumerate() {
            assert_eq!(
                step(tier, 1000, -16, 1., 0, true),
                Output {
                    energy: 1000 - need,
                    speed: -16.,
                    stress: crate::config::get().motor_stress[tier],
                    used: need
                }
            );
        }
        assert_eq!(
            step(0, 5, 500, 1., 0, true),
            Output {
                energy: 0,
                speed: 128.,
                stress: 171.,
                used: 5
            }
        );
        assert_eq!(step(1, 10, 16, 1., 0, false).energy, 10);
        assert_eq!(step(0, 100000, 16, 2., 64000, true).energy, 79970);
        assert_eq!(step(0, 100000, 16, 1., 0, false).energy, 16000);
        assert_eq!(Kind { tier: 0, face: 5 }.drive(-16., 512.).capacity, 32.);
    }
}

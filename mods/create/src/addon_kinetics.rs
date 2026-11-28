//! Independent add-ons participate in Create's actual RotationPropagator and
//! KineticNetwork; this service only translates their world callbacks.

use std::{
    collections::HashMap,
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::World,
    services::{
        self, Services,
        create_kinetics::{Drive, NAME, Reading, Table, VERSION},
    },
};

use crate::{
    KineticData, WorldLevel,
    kinetics::{Be, Kind, Kinetics, MAX_ROTATION_SPEED, face_axis},
};

/// Add-on NBT remains owned by the add-on. Only this nested compound belongs
/// to Create; guarded updates preserve every other field.
const NBT_KEY: &str = "CreateKinetics";

#[derive(Clone, Copy, Debug)]
pub(crate) struct Node {
    pub drive: Drive,
    pub(crate) incarnation: u64,
}

static HOST: OnceLock<Services> = OnceLock::new();
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    register,
    update,
    detach,
    read,
    shaft_faces,
};

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    Ok(())
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: TABLE is immutable static storage with the advertised C layout.
    unsafe { host.publish(registry, NAME, VERSION, (&raw const TABLE).cast::<c_void>()) }
}

fn kind(drive: Drive) -> Option<Kind> {
    if drive.axis > 2
        || drive.shaft_faces == 0
        || drive.shaft_faces & !0x3f != 0
        || (0..6).any(|face| drive.shaft_faces & (1 << face) != 0 && face_axis(face) != drive.axis)
        || !drive.generated_rpm.is_finite()
        || drive.generated_rpm.abs() > MAX_ROTATION_SPEED
        || !drive.capacity.is_finite()
        || drive.capacity < 0.0
        || !(drive.capacity * MAX_ROTATION_SPEED).is_finite()
        || !drive.impact.is_finite()
        || drive.impact < 0.0
        || !(drive.impact * MAX_ROTATION_SPEED).is_finite()
        || (!drive.generator && (drive.generated_rpm != 0.0 || drive.capacity != 0.0))
    {
        return None;
    }
    Some(Kind::Addon {
        axis: drive.axis,
        shaft_faces: drive.shaft_faces,
        generator: drive.generator,
    })
}

fn restore(be: &mut Be, data: &HashMap<String, Value>) {
    let Some(saved) = data
        .get(NBT_KEY)
        .and_then(|value| fastnbt::from_value::<KineticData>(value).ok())
    else {
        return;
    };
    be.speed = saved.speed;
    be.source = saved.source.and_then(|source| match *source {
        [x, y, z] => Some(Pos { x, y, z }),
        _ => None,
    });
    if let Some(network) = saved.network {
        be.network = Some(network.id);
        be.capacity = network.capacity;
        be.stress = network.stress;
        be.network_size = network.size;
        be.last_stress_applied = network.added_stress;
        be.last_capacity_provided = network.added_capacity;
        be.overstressed = be.stress > be.capacity;
    }
}

/// The provider may propagate into native Create blocks as well as add-ons.
/// The host only accepts a world handle borrowed by its current callback.
fn guarded(raw: abi::WorldRef, call: impl for<'a> FnOnce(World<'a>) -> bool) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: callers of the service supply the live callback world.
        unsafe { services::with_borrowed_world(raw, call) }.unwrap_or(false)
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn register(raw: abi::WorldRef, pos: Pos, drive: Drive, load: bool) -> bool {
    let Some(kind) = kind(drive) else {
        return false;
    };
    guarded(raw, |world| {
        let Some(states) = crate::states() else {
            return false;
        };
        let Some(snapshot) = world.entity_snapshot(pos) else {
            return false;
        };
        if states.kind(snapshot.state).is_some() {
            return false;
        }
        crate::with_world(world, |kinetics| {
            let mut level = WorldLevel { world, states };
            if let Some(existing) = kinetics.get(pos) {
                let Some(node) = existing.addon else {
                    return false;
                };
                if node.incarnation == snapshot.incarnation {
                    return kinetics.update_addon(&mut level, pos, drive);
                }
                kinetics.remove(&mut level, pos);
            }
            let mut be = Be::new(kind);
            be.addon = Some(Node {
                drive,
                incarnation: snapshot.incarnation,
            });
            if load && let Ok(data) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) {
                restore(&mut be, &data);
            }
            kinetics.insert(pos, be);
            true
        })
    })
}

unsafe extern "C" fn update(raw: abi::WorldRef, pos: Pos, drive: Drive) -> bool {
    if kind(drive).is_none() {
        return false;
    }
    guarded(raw, |world| {
        let Some(states) = crate::states() else {
            return false;
        };
        crate::with_world(world, |kinetics| {
            kinetics.update_addon(&mut WorldLevel { world, states }, pos, drive)
        })
    })
}

unsafe extern "C" fn detach(raw: abi::WorldRef, pos: Pos, unload: bool) -> bool {
    guarded(raw, |world| {
        let Some(states) = crate::states() else {
            return false;
        };
        crate::with_world(world, |kinetics| {
            if kinetics.get(pos).is_none_or(|be| be.addon.is_none()) {
                return false;
            }
            if unload {
                kinetics.unload(pos);
            } else {
                kinetics.remove(&mut WorldLevel { world, states }, pos);
            }
            true
        })
    })
}

unsafe extern "C" fn read(raw: abi::WorldRef, pos: Pos, out: *mut Reading) -> bool {
    if out.is_null() {
        return false;
    }
    guarded(raw, |world| {
        crate::with_world(world, |kinetics| {
            let Some(be) = kinetics.get(pos) else {
                return false;
            };
            // SAFETY: the service caller supplies a live writable Reading.
            unsafe {
                out.write(Reading {
                    rpm: be.get_speed(),
                    theoretical_rpm: be.speed,
                    stress: be.stress,
                    capacity: be.capacity,
                    overstressed: be.overstressed,
                });
            }
            true
        })
    })
}

unsafe extern "C" fn shaft_faces(raw: abi::WorldRef, pos: Pos) -> u8 {
    let mut result = 0;
    guarded(raw, |world| {
        let Some(states) = crate::states() else {
            return false;
        };
        let mut state = [moddedmc_api::content::UNLOADED_STATE];
        if !world.read(&[pos], &mut state) {
            return false;
        }
        let kind = states.kind(state[0]).or_else(|| {
            crate::with_world(world, |kinetics| {
                kinetics.get(pos).and_then(|be| {
                    let node = be.addon?;
                    let snapshot = world.entity_snapshot(pos)?;
                    (snapshot.incarnation == node.incarnation).then_some(be.kind)
                })
            })
        });
        if let Some(kind) = kind {
            for face in 0..6 {
                if kind.has_shaft_towards(face) {
                    result |= 1 << face;
                }
            }
        }
        true
    });
    result
}

/// Called by Create's regular dirty-block flush. Do not replace the add-on's
/// own NBT or write to a different incarnation at the same position.
pub(crate) fn flush(world: World<'_>, kinetics: &mut Kinetics, pos: Pos, be: &Be) {
    let Some(node) = be.addon else { return };
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return;
    };
    if node.incarnation != snapshot.incarnation {
        return;
    }
    let Ok(mut data) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) else {
        return;
    };
    let Ok(saved) = fastnbt::to_value(crate::save(pos, be)) else {
        return;
    };
    data.insert(NBT_KEY.into(), saved);
    let Ok(bytes) = fastnbt::to_bytes(&data) else {
        return;
    };
    if !world.compare_entity(pos, &snapshot, &bytes) {
        if let Some(current) = kinetics.get_mut(pos) {
            current.dirty = true;
        }
        return;
    }
    let _ = world.rotate(pos, be.kind.axis(), be.get_speed());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_axis_faces_and_finite_stress() {
        let valid = Drive::generator(0, 1 << 5, -32.5, 12.0);
        assert!(kind(valid).is_some());
        assert!(
            kind(Drive {
                shaft_faces: 1 << 1,
                ..valid
            })
            .is_none()
        );
        assert!(
            kind(Drive {
                capacity: f32::INFINITY,
                ..valid
            })
            .is_none()
        );
        assert!(
            kind(Drive {
                impact: -1.0,
                ..valid
            })
            .is_none()
        );
        assert!(
            kind(Drive {
                generated_rpm: f32::NAN,
                ..valid
            })
            .is_none()
        );
        assert!(
            kind(Drive {
                generator: false,
                ..valid
            })
            .is_none()
        );
    }

    #[test]
    fn saved_kinetics_round_trip_without_owning_addon_fields() {
        let pos = Pos { x: 1, y: 2, z: 3 };
        let drive = Drive::consumer(0, 0x30, 4.0);
        let mut before = Be::new(kind(drive).unwrap());
        before.speed = -32.5;
        before.source = Some(Pos { x: 0, ..pos });
        before.network = Some(17);
        before.capacity = 32.0;
        before.stress = 130.0;
        before.network_size = 2;
        before.last_stress_applied = 4.0;
        let mut data: HashMap<String, Value> = HashMap::from([("energy".into(), Value::Int(900))]);
        data.insert(
            NBT_KEY.into(),
            fastnbt::to_value(crate::save(pos, &before)).unwrap(),
        );
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let data = fastnbt::from_bytes(&bytes).unwrap();
        let mut after = Be::new(kind(drive).unwrap());
        restore(&mut after, &data);
        assert_eq!(data["energy"], Value::Int(900));
        assert_eq!(after.speed, -32.5);
        assert_eq!(after.source, before.source);
        assert_eq!(after.network, Some(17));
        assert_eq!(after.last_stress_applied, 4.0);
        assert!(after.overstressed);
        assert_eq!(after.get_speed(), 0.0);
    }
}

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
        create_kinetics::{Drive, NAME, Reading, STRESS_RULES, StressRules, Table, VERSION},
    },
};

use crate::{
    KineticData, WorldLevel,
    kinetics::{Be, Kind, MAX_ROTATION_SPEED, face_axis},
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
    static POLICY: OnceLock<StressRules> = OnceLock::new();
    let policy = POLICY.get_or_init(|| StressRules {
        size: size_of::<StressRules>(),
        enabled: crate::server_settings::stress_enabled(),
    });
    // SAFETY: both immutable C tables remain at the published addresses for process life.
    unsafe {
        host.publish(registry, NAME, VERSION, (&raw const TABLE).cast::<c_void>())?;
        host.publish(
            registry,
            STRESS_RULES,
            VERSION,
            std::ptr::from_ref(policy).cast(),
        )
    }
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

pub(super) fn saved_kinetics(nbt: &[u8]) -> Option<KineticData> {
    let data = fastnbt::from_bytes::<HashMap<String, Value>>(nbt).ok()?;
    fastnbt::from_value(data.get(NBT_KEY)?).ok()
}

fn restore(be: &mut Be, saved: KineticData) {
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
        be.overstressed = crate::server_settings::overstressed(be.capacity, be.stress);
    }
}

/// The provider may propagate into native Create blocks as well as add-ons.
/// The host only accepts a world handle borrowed by its current callback.
pub(crate) fn guarded(raw: abi::WorldRef, call: impl for<'a> FnOnce(World<'a>) -> bool) -> bool {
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
            if load && let Some(data) = saved_kinetics(&snapshot.nbt) {
                restore(&mut be, data);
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

/// Resolve the same native/add-on IRotate implementations for observation and
/// for placement. An unloaded or replaced neighbor must not steer a new block.
/// Cache the tiny number of candidates once; no host call holds the world lock.
pub(crate) fn loaded_kinds<const N: usize>(
    world: World<'_>,
    states: &crate::StateIds,
    positions: [Pos; N],
    ids: [u32; N],
) -> [Option<Kind>; N] {
    let mut kinds = ids.map(|id| states.kind(id));
    if kinds.iter().all(Option::is_some) {
        return kinds;
    }
    let world_id = world.id();
    let pending: [_; N] = {
        let worlds = crate::WORLDS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(kinetics) = worlds.as_ref().and_then(|ws| ws.get(&world_id)) else {
            return kinds;
        };
        std::array::from_fn(|i| {
            if kinds[i].is_some() {
                return None;
            }
            let be = kinetics.get(positions[i])?;
            Some((be.kind, be.addon?.incarnation))
        })
    };
    for (i, candidate) in pending.into_iter().enumerate() {
        if let Some((kind, incarnation)) = candidate
            && world
                .entity_snapshot(positions[i])
                .is_some_and(|s| s.state == ids[i] && s.incarnation == incarnation)
        {
            kinds[i] = Some(kind);
        }
    }
    kinds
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
        let [kind] = loaded_kinds(world, states, [pos], state);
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
pub(crate) fn flush(world: World<'_>, pos: Pos, be: &Be) -> bool {
    let Some(node) = be.addon else { return false };
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    if node.incarnation != snapshot.incarnation {
        return false;
    }
    let Ok(mut data) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) else {
        return false;
    };
    let Ok(saved) = fastnbt::to_value(crate::save(pos, be)) else {
        return false;
    };
    data.insert(NBT_KEY.into(), saved);
    let Ok(bytes) = fastnbt::to_bytes(&data) else {
        return false;
    };
    if !world.compare_entity(pos, &snapshot, &bytes) {
        return false;
    }
    let _ = world.rotate(pos, be.kind.axis(), be.get_speed());
    true
}

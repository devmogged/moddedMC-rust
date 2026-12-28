//! External bearing controllers use Create's native contraption runtime.
use crate::bearing::{BearingData, MechanicalBearing};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::World,
    multi_entity_cas::Participant,
    services::{
        self, Services,
        create_bearings::{NAME, Table, VERSION},
        stationary_energy::{StoreQuote, settlement},
    },
};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

const KEY: &str = "CreateExternalBearing";
static HOST: OnceLock<Services> = OnceLock::new();
static TABLE: Table = Table {
    size: size_of::<Table>(),
    assemble,
    rotate,
    disassemble,
    read,
    detach,
};
struct Entry {
    incarnation: u64,
    facing: u8,
    bearing: MechanicalBearing,
    pending_save: bool,
}

fn docked_owner(entries: &mut Entries, world: World<'_>, target: Pos) -> Option<(usize, Pos)> {
    let mut found = None;
    for (&(id, pos), entry) in entries.iter_mut() {
        if id != world.id()
            || world
                .entity_snapshot(pos)
                .is_none_or(|s| s.incarnation != entry.incarnation)
        {
            continue;
        }
        if entry
            .bearing
            .data
            .mounted_blocks()
            .is_some_and(|body| crate::addon_mounted_energy::connected(body, world, target))
        {
            if found.is_some() {
                return None;
            }
            found = Some((id, pos));
        }
    }
    found
}

/// A retained same-world external claimant fences the new ordinary native
/// route even while its controller is stale or pending. The old external
/// owner lookup remains unchanged; failure to inspect is not absence.
pub(crate) fn has_energy_dock(world: World<'_>, target: Pos) -> Option<bool> {
    let mut lock = ENTRIES.try_lock().ok()?;
    Some(lock.as_mut().is_some_and(|entries| {
        entries.iter_mut().any(|(&(id, _), entry)| {
            id == world.id()
                && entry
                    .bearing
                    .data
                    .mounted_blocks()
                    .is_some_and(|body| crate::addon_mounted_energy::connected(body, world, target))
        })
    }))
}

/// Read-only presentation of the external bearing's already admitted energy docks.
pub(crate) fn visit_energy_visuals(
    world: World<'_>,
    now: i64,
    mut visit: impl FnMut(Pos, f64),
) -> Option<()> {
    let mut lock = ENTRIES.try_lock().ok()?;
    if let Some(entries) = lock.as_mut() {
        for (&(id, pos), entry) in entries {
            if id != world.id()
                || entry.pending_save
                || world
                    .entity_snapshot(pos)
                    .is_none_or(|snapshot| snapshot.incarnation != entry.incarnation)
            {
                continue;
            }
            if let Some(body) = entry.bearing.data.mounted_blocks() {
                for (target, distance) in body
                    .docks
                    .values()
                    .filter_map(|dock| dock.energy_visual_target(world, now))
                {
                    visit(target, distance);
                }
            }
        }
    }
    Some(())
}

pub(crate) fn energy_quote(world: World<'_>, target: Pos, receive: bool) -> Option<StoreQuote> {
    let mut lock = ENTRIES.try_lock().ok()?;
    let entries = lock.as_mut()?;
    let key = docked_owner(entries, world, target)?;
    let entry = entries.get_mut(&key)?;
    if entry.pending_save {
        return None;
    }
    let body = entry.bearing.data.mounted_blocks()?;
    Some(StoreQuote {
        pos: key.1,
        slot: u32::MAX,
        available: crate::addon_mounted_energy::available(body, receive)?,
    })
}

struct BearingChange {
    key: (usize, Pos),
    port: Pos,
    before: moddedmc_api::content::EntitySnapshot,
    dock: moddedmc_api::content::EntitySnapshot,
    bytes: Vec<u8>,
    next: BearingData,
}

impl BearingChange {
    fn prepare(
        entries: &mut Entries,
        world: World<'_>,
        request: settlement::Request,
    ) -> Option<Self> {
        let port = request.port;
        let key = docked_owner(entries, world, port)?;
        if request.store.pos != key.1 || request.store.slot != u32::MAX {
            return None;
        }
        let entry = entries.get_mut(&key)?;
        let before = world.entity_snapshot(key.1)?;
        let dock = world.entity_snapshot(port)?;
        if entry.pending_save || entry.incarnation != before.incarnation {
            return None;
        }
        let amount = i32::try_from(request.amount).ok()?;
        let mut next = entry.bearing.data.clone();
        if crate::addon_mounted_energy::transfer_body(
            next.mounted_blocks()?,
            world,
            port,
            amount,
            request.receive,
            false,
        ) != amount
        {
            return None;
        }
        let mut data = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt).ok()?;
        // Preserve unrelated servo fields. Only replace a body if the saved
        // owner still agrees with the live contraption.
        if data.get(KEY)? != &bearing_value(entry.facing, &entry.bearing.data)? {
            return None;
        }
        data.insert(KEY.into(), bearing_value(entry.facing, &next)?);
        let bytes = fastnbt::to_bytes(&data).ok()?;
        Some(Self {
            key,
            port,
            before,
            dock,
            bytes,
            next,
        })
    }

    fn cells(&self) -> [Participant<'_>; 2] {
        [
            Participant {
                position: self.key.1,
                expected: &self.before,
                replacement: &self.bytes,
            },
            Participant {
                position: self.port,
                expected: &self.dock,
                replacement: &self.dock.nbt,
            },
        ]
    }

    fn publish(self, entries: &mut Entries) {
        entries
            .get_mut(&self.key)
            .expect("locked bearing")
            .bearing
            .data = self.next;
    }
}

pub(crate) fn settle(
    world: World<'_>,
    request: settlement::Request,
    decision: settlement::Decision<'_>,
) {
    if let Ok(mut lock) = ENTRIES.try_lock()
        && let Some(entries) = lock.as_mut()
        && let Some(change) = BearingChange::prepare(entries, world, request)
        && decision.commit(&change.cells(), None)
    {
        change.publish(entries);
    }
}

pub(crate) struct BearingGroup;
impl settlement::group::Provider for BearingGroup {
    fn plan(
        world: World<'_>,
        from: settlement::Request,
        to: settlement::Request,
        decision: settlement::group::Decision<'_>,
    ) {
        let Ok(mut lock) = ENTRIES.try_lock() else {
            return;
        };
        let Some(entries) = lock.as_mut() else { return };
        let Some(source) = BearingChange::prepare(entries, world, from) else {
            return;
        };
        let Some(target) = BearingChange::prepare(entries, world, to) else {
            return;
        };
        let [debit, source_dock] = source.cells();
        let [credit, target_dock] = target.cells();
        if decision.commit(&[debit, source_dock, credit, target_dock], None) {
            source.publish(entries);
            target.publish(entries);
        }
    }
}

pub(crate) fn transfer_energy(
    world: World<'_>,
    target: Pos,
    amount: i32,
    receive: bool,
    simulate: bool,
) -> i32 {
    let mut lock = ENTRIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(entries) = lock.as_mut() else {
        return 0;
    };
    let Some(key) = docked_owner(entries, world, target) else {
        return 0;
    };
    let entry = entries.get_mut(&key).unwrap();
    if entry.pending_save && (simulate || !flush(world, key.1, entry)) {
        return 0;
    }
    let Some(body) = entry.bearing.data.mounted_blocks() else {
        return 0;
    };
    if simulate {
        return crate::addon_mounted_energy::transfer_body(
            body, world, target, amount, receive, true,
        );
    }
    let old = body.clone();
    let moved =
        crate::addon_mounted_energy::transfer_body(body, world, target, amount, receive, false);
    if moved > 0 && !flush(world, key.1, entry) {
        *entry.bearing.data.mounted_blocks().unwrap() = old;
        entry.pending_save = false;
        return 0;
    }
    moved
}

pub(crate) fn extract_to(
    world: World<'_>,
    target: Pos,
    amount: i32,
    sink: impl FnOnce(i32) -> i32,
) -> i32 {
    let reservation = (|| {
        let mut lock = ENTRIES.try_lock().ok()?;
        let entries = lock.as_mut()?;
        let key = docked_owner(entries, world, target)?;
        let entry = entries.get_mut(&key)?;
        if entry.pending_save && !flush(world, key.1, entry) {
            return None;
        }
        let body = entry.bearing.data.mounted_blocks()?;
        let before = body.clone();
        let reserved =
            crate::addon_mounted_energy::transfer_body(body, world, target, amount, false, false);
        if reserved <= 0 {
            return None;
        }
        if !flush(world, key.1, entry) {
            *entry.bearing.data.mounted_blocks()? = before;
            entry.pending_save = false;
            return None;
        }
        Some((key, entry.incarnation, before, reserved))
    })();
    let Some((key, incarnation, before, reserved)) = reservation else {
        return 0;
    };
    let accepted = sink(reserved).clamp(0, reserved);
    if accepted < reserved {
        let restored = (|| {
            let mut lock = ENTRIES.try_lock().ok()?;
            let entry = lock.as_mut()?.get_mut(&key)?;
            if entry.incarnation != incarnation
                || world.entity_snapshot(key.1)?.incarnation != incarnation
            {
                return None;
            }
            let body = entry.bearing.data.mounted_blocks()?;
            let previous = body.clone();
            if !crate::addon_mounted_energy::refund_extraction(body, &before, reserved, accepted) {
                return None;
            }
            if !flush(world, key.1, entry) {
                *entry.bearing.data.mounted_blocks()? = previous;
                entry.pending_save = false;
                return None;
            }
            Some(())
        })();
        if restored.is_none() {
            moddedmc_api::error("mounted energy extraction refund failed");
        }
    }
    accepted
}
type Entries = HashMap<(usize, Pos), Entry>;
static ENTRIES: Mutex<Option<Entries>> = Mutex::new(None);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    Ok(())
}
pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable static table for the advertised version.
    unsafe { host.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

fn bearing_value(facing: u8, data: &BearingData) -> Option<Value> {
    Some(Value::Compound(HashMap::from([
        ("Facing".into(), Value::Byte(facing as i8)),
        ("Bearing".into(), fastnbt::to_value(data).ok()?),
    ])))
}

fn save(world: World<'_>, pos: Pos, entry: &Entry) -> bool {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    if snapshot.incarnation != entry.incarnation {
        return false;
    }
    let Ok(mut data) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt) else {
        return false;
    };
    if entry.bearing.controlled_angle().is_some() {
        let Some(bearing) = bearing_value(entry.facing, &entry.bearing.data) else {
            return false;
        };
        data.insert(KEY.into(), bearing);
    } else {
        data.remove(KEY);
    }
    let Ok(bytes) = fastnbt::to_bytes(&data) else {
        return false;
    };
    world.compare_entity(pos, &snapshot, &bytes)
}

/// Keep the runtime ownership record until the guarded write succeeds.
fn flush(world: World<'_>, pos: Pos, entry: &mut Entry) -> bool {
    entry.pending_save = !save(world, pos, entry);
    !entry.pending_save
}
/// Missing ownership is idle; malformed ownership must never be treated as idle.
fn decode(nbt: &[u8], facing: u8) -> Option<(u8, BearingData)> {
    let mut data = fastnbt::from_bytes::<HashMap<String, Value>>(nbt).ok()?;
    let Some(saved) = data.remove(KEY) else {
        return Some((facing, BearingData::default()));
    };
    let Value::Compound(mut fields) = saved else {
        return None;
    };
    let Value::Byte(face) = fields.remove("Facing")? else {
        return None;
    };
    if !(0..6).contains(&face) {
        return None;
    }
    let bearing: BearingData = fastnbt::from_value(&fields.remove("Bearing")?).ok()?;
    bearing
        .valid_external_body()
        .then_some((face as u8, bearing))
}
fn with_entry(
    world: World<'_>,
    pos: Pos,
    facing: Option<u8>,
    call: impl FnOnce(&mut Entry) -> bool,
) -> bool {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    let mut lock = ENTRIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entries = lock.get_or_insert_with(HashMap::new);
    let key = (world.id(), pos);
    if entries
        .get(&key)
        .is_some_and(|e| e.incarnation != snapshot.incarnation)
    {
        // Retain a displaced controller's owned structure until matching removal.
        if entries
            .get(&key)
            .is_some_and(|e| e.pending_save || e.bearing.controlled_angle().is_some())
        {
            return false;
        }
        if let Some(mut old) = entries.remove(&key) {
            old.bearing.clear_displays(world);
        }
    }
    if let std::collections::hash_map::Entry::Vacant(slot) = entries.entry(key) {
        let Some((face, data)) = decode(&snapshot.nbt, facing.unwrap_or(0)) else {
            return false;
        };
        let mut bearing = MechanicalBearing::default();
        bearing.data = data;
        slot.insert(Entry {
            incarnation: snapshot.incarnation,
            facing: face,
            bearing,
            pending_save: false,
        });
    }
    let entry = entries.get_mut(&key).unwrap();
    if entry.pending_save && !flush(world, pos, entry) {
        return false;
    }
    call(entry)
}

unsafe extern "C" fn assemble(raw: abi::WorldRef, pos: Pos, facing: u8) -> bool {
    if facing >= 6 {
        return false;
    }
    crate::addon_kinetics::guarded(raw, |world| {
        let Some(states) = crate::states() else {
            return false;
        };
        with_entry(world, pos, Some(facing), |entry| {
            if entry.bearing.controlled_angle().is_some() {
                return false;
            }
            entry.facing = facing;
            crate::with_world(world, |kinetics| {
                entry.bearing.controlled_assemble(
                    world,
                    &states.contraption_blocks,
                    pos,
                    facing,
                    kinetics,
                ) && flush(world, pos, entry)
            })
        })
    })
}

unsafe extern "C" fn rotate(raw: abi::WorldRef, pos: Pos, angle: f32, out: *mut f32) -> bool {
    if out.is_null() || !angle.is_finite() {
        return false;
    }
    crate::addon_kinetics::guarded(raw, |world| {
        with_entry(world, pos, None, |entry| {
            let Some(actual) = entry.bearing.controlled_rotate(world, entry.facing, angle) else {
                return false;
            };
            if !flush(world, pos, entry) {
                return false;
            }
            // SAFETY: caller supplies writable output for this synchronous call.
            unsafe { out.write(actual) };
            true
        })
    })
}

unsafe extern "C" fn disassemble(raw: abi::WorldRef, pos: Pos, angle: f32) -> bool {
    if !angle.is_finite() {
        return false;
    }
    crate::addon_kinetics::guarded(raw, |world| {
        let Some(states) = crate::states() else {
            return false;
        };
        with_entry(world, pos, None, |entry| {
            entry.bearing.controlled_disassemble(
                world,
                &states.contraption_blocks,
                entry.facing,
                angle,
            ) && flush(world, pos, entry)
        })
    })
}

unsafe extern "C" fn read(raw: abi::WorldRef, pos: Pos, out: *mut f32) -> bool {
    if out.is_null() {
        return false;
    }
    crate::addon_kinetics::guarded(raw, |world| {
        with_entry(world, pos, None, |entry| {
            let Some(angle) = entry.bearing.controlled_angle() else {
                return false;
            };
            // SAFETY: caller supplies writable output.
            unsafe { out.write(angle) };
            true
        })
    })
}

unsafe extern "C" fn detach(raw: abi::WorldRef, pos: Pos, incarnation: u64, unload: bool) -> bool {
    crate::addon_kinetics::guarded(raw, |world| {
        let Some(states) = crate::states() else {
            return false;
        };
        let mut lock = ENTRIES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(mut entry) = lock.as_mut().and_then(|entries| {
            let key = (world.id(), pos);
            if entries
                .get(&key)
                .is_some_and(|entry| entry.incarnation == incarnation)
            {
                if unload {
                    let entry = entries.get_mut(&key)?;
                    if entry.pending_save && !flush(world, pos, entry) {
                        entry.bearing.clear_displays(world);
                        return None;
                    }
                }
                entries.remove(&key)
            } else {
                None
            }
        }) else {
            return false;
        };
        if unload {
            entry.bearing.clear_displays(world);
        } else {
            entry
                .bearing
                .controlled_remove(world, &states.contraption_blocks, pos, entry.facing);
        }
        true
    })
}

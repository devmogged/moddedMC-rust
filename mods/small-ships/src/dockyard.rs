//! Dockyard discovery, journaled construction, and service reservations.
use crate::{
    API, LIVE,
    ammo::AmmoStock,
    cannons, cargo,
    construction::{self, HullChoice},
    ship::{Ship, TYPES, WOODS, profile},
};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry,
    content::{Block, BlockMaterial, Content, Placement, State, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock},
};
use moddedmc_api::{
    block_output::{ArchiveEdit, CellEdit},
    content::{ContentEvent, EntitySnapshot},
    native_entity::{DataEdit, PayloadEdit, Spawn, SpawnSource},
    player_transactions::{self, BlockEntityEdit},
    saved_data::Key,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock},
};

const ID: &str = "smallships:dockyard";
const FACING: [&str; 4] = ["north", "east", "south", "west"];
const CLAIM_KEY: &str = "smallships:service";
const RANGE: f64 = 16.;
const LEASE_TICKS: i64 = 40;
const BUILD_ACTION: i32 = 100;
const ADDON_BUILD_ACTION: i32 = BUILD_ACTION + (WOODS.len() * TYPES.len()) as i32;
const JOB_KEY: &str = "smallships:yard_job";
const SERVICE_KEY: &str = "smallships:yard_service";
const SERVICE_ACTION: i32 = 200;
const UPGRADE_ITEMS: [&str; 3] = [
    "smallships:iron_scantlings",
    "smallships:cotton_sails",
    "smallships:copper_plating",
];
static YARDS: LazyLock<Mutex<HashMap<String, HashSet<Pos>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static REMOVALS_KEY: OnceLock<Key> = OnceLock::new();
// The save-global archive is shared by the removal callback and yard ticks.
static UNCOMMITTED_REMOVALS: LazyLock<Mutex<HashSet<RemovedTarget>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

#[derive(Debug, Serialize, Deserialize)]
struct BuildJob {
    kind: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    addon_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    geometry: Option<crate::ship::HullGeometry>,
    wood: usize,
    site: [i32; 3],
    remaining: u32,
    #[serde(default)]
    elapsed: u32,
    uuid: [u8; 16],
}

impl BuildJob {
    fn ship(&self) -> Option<crate::Ship> {
        let mut ship = crate::Ship::new(self.wood, self.kind, 0.)?;
        ship.addon_id.clone_from(&self.addon_id);
        ship.geometry.clone_from(&self.geometry);
        ship.sail_health = Some(ship.max_sail_hp());
        ship.valid().then_some(ship)
    }
}

type Compound = HashMap<String, fastnbt::Value>;

fn job(snapshot: &EntitySnapshot) -> Option<(Compound, Option<BuildJob>)> {
    let fields: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let pending = match fields.get(JOB_KEY) {
        None => None,
        Some(fastnbt::Value::String(value)) => {
            let build: BuildJob = serde_json::from_str(value).ok()?;
            profile(build.kind)?;
            WOODS.get(build.wood)?;
            if !build
                .addon_id
                .as_deref()
                .is_none_or(construction::addon_id_valid)
                || build
                    .geometry
                    .as_ref()
                    .is_some_and(|geometry| build.addon_id.is_none() || !geometry.valid())
            {
                return None;
            }
            Some(build)
        }
        _ => return None,
    };
    Some((fields, pending))
}

fn job_image(mut fields: Compound, pending: Option<&BuildJob>) -> Option<Vec<u8>> {
    if let Some(build) = pending {
        fields.insert(
            JOB_KEY.into(),
            fastnbt::Value::String(serde_json::to_string(build).ok()?),
        );
    } else {
        fields.remove(JOB_KEY);
    }
    fastnbt::to_bytes(&fields).ok()
}

fn yard_busy(world: World<'_>, yard: Pos) -> bool {
    !matches!(
        world
            .entity_snapshot(yard)
            .and_then(|snapshot| job(&snapshot)),
        Some((fields, None)) if !fields.contains_key(SERVICE_KEY)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Service {
    Hull,
    Sail,
    RepairBoth,
    Upgrade { index: usize, install: bool },
    Cannon { slot: u8, install: bool },
    Shield { slot: u8, install: bool },
    Banner { sail: bool, install: bool },
    Dye,
}

impl Service {
    fn fitting_index(self) -> Option<usize> {
        match self {
            Self::Shield {
                slot,
                install: true,
            } if usize::from(slot) < crate::shields::CAPACITY => Some(usize::from(slot)),
            Self::Banner {
                sail,
                install: true,
            } => Some(10 + usize::from(sail)),
            Self::Dye => Some(12),
            _ => None,
        }
    }
}

// Six bits per fitting row: zero means no source, 1..=36 names a physical
// main-inventory slot. The entire plan travels in the dialog action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FittingSlots(u128);

impl FittingSlots {
    fn get(self, operation: Service) -> Option<u32> {
        let value = ((self.0 >> (operation.fitting_index()? * 6)) & 63) as u32;
        value.checked_sub(1).filter(|slot| *slot < 36)
    }

    fn set(&mut self, operation: Service, slot: Option<u32>) -> Option<()> {
        let shift = operation.fitting_index()? * 6;
        let value = match slot {
            Some(slot) if slot < 36 => u128::from(slot + 1),
            None => 0,
            _ => return None,
        };
        self.0 = (self.0 & !(63 << shift)) | (value << shift);
        Some(())
    }

    fn valid_for(self, operations: &[Service]) -> bool {
        let mut expected = Self::default();
        for &operation in operations {
            if operation.fitting_index().is_some() {
                let Some(slot) = self.get(operation) else {
                    return false;
                };
                if expected.set(operation, Some(slot)).is_none() {
                    return false;
                }
            }
        }
        self == expected
    }
}

fn fitted_stack(operation: Service, sail_color: u8, stack: &Compound) -> Option<Vec<u8>> {
    match operation {
        Service::Shield { install: true, .. } => {
            fastnbt::to_bytes(&crate::shields::single_shield(stack.clone())?).ok()
        }
        Service::Banner { install: true, .. } => {
            fastnbt::to_bytes(&crate::banner::single_banner(stack.clone())?).ok()
        }
        Service::Dye => Some(vec![crate::damage::changed_sail_color(
            sail_color,
            crate::supplies::id(stack)?,
        )?]),
        _ => None,
    }
}

#[derive(Default)]
struct FittingInputs(Vec<(crate::supplies::Slot, i32)>);

impl FittingInputs {
    fn fit(
        &mut self,
        index: u32,
        operation: Service,
        sail_color: u8,
        read: impl FnOnce(u32) -> Option<crate::supplies::Slot>,
    ) -> Option<Vec<u8>> {
        if index >= 36 {
            return None;
        }
        let (slot, used) = if let Some(i) = self.0.iter().position(|(slot, _)| slot.index == index)
        {
            &mut self.0[i]
        } else {
            let slot = read(index)?;
            if slot.index != index {
                return None;
            }
            self.0.push((slot, 0));
            self.0.last_mut()?
        };
        let fitted = fitted_stack(operation, sail_color, &slot.stack)?;
        let count = used.checked_add(1)?;
        // A shared source can fund several rows only up to its exact count.
        let mut remainder = slot.stack.clone();
        crate::supplies::take(&mut remainder, count)?;
        *used = count;
        Some(fitted)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ServiceStep {
    operation: Service,
    refund: Option<(String, u32)>,
    #[serde(default)]
    refund_stack: Option<Vec<u8>>,
    #[serde(default)]
    fitted: Option<Vec<u8>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ServiceJob {
    target: [u8; 16],
    claim: [i32; 4],
    remaining: u32,
    #[serde(default)]
    elapsed: u32,
    // Keep the first operation at its original JSON keys for saved jobs.
    #[serde(flatten)]
    step: ServiceStep,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    additional: Vec<ServiceStep>,
    #[serde(default)]
    finished: bool,
    #[serde(default)]
    target_removed: bool,
}

impl ServiceJob {
    fn steps(&self) -> impl Iterator<Item = &ServiceStep> {
        std::iter::once(&self.step).chain(&self.additional)
    }
}

fn service_job(fields: &Compound) -> Option<ServiceJob> {
    let fastnbt::Value::String(value) = fields.get(SERVICE_KEY)? else {
        return None;
    };
    serde_json::from_str(value).ok()
}

fn service_image(mut fields: Compound, pending: Option<&ServiceJob>) -> Option<Vec<u8>> {
    if let Some(pending) = pending {
        fields.insert(
            SERVICE_KEY.into(),
            fastnbt::Value::String(serde_json::to_string(pending).ok()?),
        );
    } else {
        fields.remove(SERVICE_KEY);
    }
    fastnbt::to_bytes(&fields).ok()
}

// DockyardBlockEntity.java:215-221,570-574,743-747: a wreck cannot
// start new work, but a ship that sinks during paid work is still its target.
fn service_target(bytes: &[u8], existing_job: bool) -> Option<crate::Ship> {
    let ship: crate::Ship = serde_json::from_slice(bytes).ok()?;
    (ship.valid() && (existing_job || (ship.removal.is_none() && !ship.wreck.sunken())))
        .then_some(ship)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct RemovedTarget {
    target: [u8; 16],
    claim: [i32; 4],
    dimension: String,
    yard: [i32; 3],
}

impl RemovedTarget {
    fn yard_in(&self, dimension: &str) -> Option<Pos> {
        let [x, y, z] = self.yard;
        (self.dimension == dimension).then_some(Pos { x, y, z })
    }
}

fn mark_removed(fields: Compound, removed: &RemovedTarget) -> Option<Vec<u8>> {
    let mut pending = service_job(&fields)?;
    if pending.finished || pending.target != removed.target || pending.claim != removed.claim {
        return None;
    }
    pending.target_removed = true;
    service_image(fields, Some(&pending))
}

#[derive(Default, Serialize, Deserialize)]
struct RemovalArchive {
    #[serde(default)]
    revision: i64,
    targets: HashSet<RemovedTarget>,
    drops: Vec<PendingDrops>,
}

#[derive(Serialize, Deserialize)]
struct PendingDrops {
    dimension: String,
    position: [f64; 3],
    stacks: Vec<fastnbt::ByteArray>,
}

impl RemovalArchive {
    fn read(bytes: Option<&[u8]>) -> Option<Self> {
        match bytes {
            Some(bytes) if bytes.starts_with(b"[") => Some(Self {
                targets: serde_json::from_slice(bytes).ok()?,
                ..Self::default()
            }),
            Some(bytes) => fastnbt::from_bytes(bytes).ok(),
            None => Some(Self::default()),
        }
    }

    fn encode(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }

    fn add_drops(&mut self, dimension: &str, position: [f64; 3], stacks: Vec<Vec<u8>>) {
        if !stacks.is_empty() {
            self.drops.push(PendingDrops {
                dimension: dimension.into(),
                position,
                stacks: stacks
                    .into_iter()
                    .map(|stack| {
                        fastnbt::ByteArray::new(stack.into_iter().map(u8::cast_signed).collect())
                    })
                    .collect(),
            });
        }
    }

    fn take_drops(&mut self, index: usize) -> Vec<Vec<u8>> {
        let row = &mut self.drops[index];
        let limit = row
            .stacks
            .len()
            .min(moddedmc_api::abi::MAX_BLOCK_BREAK_DROPS);
        let result = row
            .stacks
            .drain(..limit)
            .map(|stack| {
                stack
                    .into_inner()
                    .into_iter()
                    .map(i8::cast_unsigned)
                    .collect()
            })
            .collect();
        if row.stacks.is_empty() {
            self.drops.remove(index);
        }
        result
    }
}

pub(crate) fn discard_hull(
    world: World<'_>,
    actor: Entity<'_>,
    expected_payload: &[u8],
    drops: bool,
) -> Option<bool> {
    let api = API.get()?;
    let key = *REMOVALS_KEY.get()?;
    let target = api.mobs.uuid(actor)?;
    let dimension = world.dimension_id()?;
    let position = actor.view()?.position;
    let _archive_guard = UNCOMMITTED_REMOVALS.lock().unwrap();
    let before = api.saved_data.read(&world, key);
    Some(
        api.hull_discard
            .discard(world, actor, key, before.as_deref(), |record| {
                let archive = RemovalArchive::read(before.as_deref())?;
                let archive = plan_hull_discard(
                    archive,
                    record,
                    expected_payload,
                    target,
                    (dimension, position),
                    drops,
                )?;
                // The archive owns every stack as soon as the source actor is removed.
                // It can outlive unloaded chunks and holds larger than one drop batch.
                Some((archive.encode()?, Vec::new()))
            }),
    )
}

fn plan_hull_discard(
    mut archive: RemovalArchive,
    record: &[u8],
    expected_payload: &[u8],
    target: [u8; 16],
    (dimension, position): (&str, [f64; 3]),
    drops: bool,
) -> Option<RemovalArchive> {
    use fastnbt::Value;
    let data = discard_record(record, expected_payload)?;
    if let Some(saved) = data.get(CLAIM_KEY) {
        let claim: Reservation = fastnbt::from_bytes(&fastnbt::to_bytes(saved).ok()?).ok()?;
        if !claim.valid() {
            return None;
        }
        archive.targets.insert(RemovedTarget {
            target,
            claim: claim.job,
            dimension: claim.dimension,
            yard: claim.yard,
        });
    }
    let ship = service_target(expected_payload, true)?;
    let [x, y, z] = position;
    if let Some(stack) = ship.banner_return {
        archive.add_drops(dimension, [x, y + 4., z], vec![stack]);
    }
    if drops {
        archive.add_drops(dimension, position, cargo::wreck_stacks(&data, ship.kind)?);
        let mut guns: crate::ammo::CannonData = match data.get(crate::CANNON_DATA) {
            Some(saved) => fastnbt::from_bytes(&fastnbt::to_bytes(saved).ok()?).ok()?,
            None => Default::default(),
        };
        if !guns.normalize(profile(ship.kind)?.cannons) {
            return None;
        }
        let cannon = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String("smallships:cannon".into())),
            ("count".into(), Value::Int(1)),
        ]))
        .ok()?;
        archive.add_drops(
            dimension,
            [x, y + 4., z],
            vec![cannon; usize::from(guns.installed)],
        );
    }
    // The host requires a changed archive even for an empty creative discard.
    archive.revision = archive.revision.wrapping_add(1);
    Some(archive)
}

fn discard_record(record: &[u8], expected_payload: &[u8]) -> Option<Compound> {
    use fastnbt::Value;
    let mut root: Compound = fastnbt::from_bytes(record).ok()?;
    let Value::Compound(data) = root.remove("data")? else {
        return None;
    };
    let Value::Compound(native) = data.get("moddedmc")? else {
        return None;
    };
    let Value::ByteArray(payload) = native.get("native_actor_data")? else {
        return None;
    };
    payload
        .iter()
        .map(|&byte| byte.cast_unsigned())
        .eq(expected_payload.iter().copied())
        .then_some(data)
}

/// Transfer the one-slot ground cannon inventory to the same durable drop
/// archive as ship wrecks, in the decision that removes the source actor.
pub(crate) fn discard_ground_cannon(
    world: World<'_>,
    actor: Entity<'_>,
    expected_payload: &[u8],
    drops: bool,
) -> Option<bool> {
    let api = API.get()?;
    let key = *REMOVALS_KEY.get()?;
    let dimension = world.dimension_id()?;
    let position = actor.view()?.position;
    let _archive_guard = UNCOMMITTED_REMOVALS.lock().unwrap();
    let before = api.saved_data.read(&world, key);
    Some(
        api.hull_discard
            .discard(world, actor, key, before.as_deref(), |record| {
                let archive = plan_ground_discard(
                    RemovalArchive::read(before.as_deref())?,
                    record,
                    expected_payload,
                    (dimension, position),
                    drops,
                )?;
                Some((archive.encode()?, Vec::new()))
            }),
    )
}

fn plan_ground_discard(
    mut archive: RemovalArchive,
    record: &[u8],
    expected_payload: &[u8],
    (dimension, position): (&str, [f64; 3]),
    drops: bool,
) -> Option<RemovalArchive> {
    let data = discard_record(record, expected_payload)?;
    if drops && let Some(slot) = data.get(crate::ground_cannon::INVENTORY) {
        let bytes = fastnbt::to_bytes(slot).ok()?;
        archive.add_drops(dimension, position, vec![bytes]);
    }
    archive.revision = archive.revision.wrapping_add(1);
    Some(archive)
}

pub(crate) fn archive_banner_return(
    world: World<'_>,
    actor: Entity<'_>,
    expected: &[u8],
    replacement: &[u8],
    stack: Vec<u8>,
) -> Option<bool> {
    let api = API.get()?;
    let key = *REMOVALS_KEY.get()?;
    let uuid = api.mobs.uuid(actor)?;
    let [x, y, z] = actor.view()?.position;
    let _archive_guard = UNCOMMITTED_REMOVALS.lock().unwrap();
    let before = api.saved_data.read(&world, key);
    let mut archive = RemovalArchive::read(before.as_deref())?;
    archive.add_drops(world.dimension_id()?, [x, y + 4., z], vec![stack]);
    Some(api.actor_archive.set_data(
        world,
        actor,
        uuid,
        PayloadEdit {
            expected,
            replacement,
        },
        ArchiveEdit {
            key,
            expected: before.as_deref(),
            replacement: &archive.encode()?,
        },
    ))
}

fn publish_pending_drops(world: World<'_>, dimension: &str) -> Option<()> {
    let api = API.get()?;
    let key = *REMOVALS_KEY.get()?;
    let _archive_guard = UNCOMMITTED_REMOVALS.lock().unwrap();
    let before = api.saved_data.read(&world, key)?;
    let mut archive = RemovalArchive::read(Some(&before))?;
    let index = archive.drops.iter().position(|entry| {
        entry.dimension == dimension
            && world
                .block_solid(crate::block_pos(entry.position))
                .is_some()
    })?;
    let origin = archive.drops[index].position;
    let batch = archive.take_drops(index);
    api.hull_drops
        .spawn(
            world,
            origin,
            &batch.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            ArchiveEdit {
                key,
                expected: Some(&before),
                replacement: &archive.encode()?,
            },
            None,
        )
        .then_some(())
}

// DockyardBlockEntity.java:570-574,743-747,807-851: a lost ship
// cannot receive the work or produce removal refunds. The timer still ends.
fn tick_removed_service(
    fields: Compound,
    mut pending: ServiceJob,
    dimension: &str,
    yard: Pos,
    records: Option<&mut HashSet<RemovedTarget>>,
) -> Option<(Vec<u8>, u32, bool)> {
    let target = RemovedTarget {
        target: pending.target,
        claim: pending.claim,
        dimension: dimension.into(),
        yard: [yard.x, yard.y, yard.z],
    };
    if pending.finished
        || !(pending.target_removed
            || records
                .as_ref()
                .is_some_and(|records| records.contains(&target)))
    {
        return None;
    }
    pending.target_removed = true;
    pending.remaining = pending.remaining.saturating_sub(1);
    pending.elapsed = pending.elapsed.wrapping_add(1);
    let replacement = service_image(fields, (pending.remaining > 0).then_some(&pending))?;
    let forget_removal =
        pending.remaining == 0 && records.is_some_and(|records| records.remove(&target));
    Some((replacement, pending.elapsed, forget_removal))
}

fn persist_removals(world: World<'_>, uncommitted: &mut HashSet<RemovedTarget>) -> Option<()> {
    if uncommitted.is_empty() {
        return Some(());
    }
    let data = API.get()?.saved_data;
    let key = *REMOVALS_KEY.get()?;
    let before = data.read(&world, key);
    let mut archive = RemovalArchive::read(before.as_deref())?;
    archive.targets.extend(uncommitted.iter().cloned());
    let replacement = archive.encode()?;
    if data.commit(&world, key, &replacement) != Some(true) {
        return None;
    }
    uncommitted.clear();
    Some(())
}

fn record_removal(
    uncommitted: &mut HashSet<RemovedTarget>,
    removed: RemovedTarget,
    persist: impl FnOnce(&mut HashSet<RemovedTarget>) -> Option<()>,
    mark_yard: impl FnOnce(&RemovedTarget) -> Option<()>,
) -> Option<()> {
    uncommitted.insert(removed.clone());
    if persist(uncommitted).is_none() {
        mark_yard(&removed)?;
        uncommitted.remove(&removed);
    }
    Some(())
}

// Record the host's permanent removal event independently of yard availability.
pub(crate) fn target_removed(world: World<'_>, ship: Entity<'_>, target: [u8; 16]) -> Option<()> {
    let bytes = ship.data(CLAIM_KEY)?;
    let claim: Reservation = fastnbt::from_bytes(&bytes).ok()?;
    if !claim.valid() {
        return None;
    }
    let mut uncommitted = UNCOMMITTED_REMOVALS.lock().unwrap();
    let recorded = record_removal(
        &mut uncommitted,
        RemovedTarget {
            target,
            claim: claim.job,
            dimension: claim.dimension,
            yard: claim.yard,
        },
        |uncommitted| persist_removals(world, uncommitted),
        |removed| {
            let yard = removed.yard_in(world.dimension_id()?)?;
            let snapshot = world.entity_snapshot(yard)?;
            if !is_yard(snapshot.state) {
                return None;
            }
            let (fields, _) = job(&snapshot)?;
            let replacement = mark_removed(fields, removed)?;
            // The removal callback can run inside a ship action. Guard the
            // exact cell without reacquiring the ship action lock.
            world
                .compare_entity(yard, &snapshot, &replacement)
                .then_some(())
        },
    );
    if recorded.is_none() {
        moddedmc_api::warn("Small Ships will retry saving a dockyard target removal");
    }
    Some(())
}

type Costs = Vec<(String, u32)>;
type ServiceQuote = (Costs, u32, Option<(String, u32)>);

fn merge_costs(total: &mut Costs, costs: Costs) -> Option<()> {
    for (item, count) in costs {
        if let Some((_, amount)) = total.iter_mut().find(|(name, _)| *name == item) {
            *amount = amount.checked_add(count)?;
        } else {
            total.push((item, count));
        }
    }
    Some(())
}

fn valid_operations(operations: &[Service]) -> bool {
    if operations.is_empty() || operations.len() > 26 {
        return false;
    }
    let mut targets = HashSet::new();
    operations.iter().all(|operation| {
        let key = match *operation {
            Service::Hull | Service::Sail | Service::RepairBoth => {
                return operations.len() == 1;
            }
            Service::Upgrade { index, .. } if index < UPGRADE_ITEMS.len() => (0, index),
            Service::Cannon { slot, .. } if slot < 10 => (1, usize::from(slot)),
            Service::Shield { slot, .. } if usize::from(slot) < crate::shields::CAPACITY => {
                (2, usize::from(slot))
            }
            Service::Banner { sail, .. } => (3, usize::from(sail)),
            Service::Dye => (4, 0),
            _ => return false,
        };
        targets.insert(key)
    })
}

fn service_from_code(code: i32) -> Option<Service> {
    Some(match code.checked_sub(SERVICE_ACTION)? {
        0 => Service::Hull,
        1 => Service::Sail,
        n @ 2..=7 => Service::Upgrade {
            index: ((n - 2) / 2) as usize,
            install: n % 2 == 1,
        },
        n @ 8..=27 => Service::Cannon {
            slot: ((n - 8) / 2) as u8,
            install: n % 2 == 1,
        },
        n @ 30..=49 => Service::Shield {
            slot: ((n - 30) / 2) as u8,
            install: n % 2 == 1,
        },
        n @ 50..=53 => Service::Banner {
            sail: n >= 52,
            install: n % 2 == 1,
        },
        54 => Service::Dye,
        55 => Service::RepairBoth,
        _ => return None,
    })
}

fn batch_operations(mask: u64) -> Option<Vec<Service>> {
    let mut operations = Vec::new();
    for bit in 0..64 {
        if mask & (1 << bit) == 0 {
            continue;
        }
        let operation = service_from_code(SERVICE_ACTION + bit)?;
        if matches!(
            operation,
            Service::Hull | Service::Sail | Service::RepairBoth
        ) {
            return None;
        }
        operations.push(operation);
    }
    (operations.is_empty() || valid_operations(&operations)).then_some(operations)
}

fn service_quote(
    ship: &crate::Ship,
    operation: Service,
    stock: &HashMap<String, u32>,
    creative: bool,
) -> Option<ServiceQuote> {
    let config = crate::config::get();
    match operation {
        Service::Hull | Service::Sail | Service::RepairBoth => {
            let hull = (!matches!(operation, Service::Sail))
                .then(|| hull_repair(ship.health, ship.saved_hull_max()))
                .flatten();
            let missing = ship.max_sail_hp() - ship.sail_hp();
            let sails = !matches!(operation, Service::Hull) && missing > 0.;
            if hull.is_none() && !sails {
                return None;
            }
            let ticks = hull.map_or(160, |(_, _, ticks)| ticks) + if sails { 80 } else { 0 };
            let costs = construction::repair_costs(
                ship.wood,
                hull.map(|(planks, nuggets, _)| (planks, nuggets)),
                if sails {
                    (missing / 5.).ceil() as u32
                } else {
                    0
                },
                stock,
                creative,
            )?;
            Some((costs, ticks, None))
        }
        Service::Upgrade { index, install } => {
            let item = *UPGRADE_ITEMS.get(index)?;
            if !config.ship_upgrade_enable || ship.upgrades[index] == install {
                return None;
            }
            let prices = upgrade_costs(ship.kind, config.ship_upgrade_cost_modifier)?;
            if install {
                Some((
                    vec![(item.into(), prices[index])],
                    upgrade_times(config.ship_upgrade_time_modifier)[index].max(20),
                    None,
                ))
            } else {
                let amount = upgrade_refunds(prices, config.ship_upgrade_refund_modifier)[index];
                Some((
                    Vec::new(),
                    upgrade_removal_times(config.ship_upgrade_time_modifier)[index],
                    (amount > 0).then(|| (item.into(), amount)),
                ))
            }
        }
        Service::Cannon { install, .. } => Some((
            if install {
                vec![("smallships:cannon".into(), 1)]
            } else {
                Vec::new()
            },
            200,
            (!install).then(|| ("smallships:cannon".into(), 1)),
        )),
        Service::Shield { .. } => Some((Vec::new(), 100, None)),
        Service::Banner { .. } | Service::Dye => Some((Vec::new(), 160, None)),
    }
}

fn apply_service(ship: &mut crate::Ship, operation: Service) -> Option<()> {
    match operation {
        Service::Hull | Service::Sail | Service::RepairBoth => {
            if !matches!(operation, Service::Sail) {
                ship.health = ship.saved_hull_max();
                ship.hull_damage = Some(0.);
            }
            if !matches!(operation, Service::Hull) {
                ship.sail_health = Some(ship.max_sail_hp());
            }
        }
        Service::Upgrade { index, install } => {
            *ship.upgrades.get_mut(index)? = install;
            ship.refresh_hull(&crate::config::get());
        }
        Service::Cannon { .. } | Service::Shield { .. } | Service::Banner { .. } | Service::Dye => {
        }
    }
    Some(())
}

// A batch accumulates one replacement per named actor datum. Each operation
// sees the prior operation's planned state, never a second live write.
#[derive(Default)]
struct ServiceState<'a> {
    guns_before: Option<&'a [u8]>,
    shields_before: Option<&'a [u8]>,
    guns: Option<crate::ammo::CannonData>,
    shields: Option<Vec<u8>>,
}

impl ServiceState<'_> {
    fn apply(
        &mut self,
        ship: &mut crate::Ship,
        operation: Service,
        fitted: Option<&[u8]>,
    ) -> Option<Option<Vec<u8>>> {
        let returned = match operation {
            Service::Cannon { slot, install } => {
                if self.guns.is_none() {
                    self.guns = Some(match self.guns_before {
                        Some(bytes) => fastnbt::from_bytes(bytes).ok()?,
                        None => crate::ammo::CannonData::default(),
                    });
                }
                let guns = self.guns.as_mut()?;
                let capacity = profile(ship.kind)?.cannons;
                if !(if install {
                    guns.install_at(capacity, slot)
                } else {
                    guns.remove_at(capacity, slot)
                }) {
                    return None;
                }
                None
            }
            Service::Shield { slot, install } => {
                if ship.kind != crate::shields::DRAKKAR {
                    return None;
                }
                let before = self.shields.as_deref().or(self.shields_before);
                let stack = if install {
                    Some(fastnbt::from_bytes(fitted?).ok()?)
                } else {
                    None
                };
                let (after, returned) = crate::shields::change_from(before, slot, stack)?;
                self.shields = Some(after);
                returned
            }
            Service::Banner { sail, install } => {
                let current = if sail {
                    &mut ship.sail_banner
                } else {
                    &mut ship.staff_banner
                };
                if current.is_some() == install {
                    return None;
                }
                let replacement = if install {
                    let stack = fitted?;
                    if !crate::banner::valid_bytes(stack) {
                        return None;
                    }
                    Some(stack.to_vec())
                } else {
                    None
                };
                std::mem::replace(current, replacement)
            }
            Service::Dye => {
                let &[color] = fitted? else {
                    return None;
                };
                if usize::from(color) >= crate::ship::SAIL_COLORS.len() {
                    return None;
                }
                ship.sail_color = color;
                None
            }
            Service::Upgrade { index, install } => {
                if *ship.upgrades.get(index)? == install {
                    return None;
                }
                None
            }
            _ => None,
        };
        apply_service(ship, operation)?;
        Some(returned)
    }
}

enum Rename<'a> {
    Held,
    Reset,
    Text(&'a str),
}

fn literal_ship_name(text: &str) -> Option<Option<String>> {
    if text.encode_utf16().count() > 21 || text.chars().any(char::is_control) {
        return None;
    }
    let text = text.trim();
    Some((!text.is_empty()).then(|| serde_json::json!({"text": text}).to_string()))
}

fn rename_at_yard(
    world: World<'_>,
    rider: Entity<'_>,
    yard: Pos,
    incarnation: u64,
    target: [u8; 16],
    rename: Rename<'_>,
) -> Option<()> {
    let api = API.get()?;
    let _guard = crate::SHIP_ACTION_LOCK.lock().unwrap();
    let snapshot = world.entity_snapshot(yard)?;
    let (fields, build) = job(&snapshot)?;
    if snapshot.incarnation != incarnation
        || !is_yard(snapshot.state)
        || build.is_some()
        || !rider.may_build()
    {
        return None;
    }
    let name = match rename {
        Rename::Reset => None,
        Rename::Text(text) => literal_ship_name(text)?,
        Rename::Held => {
            let slot = crate::supplies::Slot::read(rider, rider.player_selected_slot()?)?;
            let component: serde_json::Value =
                serde_json::from_str(&crate::name_tag::tag_name(&slot.stack)?).ok()?;
            let text = component
                .as_str()
                .or_else(|| component.get("text").and_then(serde_json::Value::as_str))?
                .trim();
            literal_ship_name(text)?
        }
    };
    let id = api.mobs.by_uuid(world, &target)?;
    api.entities.with_entity(world, id, |actor| {
        if api.mobs.uuid(actor) != Some(target) {
            return None;
        }
        let claim = active_reservation(world, actor).ok()?;
        if claim
            .as_ref()
            .is_some_and(|claim| !claim.belongs_to(world.dimension_id().unwrap_or_default(), yard))
            || (fields.contains_key(SERVICE_KEY)
                && !claim
                    .as_ref()
                    .is_some_and(|claim| yard_holds_claim(&fields, claim, target) == Ok(true)))
        {
            return None;
        }
        let before = api.actors.data(actor)?;
        let mut ship: crate::Ship = serde_json::from_slice(&before).ok()?;
        if !ship.valid() || ship.wreck.sunken() {
            return None;
        }
        let view = actor.view()?;
        hull_distance(ship.hull_parts(), view.position, view.yaw, center(yard))?;
        ship.custom_name = name;
        let after = serde_json::to_vec(&ship).ok()?;
        if !api.transactions.compare_with_block(
            world,
            actor,
            target,
            None,
            &[],
            Some(PayloadEdit {
                expected: &before,
                replacement: &after,
            }),
            &[],
            Some(BlockEntityEdit {
                position: yard,
                expected: &snapshot,
                replacement: &snapshot.nbt,
            }),
        ) {
            return None;
        }
        actor.set_custom_name(&crate::name_tag::published_name(&ship)?);
        Some(())
    })?
}

fn start_service(
    world: World<'_>,
    rider: Entity<'_>,
    yard: Pos,
    incarnation: u64,
    target: [u8; 16],
    operations: &[Service],
    sources: Option<FittingSlots>,
) -> Option<()> {
    if !valid_operations(operations) || sources.is_some_and(|s| !s.valid_for(operations)) {
        return None;
    }
    let api = API.get()?;
    let _guard = crate::SHIP_ACTION_LOCK.lock().unwrap();
    let snapshot = world.entity_snapshot(yard)?;
    let (fields, build) = job(&snapshot)?;
    if snapshot.incarnation != incarnation
        || !is_yard(snapshot.state)
        || build.is_some()
        || fields.contains_key(SERVICE_KEY)
        || !rider.may_build()
    {
        return None;
    }
    let mode = api.mobs.game_mode(rider)?;
    if !matches!(mode, 0..=2) {
        return None;
    }
    let creative = mode == 1;
    let id = api.mobs.by_uuid(world, &target)?;
    let dimension = world.dimension_id()?;
    api.entities.with_entity(world, id, |actor| {
        if api.mobs.uuid(actor) != Some(target) || working(world, actor) {
            return None;
        }
        let before = api.actors.data(actor)?;
        let mut ship = service_target(&before, false)?;
        let view = actor.view()?;
        hull_distance(ship.hull_parts(), view.position, view.yaw, center(yard))?;
        ship.refresh_hull(&crate::config::get());
        let stock = construction::snapshot(rider)?;
        let mut costs = Costs::new();
        let mut ticks = 0u32;
        let mut steps = Vec::with_capacity(operations.len());
        let guns_before = actor.data(crate::CANNON_DATA);
        let shields_before = actor.data(crate::shields::KEY);
        let mut state = ServiceState {
            guns_before: guns_before.as_deref(),
            shields_before: shields_before.as_deref(),
            ..ServiceState::default()
        };
        let mut shield_mounts = None;
        let mut inputs = FittingInputs::default();
        for &operation in operations {
            let (quoted, time, refund) = service_quote(&ship, operation, &stock, creative)?;
            merge_costs(&mut costs, quoted)?;
            ticks = ticks.checked_add(time)?;
            if let Service::Shield {
                slot,
                install: true,
            } = operation
            {
                // Assign only originally vacant anchors, in order; a
                // removal in this batch does not create a new install row.
                if shield_mounts.is_none() {
                    shield_mounts = Some(crate::shields::mask(actor)?);
                }
                let mask = shield_mounts.as_mut()?;
                if (0..crate::shields::CAPACITY as u8).find(|anchor| *mask & (1 << anchor) == 0)
                    != Some(slot)
                {
                    return None;
                }
                *mask |= 1 << slot;
            }
            let fitted = if operation.fitting_index().is_some() {
                let index = match sources {
                    Some(sources) => sources.get(operation)?,
                    None => rider.player_selected_slot()?,
                };
                Some(inputs.fit(index, operation, ship.sail_color, |index| {
                    crate::supplies::Slot::read(rider, index)
                })?)
            } else {
                None
            };
            let refund_stack = state.apply(&mut ship, operation, fitted.as_deref())?;
            steps.push(ServiceStep {
                operation,
                refund,
                refund_stack,
                fitted,
            });
        }
        if !ship.valid() {
            return None;
        }
        let debits = if creative {
            Vec::new()
        } else {
            let mut debits = crate::supplies::plan(rider, &costs)?;
            for (slot, count) in inputs.0 {
                // Fittings are shields, banners or dye; generic costs
                // are upgrades/cannons (repairs cannot be mixed with them).
                // Reject any overlap rather than emitting two edits per slot.
                if costs.iter().any(|(item, count)| {
                    *count > 0 && crate::supplies::id(&slot.stack) == Some(item.as_str())
                }) {
                    return None;
                }
                debits.push(slot.debit(count)?);
            }
            debits
        };
        let edits: Vec<_> = debits.iter().map(crate::supplies::Debit::edit).collect();
        let claim = Reservation {
            dimension: dimension.into(),
            yard: [yard.x, yard.y, yard.z],
            job: rand::random(),
            refreshed: world.game_time()?,
        };
        if !claim.valid() {
            return None;
        }
        let previous = actor.data(CLAIM_KEY);
        let claim_bytes = fastnbt::to_bytes(&claim).ok()?;
        let mut steps = steps.into_iter();
        let pending = ServiceJob {
            target,
            claim: claim.job,
            remaining: if creative { 0 } else { ticks.max(20) },
            elapsed: 0,
            step: steps.next()?,
            additional: steps.collect(),
            finished: false,
            target_removed: false,
        };
        let replacement = service_image(fields, Some(&pending))?;
        let mut data = vec![DataEdit {
            key: CLAIM_KEY,
            expected: previous.as_deref(),
            replacement: Some(&claim_bytes),
        }];
        // A paid plan is tied to the exact named data it examined. Guard
        // those preimages without publishing the planned fittings yet.
        if state.guns.is_some() {
            data.push(DataEdit {
                key: crate::CANNON_DATA,
                expected: guns_before.as_deref(),
                replacement: guns_before.as_deref(),
            });
        }
        if state.shields.is_some() {
            data.push(DataEdit {
                key: crate::shields::KEY,
                expected: shields_before.as_deref(),
                replacement: shields_before.as_deref(),
            });
        }
        if !api.transactions.compare_with_block(
            world,
            actor,
            target,
            (!edits.is_empty()).then_some(rider),
            &edits,
            Some(PayloadEdit {
                expected: &before,
                replacement: &before,
            }),
            &data,
            Some(BlockEntityEdit {
                position: yard,
                expected: &snapshot,
                replacement: &replacement,
            }),
        ) {
            return None;
        }
        YARDS
            .lock()
            .unwrap()
            .entry(dimension.into())
            .or_default()
            .insert(yard);
        Some(())
    })?
}

fn tick_service(world: World<'_>, yard: Pos) -> Option<()> {
    let api = API.get()?;
    let _guard = crate::SHIP_ACTION_LOCK.lock().unwrap();
    let snapshot = world.entity_snapshot(yard)?;
    if !is_yard(snapshot.state) {
        return None;
    }
    let (fields, _) = job(&snapshot)?;
    let mut pending = service_job(&fields)?;
    if !valid_operations(
        &pending
            .steps()
            .map(|step| step.operation)
            .collect::<Vec<_>>(),
    ) {
        return None;
    }
    if pending.finished {
        // The host durably replaces the exact yard record and queues the
        // matching item together. Rejection leaves the refund for a later tick.
        let (replacement, bytes) = plan_refund(fields, pending, |stack| {
            api.stacks.info(stack).map(|info| info.max_count)
        })?;
        return api
            .block_outputs
            .item(
                world,
                CellEdit {
                    position: yard,
                    state: snapshot.state,
                    incarnation: snapshot.incarnation,
                    expected: Some(&snapshot.nbt),
                    replacement_state: snapshot.state,
                    replacement: Some(&replacement),
                },
                None,
                &bytes,
            )
            .then_some(());
    }
    let id = api.mobs.by_uuid(world, &pending.target);
    if pending.target_removed || id.is_none() {
        let archive_guard = UNCOMMITTED_REMOVALS.lock().unwrap();
        let key = *REMOVALS_KEY.get()?;
        let before = api.saved_data.read(&world, key);
        let mut archive = RemovalArchive::read(before.as_deref());
        let (replacement, elapsed, forget_removal) = tick_removed_service(
            fields,
            pending,
            world.dimension_id()?,
            yard,
            archive.as_mut().map(|archive| &mut archive.targets),
        )?;
        let committed = if forget_removal {
            // Retire the last evidence only with the exact yard settlement.
            world.compare_entity_archive(
                yard,
                &snapshot,
                &replacement,
                ArchiveEdit {
                    key,
                    expected: before.as_deref(),
                    replacement: &archive?.encode()?,
                },
            )
        } else {
            world.compare_entity(yard, &snapshot, &replacement)
        };
        drop(archive_guard);
        if committed {
            work_ambience(world, yard, elapsed);
        }
        return Some(());
    }
    let id = id?;
    api.entities.with_entity(world, id, |actor| {
        if api.mobs.uuid(actor) != Some(pending.target) {
            return None;
        }
        let previous = actor.data(CLAIM_KEY)?;
        let mut claim: Reservation = fastnbt::from_bytes(&previous).ok()?;
        if !claim.valid()
            || claim.job != pending.claim
            || !claim.belongs_to(world.dimension_id()?, yard)
        {
            return None;
        }
        claim.refreshed = world.game_time()?;
        let claim_bytes = fastnbt::to_bytes(&claim).ok()?;
        let before = api.actors.data(actor)?;
        let mut ship = service_target(&before, true)?;
        if ship.removal.is_some() {
            return None;
        }
        let finishing = pending.remaining <= 1;
        pending.remaining = pending.remaining.saturating_sub(1);
        pending.elapsed = pending.elapsed.wrapping_add(1);
        let mut data = vec![DataEdit {
            key: CLAIM_KEY,
            expected: Some(&previous),
            replacement: (!finishing).then_some(claim_bytes.as_slice()),
        }];
        let guns_before = actor.data(crate::CANNON_DATA);
        let shields_before = actor.data(crate::shields::KEY);
        let mut state = ServiceState {
            guns_before: guns_before.as_deref(),
            shields_before: shields_before.as_deref(),
            ..ServiceState::default()
        };
        if finishing {
            for step in pending.steps() {
                let returned = state.apply(&mut ship, step.operation, step.fitted.as_deref())?;
                // NBT maps need semantic equality, not byte-order equality.
                if returned
                    .as_deref()
                    .map(fastnbt::from_bytes::<Compound>)
                    .transpose()
                    .ok()?
                    != step
                        .refund_stack
                        .as_deref()
                        .map(fastnbt::from_bytes::<Compound>)
                        .transpose()
                        .ok()?
                {
                    return None;
                }
            }
        }
        let guns_after = state
            .guns
            .as_ref()
            .map(fastnbt::to_bytes)
            .transpose()
            .ok()?;
        if let Some(bytes) = &guns_after {
            data.push(DataEdit {
                key: crate::CANNON_DATA,
                expected: guns_before.as_deref(),
                replacement: Some(bytes),
            });
        }
        if let Some(bytes) = &state.shields {
            data.push(DataEdit {
                key: crate::shields::KEY,
                expected: shields_before.as_deref(),
                replacement: Some(bytes),
            });
        }
        let after = if finishing {
            if !ship.valid() {
                return None;
            }
            pending.finished = true;
            Some(serde_json::to_vec(&ship).ok()?)
        } else {
            None
        };
        let replacement = service_image(
            fields,
            (!finishing || has_refund(&pending)).then_some(&pending),
        )?;
        if !api.transactions.compare_with_block(
            world,
            actor,
            pending.target,
            None,
            &[],
            after.as_deref().map(|replacement| PayloadEdit {
                expected: &before,
                replacement,
            }),
            &data,
            Some(BlockEntityEdit {
                position: yard,
                expected: &snapshot,
                replacement: &replacement,
            }),
        ) {
            return None;
        }
        work_ambience(world, yard, pending.elapsed);
        if finishing {
            if let Some(live) = LIVE.lock().unwrap().get_mut(&id) {
                live.health = ship.health.max(0.);
                live.wreck = ship.wreck;
            }
            api.effects.play_sound(
                world,
                center(yard),
                "minecraft:block.anvil.use",
                crate::SOUND_BLOCKS,
                1.,
                1.1,
            );
        }
        Some(())
    })?
}

fn has_refund(job: &ServiceJob) -> bool {
    job.steps().any(step_has_refund)
}

fn step_has_refund(step: &ServiceStep) -> bool {
    step.refund_stack.is_some() || step.refund.as_ref().is_some_and(|(_, amount)| *amount > 0)
}

// Plan a single publication from the persisted image. The caller commits
// this replacement and item together through the host's block-output journal.
fn plan_refund(
    fields: Compound,
    mut pending: ServiceJob,
    max_count: impl FnOnce(&[u8]) -> Option<u32>,
) -> Option<(Vec<u8>, Vec<u8>)> {
    if !pending.finished {
        return None;
    }
    let bytes = take_refund(&mut pending, max_count)?;
    let replacement = service_image(fields, has_refund(&pending).then_some(&pending))?;
    Some((replacement, bytes))
}

fn take_refund(
    job: &mut ServiceJob,
    max_count: impl FnOnce(&[u8]) -> Option<u32>,
) -> Option<Vec<u8>> {
    let step = std::iter::once(&mut job.step)
        .chain(&mut job.additional)
        .find(|step| step_has_refund(step))?;
    if let Some(stack) = step.refund_stack.take() {
        return Some(stack);
    }
    let (item, amount) = step.refund.as_mut()?;
    if *amount == 0 {
        return None;
    }
    let mut stack = Compound::from([
        ("id".into(), fastnbt::Value::String(item.clone())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    let count = (*amount).min(max_count(&fastnbt::to_bytes(&stack).ok()?)?);
    if count == 0 || count > i32::MAX as u32 {
        return None;
    }
    stack.insert("count".into(), fastnbt::Value::Int(count as i32));
    *amount -= count;
    fastnbt::to_bytes(&stack).ok()
}

fn start_build(
    world: World<'_>,
    rider: Entity<'_>,
    yard: Pos,
    incarnation: u64,
    wood: usize,
    hull: HullChoice,
) -> Option<()> {
    if !construction::buildable(&hull) {
        return None;
    }
    let api = API.get()?;
    let snapshot = world.entity_snapshot(yard)?;
    if snapshot.incarnation != incarnation || !is_yard(snapshot.state) || !rider.may_build() {
        return None;
    }
    let (fields, pending) = job(&snapshot)?;
    if pending.is_some() || fields.contains_key(SERVICE_KEY) {
        return None;
    }
    let mode = api.mobs.game_mode(rider)?;
    if !matches!(mode, 0..=2) {
        return None;
    }
    let creative = mode == 1;
    let stock = construction::snapshot(rider)?;
    let (costs, ticks) = construction::recipe(wood, &hull, &stock, creative)?;
    if !construction::selectable(wood, creative, &stock) {
        return None;
    }
    let debits = if creative {
        Vec::new()
    } else {
        crate::supplies::plan(rider, &costs)?
    };
    let ship = construction::ship_for_build(wood, &hull)?;
    let site = crate::water_site::find(world, yard, &ship, None)?;
    let pending = BuildJob {
        wood,
        kind: hull.kind,
        addon_id: hull.addon_id,
        geometry: ship.geometry,
        site: [site.x, site.y, site.z],
        remaining: if creative { 0 } else { ticks },
        elapsed: 0,
        uuid: rand::random::<u128>().to_be_bytes(),
    };
    let replacement = job_image(fields, Some(&pending))?;
    let committed = if debits.is_empty() {
        world.compare_entity(yard, &snapshot, &replacement)
    } else {
        let slots: Vec<_> = debits.iter().map(crate::supplies::Debit::edit).collect();
        player_transactions::require().ok()?.compare(
            world,
            rider,
            &slots,
            Some(BlockEntityEdit {
                position: yard,
                expected: &snapshot,
                replacement: &replacement,
            }),
        )
    };
    if committed {
        if let Some(dimension) = world.dimension_id() {
            YARDS
                .lock()
                .unwrap()
                .entry(dimension.into())
                .or_default()
                .insert(yard);
        }
        Some(())
    } else {
        None
    }
}

fn work_ambience(world: World<'_>, yard: Pos, elapsed: u32) {
    let Some(api) = API.get() else { return };
    if elapsed.is_multiple_of(30) {
        api.effects.play_sound(
            world,
            center(yard),
            "minecraft:block.wood.place",
            crate::SOUND_BLOCKS,
            1.,
            rand::random_range(0.8..1.2),
        );
    }
    if elapsed.is_multiple_of(10) {
        let [x, y, z] = center(yard);
        api.effects.particles(
            world,
            "minecraft:crit",
            [x, y + 0.6, z],
            [0.3, 0.2, 0.3],
            0.01,
            3,
        );
    }
}

fn tick_build(world: World<'_>, yard: Pos) -> Option<()> {
    let api = API.get()?;
    let snapshot = world.entity_snapshot(yard)?;
    if !is_yard(snapshot.state) {
        return None;
    }
    let (fields, pending) = job(&snapshot)?;
    let mut build = pending?;
    build.elapsed = build.elapsed.wrapping_add(1);
    if build.remaining > 1 {
        build.remaining -= 1;
        let replacement = job_image(fields, Some(&build))?;
        if world.compare_entity(yard, &snapshot, &replacement) {
            work_ambience(world, yard, build.elapsed);
        }
        return Some(());
    }
    let [x, y, z] = build.site;
    let previous =
        (x.abs_diff(yard.x) <= 24 && z.abs_diff(yard.z) <= 24 && y.abs_diff(yard.y) <= 4)
            .then_some(Pos { x, y, z });
    let mut ship = build.ship()?;
    let site = crate::water_site::find(world, yard, &ship, previous);
    let Some(site) = site else {
        // Keep the paid job; retry when the harbour is clear again.
        build.remaining = 100;
        let replacement = job_image(fields, Some(&build))?;
        if world.compare_entity(yard, &snapshot, &replacement) {
            work_ambience(world, yard, build.elapsed);
        }
        return Some(());
    };
    let yaw = (-f64::from(site.x - yard.x))
        .atan2(f64::from(site.z - yard.z))
        .to_degrees() as f32;
    ship.yaw = yaw;
    let width = ship.physical_carrier_width() as f32;
    let data = serde_json::to_vec(&ship).ok()?;
    let replacement = job_image(fields, None)?;
    let position = [
        f64::from(site.x) + 0.5,
        f64::from(site.y) + 1.,
        f64::from(site.z) + 0.5,
    ];
    // Journal the consumption of the paid block job with the actor publication.
    // A successful journal may publish asynchronously; never spawn separately.
    if api.actors.spawn_journaled(
        &world,
        *crate::KIND.get()?,
        &Spawn {
            uuid: build.uuid,
            position,
            width,
            height: crate::boat_physics::HEIGHT as f32,
            physics: false,
            data: &data,
        },
        SpawnSource::Block(BlockEntityEdit {
            position: yard,
            expected: &snapshot,
            replacement: &replacement,
        }),
    ) {
        work_ambience(world, yard, build.elapsed);
        api.effects.play_sound(
            world,
            position,
            "minecraft:entity.player.splash.high_speed",
            crate::SOUND_BLOCKS,
            3.,
            1.,
        );
    }
    Some(())
}

pub(crate) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    {
        let mut uncommitted = UNCOMMITTED_REMOVALS.lock().unwrap();
        let _ = persist_removals(world, &mut uncommitted);
    }
    if time.is_multiple_of(5) {
        let _ = publish_pending_drops(world, dimension);
    }
    let yards = {
        let mut all = YARDS.lock().unwrap();
        let sites = if let Some(existing) = all.get_mut(dimension) {
            existing
        } else if events.is_empty() {
            return;
        } else {
            all.entry(dimension.into()).or_default()
        };
        for event in events {
            if event.reason == moddedmc_api::content::UNLOADED || !is_yard(event.state) {
                sites.remove(&event.position);
            } else {
                sites.insert(event.position);
            }
        }
        if sites.is_empty() {
            return;
        }
        sites.iter().copied().collect::<Vec<_>>()
    };
    for yard in yards {
        tick_build(world, yard);
        tick_service(world, yard);
    }
}

/// A single actor-side record, scoped to a dockyard and a job, never a player.
/// Expiration permits checking the durable yard record, not stealing paid work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Reservation {
    dimension: String,
    yard: [i32; 3],
    job: [i32; 4],
    refreshed: i64,
}

impl Reservation {
    fn valid(&self) -> bool {
        !self.dimension.is_empty() && self.job != [0; 4] && self.refreshed >= 0
    }

    fn active(&self, now: i64) -> bool {
        // A clock rollback must not let another dockyard steal an active job.
        now.saturating_sub(self.refreshed) < LEASE_TICKS
    }

    fn belongs_to(&self, dimension: &str, yard: Pos) -> bool {
        self.dimension == dimension && self.yard == [yard.x, yard.y, yard.z]
    }
}

fn active_reservation(world: World<'_>, ship: Entity<'_>) -> Result<Option<Reservation>, ()> {
    let Some(bytes) = ship.data(CLAIM_KEY) else {
        return Ok(None);
    };
    let claim: Reservation = fastnbt::from_bytes(&bytes).map_err(|_| ())?;
    if !claim.valid() {
        return Err(());
    }
    let now = world.game_time().ok_or(())?;
    if claim.active(now) {
        return Ok(Some(claim));
    }
    // Unloading the yard stops its refresh ticks. Keep the ship reserved
    // until the original yard is loaded and proves that this job is gone.
    if world.dimension_id().ok_or(())? != claim.dimension {
        return Ok(Some(claim));
    }
    let [x, y, z] = claim.yard;
    let yard = Pos { x, y, z };
    let mut states = [moddedmc_api::content::UNLOADED_STATE];
    if !world.read(&[yard], &mut states) || states[0] == moddedmc_api::content::UNLOADED_STATE {
        return Ok(Some(claim));
    }
    if !is_yard(states[0]) {
        return Ok(None);
    }
    let snapshot = world.entity_snapshot(yard).ok_or(())?;
    if snapshot.state != states[0] {
        return Err(());
    }
    let (fields, _) = job(&snapshot).ok_or(())?;
    let target = API.get().ok_or(())?.mobs.uuid(ship).ok_or(())?;
    Ok(yard_holds_claim(&fields, &claim, target)?.then_some(claim))
}

fn yard_holds_claim(fields: &Compound, claim: &Reservation, target: [u8; 16]) -> Result<bool, ()> {
    if !fields.contains_key(SERVICE_KEY) {
        return Ok(false);
    }
    let pending = service_job(fields).ok_or(())?;
    Ok(!pending.finished
        && !pending.target_removed
        && pending.claim == claim.job
        && pending.target == target)
}

/// Fail closed if a reservation exists but cannot be decoded or timed.
pub fn working(world: World<'_>, ship: Entity<'_>) -> bool {
    !matches!(active_reservation(world, ship), Ok(None))
}

pub(crate) fn has_active_service(world: World<'_>, ship: Entity<'_>) -> bool {
    matches!(active_reservation(world, ship), Ok(Some(_)))
}

pub fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let data = API
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .saved_data;
    let _ = REMOVALS_KEY.set(data.register(reg, "dockyard_target_removals")?);
    let properties = FACING.map(|face| format!("facing={face}"));
    let physical = FACING.map(|face| format!("minecraft:barrel[facing={face},open=false]"));
    let states: Vec<_> = (0..4)
        .map(|i| State {
            properties: &properties[i],
            physical: &physical[i],
            model: "minecraft:block/barrel",
            rotating_model: "",
            x: 90,
            y: i as i16 * 90,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Dockyard",
            entity: ID,
            item_model: "minecraft:block/barrel",
            states: &states,
        },
        Some(placed),
    )?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:barrel",
            hardness: Some(3.5),
            map_color: None,
        },
    )
}

fn placed(ctx: Placement<'_>) -> Option<u32> {
    let facing = FACING[((ctx.yaw / 90. + 0.5).floor() as i32 & 3) as usize];
    API.get()?.content.state(&format!("{ID}[facing={facing}]"))
}

// Square hull part footprints, expressed as (fore, vertical, lateral, width,
// height). Release hull dimensions exclude mast definitions.
pub(crate) fn hull_parts(kind: usize) -> &'static [[f64; 5]] {
    match kind {
        0 => &[
            [-2.1, 0., 0., 2.8, 1.6],
            [-3.4, 0., 0., 2.35, 2.7],
            [0., 0., 0., 2.3, 1.6],
            [1.5, 0., 0., 2.3, 1.6],
            [3., 1., 0., 0.75, 1.5],
        ],
        1 => &[
            [0., -0.4, 0., 3.25, 2.1],
            [-2.5, -0.4, 0., 3.2, 2.1],
            [2.5, -0.4, 0., 3., 2.1],
        ],
        2 => &[
            [-2.65, 0., 0., 2.8, 1.6],
            [2.65, 0., 0., 2.5, 1.6],
            [0., 0., 0., 3., 1.6],
            [4.35, 0.75, 0., 1.25, 1.],
        ],
        3 => &[
            [-4., 1., 0., 2., 0.6],
            [-2.5, 0., 0., 2.5, 1.6],
            [2.5, 0., 0., 2.5, 1.6],
            [0., 0., 0., 3.5, 1.6],
            [3.5, 0., 0., 2., 1.6],
        ],
        4 => &[
            [-2.3, 0., 0., 2.8, 1.6],
            [2.65, 0., 0., 2.5, 1.6],
            [0., 0., 0., 3., 1.6],
            [3.8, 0., 0., 2.5, 1.6],
            [4.75, 1.5, 0., 0.75, 3.],
            [-3.5, 1.5, 0., 0.75, 3.],
        ],
        5 => &[
            [-4., 0., 0., 2., 1.25],
            [-4., 0.85, 0., 2., 1.25],
            [-2.5, 0., 0., 2.5, 1.25],
            [-3., 0.85, 0., 2.5, 1.25],
            [2.5, 0., 0., 2.5, 1.25],
            [3.5, 0., 0., 2., 1.25],
            [4.5, 1., 0., 0.75, 1.6],
        ],
        6 => &[
            [1.75, -1.5, 0., 5., 4.],
            [-1.75, -1.5, 0., 5., 4.],
            [0., -1.5, 0., 5., 4.],
            [-4.5, -1.5, 1., 2.5, 4.5],
            [-4.5, -1.5, -1., 2.5, 4.5],
            [4.8, -1.5, 1., 2.5, 4.5],
            [4.8, -1.5, -1., 2.5, 4.5],
            [6.5, 0., 0., 1., 3.],
        ],
        _ => &[],
    }
}

fn hull_distance(parts: &[[f64; 5]], ship: [f64; 3], yaw: f32, center: [f64; 3]) -> Option<f64> {
    if !yaw.is_finite() || !ship.iter().chain(&center).all(|v| v.is_finite()) {
        return None;
    }
    let angle = f64::from(yaw).to_radians();
    let (sin, cos) = angle.sin_cos();
    parts
        .iter()
        .filter_map(|&[fore, vertical, lateral, width, height]| {
            let p = [
                ship[0] - fore * sin - lateral * cos,
                ship[1] + vertical,
                ship[2] + fore * cos - lateral * sin,
            ];
            let half = width / 2.;
            let min = [p[0] - half, p[1], p[2] - half];
            let max = [p[0] + half, p[1] + height, p[2] + half];
            // The dockyard searches a block AABB inflated by 16; the hull carrier
            // is smaller than the release's multipart ship, so test its parts.
            if (0..3)
                .any(|i| min[i] >= center[i] + RANGE + 0.5 || max[i] <= center[i] - RANGE - 0.5)
            {
                return None;
            }
            Some(
                (0..3)
                    .map(|i| (min[i] - center[i]).max(center[i] - max[i]).max(0.).powi(2))
                    .sum::<f64>(),
            )
        })
        .min_by(f64::total_cmp)
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ]
}

#[derive(Debug)]
struct Candidate {
    distance: f64,
    uuid: [u8; 16],
    kind: usize,
    wood: usize,
    health: f32,
    max_health: f32,
    upgrades: [bool; 3],
    mounts: u16,
    capacity: u8,
    shields: u16,
    staff_banner: bool,
    sail_banner: bool,
    sail_color: u8,
    working: bool,
    name: String,
}

#[derive(Default)]
struct Discovery {
    ships: Vec<Candidate>,
    // A visible same-yard claim locks work navigation even if its hull
    // cannot be quoted (e.g. malformed mount data or drift out of range).
    working: bool,
}

impl Discovery {
    fn selection(&self, previous: Option<[u8; 16]>, direction: i32) -> Option<usize> {
        if self.working {
            self.ships.iter().position(|ship| ship.working)
        } else {
            selected(&self.ships, previous, direction)
        }
    }
}

fn candidates(world: World<'_>, yard: Pos, except: i32) -> Discovery {
    let Some(api) = API.get() else {
        return Discovery::default();
    };
    let Some(dimension) = world.dimension_id() else {
        return Discovery::default();
    };
    let center = center(yard);
    // Expand the query to cover a hull whose stern/bow is in range but whose
    // stock interaction carrier is not. Check exact actor UUID in this world.
    let candidates = api.entities.entities_matching(
        world,
        center.map(|v| v - 25.),
        center.map(|v| v + 25.),
        except,
        moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
    );
    let mut working = false;
    let mut ships: Vec<_> = candidates
        .into_iter()
        .filter_map(|id| {
            let (kind, uuid, wood, health) = LIVE
                .lock()
                .unwrap()
                .get(&id)
                .filter(|l| !l.wreck.sunken())
                .map(|l| (l.kind, l.uuid, l.wood, l.health))?;
            api.entities
                .with_entity(world, id, |ship| {
                    if api.mobs.uuid(ship) != Some(uuid) {
                        return None;
                    }
                    let claim = active_reservation(world, ship).ok()?;
                    if claim
                        .as_ref()
                        .is_some_and(|claim| !claim.belongs_to(dimension, yard))
                    {
                        return None;
                    }
                    working |= claim.is_some();
                    let view = ship.view()?;
                    let saved: crate::Ship =
                        serde_json::from_slice(&api.actors.data(ship)?).ok()?;
                    if !saved.valid() {
                        return None;
                    }
                    let distance =
                        hull_distance(saved.hull_parts(), view.position, view.yaw, center)?;
                    let capacity = profile(kind)?.cannons;
                    let mut guns = cannons(ship)?;
                    if !guns.normalize(capacity) {
                        return None;
                    }
                    let mounts = guns.guns.iter().fold(0u16, |mask, gun| {
                        mask | (1u16 << gun.slot.expect("normalized mount"))
                    });
                    Some(Candidate {
                        distance,
                        uuid,
                        kind,
                        wood,
                        health,
                        max_health: saved.saved_hull_max(),
                        upgrades: saved.upgrades,
                        mounts,
                        capacity,
                        shields: crate::shields::mask(ship)?,
                        staff_banner: saved.staff_banner.is_some(),
                        sail_banner: saved.sail_banner.is_some(),
                        sail_color: saved.sail_color,
                        working: claim.is_some(),
                        name: crate::name_tag::published_name(&saved)
                            .and_then(|name| serde_json::from_str::<serde_json::Value>(&name).ok())
                            .and_then(|value| {
                                value
                                    .as_str()
                                    .or_else(|| value.get("text")?.as_str())
                                    .map(str::to_owned)
                            })
                            .unwrap_or_else(|| TYPES[kind].into()),
                    })
                })
                .flatten()
        })
        .collect();
    ships.sort_by(|a, b| {
        a.distance
            .total_cmp(&b.distance)
            .then_with(|| a.uuid.cmp(&b.uuid))
    });
    Discovery { ships, working }
}

// Source cycleShip: search afresh, wrap, fall back to nearest if selection
// vanished, and never cycle away from the yard's active job.
fn selected(ships: &[Candidate], previous: Option<[u8; 16]>, direction: i32) -> Option<usize> {
    if ships.is_empty() {
        return None;
    }
    if let Some(index) = ships.iter().position(|s| s.working) {
        return Some(index);
    }
    let index = previous.and_then(|uuid| ships.iter().position(|s| s.uuid == uuid));
    Some(index.map_or(0, |i| {
        (i as i32 + direction).rem_euclid(ships.len() as i32) as usize
    }))
}

// Released default per-hull material prices: iron, cotton, copper.
// Ship.java:1752-1757 scales positive costs, rounds, and floors them at one.
fn upgrade_costs(kind: usize, modifier: f64) -> Option<[u32; 3]> {
    [
        [4, 1, 4],
        [12, 4, 8],
        [5, 1, 4],
        [3, 2, 3],
        [5, 1, 5],
        [5, 2, 4],
        [16, 8, 12],
    ]
    .get(kind)
    .copied()
    .map(|costs| costs.map(|base| ((f64::from(base) * (modifier / 100.)).round() as u32).max(1)))
}

// ShipUpgrade.java:23,35,47,106-118: installation times in ticks, rounded
// after applying the configured percentage. Zero-time installation is valid.
fn upgrade_times(modifier: f64) -> [u32; 3] {
    [900, 600, 600].map(|ticks| (f64::from(ticks) * (modifier / 100.)).round() as u32)
}

// ShipUpgrade.java:115-118,148-151: removal scales one third of the
// base installation time, with a minimum of 20 ticks.
fn upgrade_removal_times(modifier: f64) -> [u32; 3] {
    [300, 200, 200].map(|ticks| ((f64::from(ticks) * (modifier / 100.)).round() as u32).max(20))
}

// ShipUpgrade.java:110-113,130-145: floor the configured material cost
// multiplied by the single-precision refund fraction; zero is valid.
fn upgrade_refunds(costs: [u32; 3], modifier: f64) -> [u32; 3] {
    let fraction = (modifier / 100.) as f32;
    costs.map(|cost| (cost as f32 * fraction).floor() as u32)
}

fn hull_repair(health: f32, max: f32) -> Option<(u32, u32, u32)> {
    if !health.is_finite() || !max.is_finite() || max <= 0. || health >= max {
        return None;
    }
    let missing = (max - health).min(max);
    let units = (missing / 10.).ceil() as u32;
    let fraction = missing / max;
    Some((units * 4, units, ((8. + 16. * fraction) * 20.) as u32))
}

fn summary(ship: &Candidate) -> String {
    format!(
        "Dockyard: {} ({}/{} cannons).",
        TYPES[ship.kind],
        ship.mounts.count_ones(),
        ship.capacity
    )
}

fn preview(ship: &Candidate) -> String {
    let mut body = summary(ship);
    if ship.working {
        body.push_str("\nService reservation active; selection locked.");
    }
    if ship.capacity > 0 {
        let slots = (0..ship.capacity)
            .map(|slot| {
                format!(
                    "{} {}",
                    slot + 1,
                    if ship.mounts & (1u16 << slot) != 0 {
                        "mounted"
                    } else {
                        "empty"
                    }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        body.push_str(&format!(
            "\nCarriages: {slots}. Each mount costs 1 cannon, removal returns 1; 10s per job."
        ));
    } else {
        body.push_str("\nNo cannon carriages.");
    }
    if let Some([iron, cotton, copper]) =
        upgrade_costs(ship.kind, crate::config::get().ship_upgrade_cost_modifier)
    {
        let modifier = crate::config::get().ship_upgrade_time_modifier;
        let [iron_ticks, cotton_ticks, copper_ticks] = upgrade_times(modifier);
        let [iron_remove, cotton_remove, copper_remove] = upgrade_removal_times(modifier);
        let [iron_refund, cotton_refund, copper_refund] = upgrade_refunds(
            [iron, cotton, copper],
            crate::config::get().ship_upgrade_refund_modifier,
        );
        body.push_str(&format!("\nUpgrade quotes (not affordability; default effects): iron scantlings x{iron} ({iron_ticks} ticks, +100% hull HP), cotton sails x{cotton} ({cotton_ticks} ticks, +10% speed), copper plating x{copper} ({copper_ticks} ticks, +20% turning). Removal times if installed: iron {iron_remove}, cotton {cotton_remove}, copper {copper_remove} ticks. Material refunds if removed: iron x{iron_refund}, cotton x{cotton_refund}, copper x{copper_refund}."));
    }
    if profile(ship.kind).is_some() {
        body.push_str(&format!("\nHull HP: {}/{}.", ship.health, ship.max_health));
        if let Some((planks, nuggets, ticks)) = hull_repair(ship.health, ship.max_health) {
            body.push_str(&format!(
                " Repair quote: {planks} {} planks, {nuggets} iron nuggets, {ticks} ticks.",
                WOODS[ship.wood]
            ));
        } else {
            body.push_str(" No hull repair needed.");
        }
    }
    body.push_str("\nRepair and upgrade jobs debit materials before timed work.");
    body
}

fn is_yard(state: u32) -> bool {
    API.get().is_some_and(|api| {
        FACING
            .iter()
            .any(|face| api.content.state(&format!("{ID}[facing={face}]")) == Some(state))
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn quote_action(yard: Pos, incarnation: u64, dimension: &str, selection: usize) -> String {
    construction_action(yard, incarnation, dimension, selection + 2)
}

fn construction_action(
    yard: Pos,
    incarnation: u64,
    dimension: &str,
    action: impl std::fmt::Display,
) -> String {
    format!(
        "smallships:dockyard/{}/{}/{}/{incarnation}/{}/{}/{}",
        yard.x,
        yard.y,
        yard.z,
        hex(dimension.as_bytes()),
        hex(&[0; 16]),
        action
    )
}

fn construction_preview(
    player: &Player<'_>,
    world: World<'_>,
    rider: Entity<'_>,
    yard: Pos,
    incarnation: u64,
    wood: usize,
) {
    let Some(api) = API.get() else { return };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Some(mode) = api.mobs.game_mode(rider) else {
        player.action_bar("Construction preview unavailable; game mode unknown.");
        return;
    };
    let Some(stock) = construction::snapshot(rider) else {
        player.action_bar("Construction preview unavailable; inventory unreadable.");
        return;
    };
    let creative = mode == 1;
    // Like the release picker, revert a Nether wood that is no longer carried.
    let wood = if construction::selectable(wood, creative, &stock) {
        wood
    } else {
        0
    };
    let Some((body, kinds)) = construction::quote(wood, creative, &stock) else {
        return;
    };
    let mut buttons = vec![MenuButton {
        label: "Close".into(),
        tooltip: String::new(),
        action: "smallships:dockyard/close".into(),
    }];
    for (index, name) in WOODS.iter().enumerate() {
        if index != wood && construction::selectable(index, creative, &stock) {
            buttons.push(MenuButton {
                label: format!("{name} quotes"),
                tooltip: String::new(),
                action: quote_action(yard, incarnation, dimension, index),
            });
        }
    }
    for hull in kinds {
        let kind = hull.kind;
        let name = hull.name();
        let action = if let Some(id) = &hull.addon_id {
            construction_action(
                yard,
                incarnation,
                dimension,
                format!("a{wood}.{}", hex(id.as_bytes())),
            )
        } else {
            quote_action(
                yard,
                incarnation,
                dimension,
                (BUILD_ACTION - 2) as usize + wood * TYPES.len() + kind,
            )
        };
        buttons.push(MenuButton {
            label: format!("Build {name}"),
            tooltip: "Pay the quoted materials and start a timed construction job.".into(),
            action,
        });
        buttons.push(MenuButton {
            label: format!("{name} water site"),
            tooltip: "Inspect loaded water, overhead air and observed vessels.".into(),
            action: if let Some(id) = &hull.addon_id {
                construction_action(
                    yard,
                    incarnation,
                    dimension,
                    format!("v{wood}.{}", hex(id.as_bytes())),
                )
            } else {
                quote_action(yard, incarnation, dimension, WOODS.len() + kind)
            },
        });
    }
    player.show_menu(&Menu {
        title: "Construction preview".into(),
        body,
        buttons,
    });
}

// All navigation is read-only. Bind the clicked yard incarnation and dimension
// into the action, not a global selection that another viewer could overwrite.
fn show(
    player: &Player<'_>,
    world: World<'_>,
    yard: Pos,
    incarnation: u64,
    discovery: &Discovery,
    index: Option<usize>,
) {
    let ships = &discovery.ships;
    let mut buttons = vec![MenuButton {
        label: "Close".into(),
        tooltip: String::new(),
        action: "smallships:dockyard/close".into(),
    }];
    let body = if let Some(i) = index {
        let ship = &ships[i];
        if let Some(dimension) = world.dimension_id() {
            buttons.push(MenuButton {
                label: "Rename ship".into(),
                tooltip: "Edit the ship name without paying.".into(),
                action: format!(
                    "smallships:dockyard/{}/{}/{}/{incarnation}/{}/{}/rename",
                    yard.x,
                    yard.y,
                    yard.z,
                    hex(dimension.as_bytes()),
                    hex(&ship.uuid)
                ),
            });
        }
        if !discovery.working {
            let Some(dimension) = world.dimension_id() else {
                return;
            };
            for (label, direction) in [("Previous ship", -1), ("Next ship", 1), ("Ammo preview", 0)]
            {
                buttons.push(MenuButton {
                    label: label.into(),
                    tooltip: String::new(),
                    action: format!(
                        "smallships:dockyard/{}/{}/{}/{incarnation}/{}/{}/{direction}",
                        yard.x,
                        yard.y,
                        yard.z,
                        hex(dimension.as_bytes()),
                        hex(&ship.uuid)
                    ),
                });
            }
            if !yard_busy(world, yard) {
                buttons.push(MenuButton {
                    label: "Plan several modifications".into(),
                    tooltip: "Choose modifications and pay for one combined job.".into(),
                    action: format!(
                        "smallships:dockyard/{}/{}/{}/{incarnation}/{}/{}/b0",
                        yard.x,
                        yard.y,
                        yard.z,
                        hex(dimension.as_bytes()),
                        hex(&ship.uuid)
                    ),
                });
                let mut actions = vec![
                    ("Repair hull".to_string(), SERVICE_ACTION),
                    ("Repair sails".to_string(), SERVICE_ACTION + 1),
                    ("Repair hull and sails".to_string(), SERVICE_ACTION + 55),
                ];
                if crate::config::get().ship_upgrade_enable {
                    for (index, item) in UPGRADE_ITEMS.iter().enumerate() {
                        let install = !ship.upgrades[index];
                        actions.push((
                            format!(
                                "{} {}",
                                if install { "Install" } else { "Remove" },
                                item.trim_start_matches("smallships:")
                            ),
                            SERVICE_ACTION + 2 + index as i32 * 2 + i32::from(install),
                        ));
                    }
                }
                if ship.kind == crate::shields::DRAKKAR {
                    if let Some(slot) =
                        (0..crate::shields::CAPACITY).find(|slot| ship.shields & (1 << slot) == 0)
                    {
                        actions.push(("Mount held shield".into(), 230 + slot as i32 * 2 + 1));
                    }
                    for slot in 0..crate::shields::CAPACITY {
                        if ship.shields & (1 << slot) != 0 {
                            actions.push((
                                format!("Remove shield {}", slot + 1),
                                230 + slot as i32 * 2,
                            ));
                        }
                    }
                }
                for (label, sail, occupied) in [
                    ("staff banner", false, ship.staff_banner),
                    ("sail banner", true, ship.sail_banner),
                ] {
                    actions.push((
                        format!("{} {label}", if occupied { "Remove" } else { "Mount held" }),
                        250 + i32::from(sail) * 2 + i32::from(!occupied),
                    ));
                }
                actions.push(("Apply held sail dye".into(), 254));
                for (label, direction) in actions {
                    buttons.push(MenuButton {
                        label,
                        tooltip: "Start paid dockyard work.".into(),
                        action: format!(
                            "smallships:dockyard/{}/{}/{}/{incarnation}/{}/{}/{direction}",
                            yard.x,
                            yard.y,
                            yard.z,
                            hex(dimension.as_bytes()),
                            hex(&ship.uuid)
                        ),
                    });
                }
                for slot in 0..ship.capacity {
                    let install = ship.mounts & (1 << slot) == 0;
                    let direction = SERVICE_ACTION + 8 + i32::from(slot) * 2 + i32::from(install);
                    buttons.push(MenuButton {
                        label: format!(
                            "{} cannon {}",
                            if install { "Mount" } else { "Remove" },
                            slot + 1
                        ),
                        tooltip: "One cannon; 200 ticks.".into(),
                        action: format!(
                            "smallships:dockyard/{}/{}/{}/{incarnation}/{}/{}/{direction}",
                            yard.x,
                            yard.y,
                            yard.z,
                            hex(dimension.as_bytes()),
                            hex(&ship.uuid)
                        ),
                    });
                }
                for (label, direction) in [
                    ("Use held name tag as ship name", 228),
                    ("Reset ship name", 229),
                ] {
                    buttons.push(MenuButton {
                        label: label.into(),
                        tooltip: "Rename without consuming the tag.".into(),
                        action: format!(
                            "smallships:dockyard/{}/{}/{}/{incarnation}/{}/{}/{direction}",
                            yard.x,
                            yard.y,
                            yard.z,
                            hex(dimension.as_bytes()),
                            hex(&ship.uuid)
                        ),
                    });
                }
            }
        }
        format!("{}\nShip {} of {}", preview(ship), i + 1, ships.len())
    } else if discovery.working {
        "Dockyard: service reservation active; ship preview unavailable.".into()
    } else {
        "Dockyard: no serviceable ship in range.".into()
    };
    if !discovery.working
        && !yard_busy(world, yard)
        && let Some(dimension) = world.dimension_id()
    {
        buttons.push(MenuButton {
            label: "Construction quotes".into(),
            tooltip: String::new(),
            action: quote_action(yard, incarnation, dimension, 0),
        });
    }
    player.show_menu(&Menu {
        title: "Dockyard".into(),
        body,
        buttons,
    });
}

fn show_rename(player: &Player<'_>, prefix: &str, current: &str) {
    let reset = format!("{prefix}/229");
    let save = format!("{prefix}/rename");
    player.show_menu(&Menu {
        title: "Rename ship".into(),
        body: format!("Current name: {current}. Type a name in the companion, or use a named tag."),
        buttons: vec![
            MenuButton {
                label: "Use held name tag".into(),
                tooltip: String::new(),
                action: format!("{prefix}/228"),
            },
            MenuButton {
                label: "Reset ship name".into(),
                tooltip: String::new(),
                action: reset.clone(),
            },
            MenuButton {
                label: "Close".into(),
                tooltip: String::new(),
                action: "smallships:dockyard/close".into(),
            },
            MenuButton {
                label: String::new(),
                action: "moddedmc:pack_screen".into(),
                tooltip: serde_json::json!({
                    "id": "smallships:rename_ship",
                    "state": {
                        "title": "Rename ship",
                        "current": current,
                        "keyboard_rows": true,
                        "hint": "Enter a name (up to 21 characters)",
                        "rows": [
                            {"label":"Save name", "action": reset, "typed": save, "free_text": true, "close":true},
                            {"label":"Reset ship name", "action": reset, "close":true},
                            {"label":"Use held name tag", "action": format!("{prefix}/228"), "close":true}
                        ]
                    },
                    "actions": {(reset):false, (save.clone()):true, (format!("{prefix}/228")):false},
                    "free_text_actions": [save]
                }).to_string(),
            },
        ],
    });
}

fn modification_rows(ship: &Candidate) -> Vec<(String, i32)> {
    let mut rows = Vec::new();
    if crate::config::get().ship_upgrade_enable {
        for (index, item) in UPGRADE_ITEMS.iter().enumerate() {
            let install = !ship.upgrades[index];
            rows.push((
                format!(
                    "{} {}",
                    if install { "Install" } else { "Remove" },
                    item.trim_start_matches("smallships:")
                ),
                202 + index as i32 * 2 + i32::from(install),
            ));
        }
    }
    for slot in 0..ship.capacity {
        let install = ship.mounts & (1 << slot) == 0;
        rows.push((
            format!(
                "{} cannon {}",
                if install { "Mount" } else { "Remove" },
                slot + 1
            ),
            208 + i32::from(slot) * 2 + i32::from(install),
        ));
    }
    if ship.kind == crate::shields::DRAKKAR {
        for slot in 0..crate::shields::CAPACITY {
            let install = ship.shields & (1 << slot) == 0;
            rows.push((
                format!(
                    "{} shield {}",
                    if install { "Mount" } else { "Remove" },
                    slot + 1
                ),
                230 + slot as i32 * 2 + i32::from(install),
            ));
        }
    }
    for (label, sail, occupied) in [
        ("staff banner", false, ship.staff_banner),
        ("sail banner", true, ship.sail_banner),
    ] {
        rows.push((
            format!("{} {label}", if occupied { "Remove" } else { "Mount" }),
            250 + i32::from(sail) * 2 + i32::from(!occupied),
        ));
    }
    rows.push(("Apply sail dye".into(), 254));
    rows
}

fn show_batch(
    player: &Player<'_>,
    prefix: &str,
    rows: &[(String, i32)],
    mask: u64,
    sources: FittingSlots,
) {
    let mut buttons = vec![MenuButton {
        label: "Close".into(),
        tooltip: String::new(),
        action: "smallships:dockyard/close".into(),
    }];
    for (label, code) in rows {
        let bit = 1u64 << (code - SERVICE_ACTION);
        let Some(operation) = service_from_code(*code) else {
            continue;
        };
        let selected = mask & bit != 0;
        let mut next = sources;
        let action = if operation.fitting_index().is_some() && !selected {
            format!("{prefix}/p{mask:x}.{:x}.{code}", sources.0)
        } else {
            if operation.fitting_index().is_some() {
                let _ = next.set(operation, None);
            }
            format!("{prefix}/b{:x}.{:x}", mask ^ bit, next.0)
        };
        let source = sources
            .get(operation)
            .map_or_else(String::new, |slot| format!(" (slot {slot})"));
        buttons.push(MenuButton {
            label: format!("{} {label}{source}", if selected { "[x]" } else { "[ ]" }),
            tooltip: "Toggle this modification without paying yet.".into(),
            action,
        });
    }
    if mask != 0 {
        buttons.push(MenuButton {
            label: "Start selected modifications".into(),
            tooltip: "Validate all rows and pay once; no partial jobs.".into(),
            action: format!("{prefix}/s{mask:x}.{:x}", sources.0),
        });
    }
    player.show_menu(&Menu {
        title: "Dockyard modification batch".into(),
        body: format!("{} selected. Shield mounts must fill vacant anchors in order. Choose an inventory slot for each fitting; all costs are checked together.", mask.count_ones()),
        buttons,
    });
}

fn show_fitting_picker(
    player: &Player<'_>,
    rider: Entity<'_>,
    prefix: &str,
    ship: &Candidate,
    mask: u64,
    sources: FittingSlots,
    code: i32,
) {
    let Some(operation) = service_from_code(code) else {
        return;
    };
    let Some(operations) = batch_operations(mask) else {
        return;
    };
    let bit = 1u64 << (code - SERVICE_ACTION);
    let mut buttons = vec![MenuButton {
        label: "Back to modifications".into(),
        tooltip: String::new(),
        action: format!("{prefix}/b{mask:x}.{:x}", sources.0),
    }];
    for index in 0..36 {
        let Some(slot) = crate::supplies::Slot::read(rider, index) else {
            continue;
        };
        let reserved = operations
            .iter()
            .filter(|&&operation| sources.get(operation) == Some(index))
            .count() as i32;
        if !matches!(slot.stack.get("count"), Some(fastnbt::Value::Int(count)) if *count > reserved)
            || fitted_stack(operation, ship.sail_color, &slot.stack).is_none()
        {
            continue;
        }
        let Some(item) = crate::supplies::id(&slot.stack) else {
            continue;
        };
        let mut next = sources;
        if next.set(operation, Some(index)).is_none() {
            continue;
        }
        buttons.push(MenuButton {
            label: format!("Slot {index}: {item}"),
            tooltip: "Use one item from this inventory slot.".into(),
            action: format!("{prefix}/b{:x}.{:x}", mask | bit, next.0),
        });
    }
    player.show_menu(&Menu {
        title: "Choose fitting material".into(),
        body: "Choose the source stack for this modification.".into(),
        buttons,
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BatchAction {
    Show,
    Start,
    Pick(i32),
}

fn parse_batch_action(direction: &str) -> Option<(BatchAction, u64, FittingSlots)> {
    let (kind, raw) = direction.split_at_checked(1)?;
    let mut parts = raw.split('.');
    let mask = u64::from_str_radix(parts.next()?, 16).ok()?;
    let sources = FittingSlots(match parts.next() {
        Some(raw) => u128::from_str_radix(raw, 16).ok()?,
        None => 0,
    });
    let operations = batch_operations(mask)?;
    if !sources.valid_for(&operations) {
        return None;
    }
    let action = match kind {
        "b" => BatchAction::Show,
        "s" if mask != 0 => BatchAction::Start,
        "p" => {
            let code = parts.next()?.parse::<i32>().ok()?;
            let operation = service_from_code(code)?;
            if operation.fitting_index().is_none() || mask & (1 << (code - SERVICE_ACTION)) != 0 {
                return None;
            }
            BatchAction::Pick(code)
        }
        _ => return None,
    };
    parts.next().is_none().then_some((action, mask, sources))
}

pub fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if !ctx.main_hand || !is_yard(ctx.state) {
        return BlockUseResult::Pass;
    }
    let Some(rider) = ctx.player else {
        return BlockUseResult::Fail;
    };
    let Some(player) = rider.as_player() else {
        return BlockUseResult::Fail;
    };
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return BlockUseResult::Fail;
    };
    if snapshot.state != ctx.state {
        return BlockUseResult::Fail;
    }
    if yard_busy(ctx.world, ctx.position) {
        let progress = job(&snapshot).and_then(|(_, pending)| pending).map_or_else(
            || {
                job(&snapshot)
                    .and_then(|(fields, _)| service_job(&fields))
                    .map_or_else(
                        || "Dockyard job data unavailable.".into(),
                        |service| format!("Ship service: {} ticks remaining.", service.remaining),
                    )
            },
            |build| {
                format!(
                    "Building {} {}: {} ticks remaining.",
                    WOODS[build.wood],
                    build.addon_id.as_deref().unwrap_or(TYPES[build.kind]),
                    build.remaining
                )
            },
        );
        ctx.action_bar(&progress);
        // Service work still allows the selected ship to be renamed for free.
        if job(&snapshot).is_none_or(|(_, build)| build.is_some()) {
            return BlockUseResult::Consume;
        }
    }
    let discovery = candidates(ctx.world, ctx.position, rider.id());
    let index = discovery.selection(None, 0);
    if let Some(i) = index {
        ctx.action_bar(&summary(&discovery.ships[i]));
    } else if discovery.working {
        ctx.action_bar("Dockyard: service reservation active.");
    } else {
        ctx.action_bar("Dockyard: no serviceable ship in range.");
    }
    show(
        &player,
        ctx.world,
        ctx.position,
        snapshot.incarnation,
        &discovery,
        index,
    );
    BlockUseResult::Consume
}

fn show_water_site(
    player: &Player<'_>,
    world: World<'_>,
    yard: Pos,
    name: &str,
    ship: &Ship,
    except: i32,
) {
    player.show_menu(&Menu {
        title: "Water site preview".into(),
        body: crate::water_site::preview(world, yard, name, ship, except),
        buttons: vec![MenuButton {
            label: "Close".into(),
            tooltip: String::new(),
            action: "smallships:dockyard/close".into(),
        }],
    });
}

fn parse_addon_action(direction: &str) -> Option<(usize, String)> {
    let (wood, encoded) = direction.strip_prefix(['a', 'v'])?.split_once('.')?;
    let wood: usize = wood.parse().ok()?;
    if wood >= WOODS.len()
        || encoded.len() > 160
        || !encoded.len().is_multiple_of(2)
        || !encoded.is_ascii()
    {
        return None;
    }
    let id = (0..encoded.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    let id = String::from_utf8(id).ok()?;
    construction::addon_id_valid(&id).then_some((wood, id))
}

pub fn click(player: Player<'_>, action: &str) {
    let Some(path) = action.strip_prefix("smallships:dockyard/") else {
        return;
    };
    if path == "close" {
        return;
    }
    let mut parts = path.splitn(7, '/');
    let (
        Some(x),
        Some(y),
        Some(z),
        Some(incarnation),
        Some(dimension),
        Some(uuid),
        Some(direction),
        None,
    ) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    )
    else {
        return;
    };
    let (Ok(x), Ok(y), Ok(z), Ok(incarnation), Ok(uuid)) = (
        x.parse(),
        y.parse(),
        z.parse(),
        incarnation.parse::<u64>(),
        u128::from_str_radix(uuid, 16),
    ) else {
        return;
    };
    let rename_editor = direction == "rename";
    let rename_text = direction.strip_prefix("rename/");
    let batch = if direction.starts_with(['b', 's', 'p']) {
        let Some(batch) = parse_batch_action(direction) else {
            return;
        };
        Some(batch)
    } else {
        None
    };
    let addon_preview = direction.starts_with('v');
    let addon_build = parse_addon_action(direction);
    let direction = if addon_build.is_some() {
        ADDON_BUILD_ACTION
    } else if rename_editor || rename_text.is_some() {
        229
    } else if batch.is_some() {
        SERVICE_ACTION
    } else {
        let Ok(direction) = direction.parse::<i32>() else {
            return;
        };
        direction
    };
    if !(-1..(2 + (WOODS.len() + TYPES.len()) as i32)).contains(&direction)
        && !(BUILD_ACTION..=ADDON_BUILD_ACTION).contains(&direction)
        && !(SERVICE_ACTION..=255).contains(&direction)
    {
        return;
    }
    if (2..SERVICE_ACTION).contains(&direction) && uuid != 0 {
        return;
    }
    let yard = Pos { x, y, z };
    player.with_entity_context(|world, rider| {
        let valid = world
            .dimension_id()
            .is_some_and(|d| hex(d.as_bytes()) == dimension)
            && rider.view().is_some_and(|v| {
                v.position
                    .iter()
                    .zip(center(yard))
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    <= 64.
            })
            && world
                .entity_snapshot(yard)
                .is_some_and(|s| s.incarnation == incarnation && is_yard(s.state));
        if !valid {
            player.action_bar("Dockyard changed or out of range.");
            return;
        }
        let discovery = candidates(world, yard, rider.id());
        if matches!(direction, 228 | 229) {
            let target = uuid.to_be_bytes();
            let Some(ship) = discovery
                .ships
                .iter()
                .find(|ship| ship.uuid == target && (!discovery.working || ship.working))
            else {
                player.action_bar("Ship changed or out of range.");
                return;
            };
            if rename_editor {
                let prefix = format!(
                    "smallships:dockyard/{x}/{y}/{z}/{incarnation}/{dimension}/{uuid:032x}"
                );
                show_rename(&player, &prefix, &ship.name);
                return;
            }
            let rename = if let Some(text) = rename_text {
                Rename::Text(text)
            } else if direction == 229 {
                Rename::Reset
            } else {
                Rename::Held
            };
            let result = rename_at_yard(world, rider, yard, incarnation, target, rename);
            player.action_bar(if result.is_some() {
                "Ship name updated."
            } else {
                "Cannot rename: check the name and ship."
            });
            return;
        }
        if discovery.working {
            player.action_bar("Dockyard service reservation active.");
            return;
        }
        if yard_busy(world, yard) {
            player.action_bar("Dockyard already has work in progress.");
            return;
        }
        if let Some((action, mask, sources)) = batch {
            let Some(ship) = discovery
                .ships
                .iter()
                .find(|ship| ship.uuid == uuid.to_be_bytes())
            else {
                player.action_bar("Ship changed or out of range.");
                return;
            };
            let rows = modification_rows(ship);
            let available = rows.iter().fold(0u64, |bits, (_, code)| {
                bits | (1 << (code - SERVICE_ACTION))
            });
            if mask & !available != 0 {
                player.action_bar("Ship modifications changed; reopen the dockyard.");
                return;
            }
            if action == BatchAction::Start {
                let Some(operations) = batch_operations(mask) else {
                    return;
                };
                let result = start_service(
                    world,
                    rider,
                    yard,
                    incarnation,
                    uuid.to_be_bytes(),
                    &operations,
                    Some(sources),
                );
                player.action_bar(if result.is_some() {
                    "Ship modification batch started."
                } else {
                    "Cannot start batch: check every modification and all materials."
                });
            } else {
                let prefix = format!(
                    "smallships:dockyard/{x}/{y}/{z}/{incarnation}/{dimension}/{uuid:032x}"
                );
                match action {
                    BatchAction::Show => show_batch(&player, &prefix, &rows, mask, sources),
                    BatchAction::Pick(code) if available & (1 << (code - SERVICE_ACTION)) != 0 => {
                        show_fitting_picker(&player, rider, &prefix, ship, mask, sources, code);
                    }
                    _ => {}
                }
            }
            return;
        }
        if direction >= SERVICE_ACTION {
            let Some(operation) = service_from_code(direction) else {
                return;
            };
            let result = start_service(
                world,
                rider,
                yard,
                incarnation,
                uuid.to_be_bytes(),
                &[operation],
                None,
            );
            player.action_bar(if result.is_some() {
                "Ship service started."
            } else {
                "Cannot start service: check the ship and materials."
            });
            return;
        }
        if direction >= BUILD_ACTION {
            let selection = if direction == ADDON_BUILD_ACTION {
                addon_build
                    .as_ref()
                    .and_then(|(wood, id)| Some((*wood, construction::addon_choice(id)?)))
            } else {
                let index = (direction - BUILD_ACTION) as usize;
                Some((
                    index / TYPES.len(),
                    HullChoice {
                        kind: index % TYPES.len(),
                        addon_id: None,
                    },
                ))
            };
            if addon_preview {
                if let Some((wood, hull)) = selection
                    && construction::buildable(&hull)
                    && let Some(ship) = construction::ship_for_build(wood, &hull)
                {
                    show_water_site(&player, world, yard, hull.name(), &ship, rider.id());
                } else {
                    player.action_bar("Water site preview unavailable.");
                }
                return;
            }
            let result = selection
                .and_then(|(wood, hull)| start_build(world, rider, yard, incarnation, wood, hull));
            player.action_bar(if result.is_some() {
                "Construction started."
            } else {
                "Cannot start construction: check materials and water site."
            });
            return;
        }
        if direction >= 2 {
            let selection = (direction - 2) as usize;
            if selection >= WOODS.len() {
                let kind = selection - WOODS.len();
                if let Some(ship) = Ship::new(0, kind, 0.) {
                    show_water_site(&player, world, yard, TYPES[kind], &ship, rider.id());
                }
                return;
            }
            construction_preview(&player, world, rider, yard, incarnation, selection);
            return;
        }
        if direction == 0 {
            let body = discovery
                .ships
                .iter()
                .find(|ship| ship.uuid == uuid.to_be_bytes() && !ship.working)
                .and_then(|ship| ammo_preview(world, rider, ship))
                .unwrap_or_else(|| "Ammo preview unavailable; ship or inventory changed.".into());
            player.show_menu(&Menu {
                title: "Ammo preview".into(),
                body,
                buttons: vec![MenuButton {
                    label: "Close".into(),
                    tooltip: String::new(),
                    action: "smallships:dockyard/close".into(),
                }],
            });
            return;
        }
        let index = discovery.selection(Some(uuid.to_be_bytes()), direction);
        show(&player, world, yard, incarnation, &discovery, index);
    });
}

/// The release searches PlayerInventory.items, excluding armor and offhand.
/// This is a sequential observation, not a consistent cross-record preimage.
fn ammo_preview(world: World<'_>, rider: Entity<'_>, candidate: &Candidate) -> Option<String> {
    let api = API.get()?;
    let shooter = (0..36)
        .map(|slot| match rider.player_inventory_stack(slot) {
            Some(bytes) => AmmoStock::from_stack(&fastnbt::from_bytes(&bytes).ok()?),
            None if rider.player_inventory_item(slot).is_none() => Some(None),
            None => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let id = api.mobs.by_uuid(world, &candidate.uuid)?;
    api.entities.with_entity(world, id, |ship| {
        if api.mobs.uuid(ship) != Some(candidate.uuid) || working(world, ship) {
            return None;
        }
        let mut guns = cannons(ship)?;
        if !guns.normalize(candidate.capacity) {
            return None;
        }
        let hold = cargo::ammo_snapshot(ship, candidate.kind)?;
        Some(guns.preview(world.game_time()?, &hold, &shooter))
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_job_persists_and_preserves_other_block_fields() {
        let fields = Compound::from([("unrelated".into(), fastnbt::Value::Int(42))]);
        let build = BuildJob {
            kind: 1,
            addon_id: Some("addon:longship".into()),
            geometry: Some(crate::ship::HullGeometry {
                carrier_width: 1.75,
                hull_parts: vec![[0., -2., 0., 1., 3.]],
                mast_parts: vec![[0., 0., 0., 0.2, 3.]],
            }),
            wood: 4,
            site: [2, 64, -3],
            remaining: 123,
            elapsed: 37,
            uuid: [7; 16],
        };
        let mut snapshot = EntitySnapshot {
            state: 1,
            incarnation: 2,
            nbt: job_image(fields, Some(&build)).unwrap(),
        };
        let (fields, restored) = job(&snapshot).unwrap();
        let restored = restored.unwrap();
        assert_eq!(restored.site, build.site);
        assert_eq!(restored.remaining, build.remaining);
        assert_eq!(restored.elapsed, build.elapsed);
        assert_eq!(restored.uuid, build.uuid);
        assert_eq!(restored.kind, build.kind);
        assert_eq!(restored.addon_id, build.addon_id);
        assert_eq!(restored.geometry, build.geometry);
        let ship = restored.ship().unwrap();
        assert_eq!(ship.physical_carrier_width(), 1.75);
        assert_eq!(ship.hull_parts(), [[0., -2., 0., 1., 3.]]);
        assert_eq!(ship.max_sail_hp(), 100.);
        assert_eq!(
            parse_addon_action(&format!("a4.{}", hex(b"addon:longship"))),
            Some((4, "addon:longship".into()))
        );
        assert!(parse_addon_action("a99.616161").is_none());
        snapshot.nbt = job_image(fields, None).unwrap();
        let (fields, pending) = job(&snapshot).unwrap();
        assert!(pending.is_none());
        assert_eq!(fields.get("unrelated"), Some(&fastnbt::Value::Int(42)));
    }

    #[test]
    fn reservation_expires_and_is_scoped_to_the_yard_and_job() {
        let claim = Reservation {
            dimension: "minecraft:overworld".into(),
            yard: [3, 4, 5],
            job: [1, 2, 3, 4],
            refreshed: 100,
        };
        let restored: Reservation =
            fastnbt::from_bytes(&fastnbt::to_bytes(&claim).unwrap()).unwrap();
        assert_eq!(claim, restored);
        assert!(restored.valid());
        assert!(restored.active(99));
        assert!(restored.active(139));
        assert!(!restored.active(140));
        assert!(restored.belongs_to("minecraft:overworld", Pos { x: 3, y: 4, z: 5 }));
        assert!(!restored.belongs_to("minecraft:the_nether", Pos { x: 3, y: 4, z: 5 }));
        assert!(!restored.belongs_to("minecraft:overworld", Pos { x: 4, y: 4, z: 5 }));
    }

    #[test]
    fn expired_reservation_still_owns_a_saved_unfinished_job() {
        let claim = Reservation {
            dimension: "minecraft:overworld".into(),
            yard: [3, 4, 5],
            job: [1, 2, 3, 4],
            refreshed: 100,
        };
        let mut pending: ServiceJob = serde_json::from_str(
            r#"{"target":[7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7],"claim":[1,2,3,4],"remaining":1,"operation":"Hull","refund":null,"finished":false}"#,
        )
        .unwrap();
        let image = |pending: &ServiceJob| {
            fastnbt::from_bytes::<Compound>(&service_image(Compound::new(), Some(pending)).unwrap())
                .unwrap()
        };
        assert!(!claim.active(140));
        let fields = image(&pending);
        assert_eq!(yard_holds_claim(&fields, &claim, [7; 16]), Ok(true));
        assert_eq!(yard_holds_claim(&fields, &claim, [8; 16]), Ok(false));
        pending.finished = true;
        assert_eq!(
            yard_holds_claim(&image(&pending), &claim, [7; 16]),
            Ok(false)
        );
        assert_eq!(
            yard_holds_claim(&Compound::new(), &claim, [7; 16]),
            Ok(false)
        );
        let malformed = Compound::from([(SERVICE_KEY.into(), fastnbt::Value::Int(1))]);
        assert_eq!(yard_holds_claim(&malformed, &claim, [7; 16]), Err(()));
    }

    #[test]
    fn selection_uses_the_hull_instead_of_its_center() {
        let yard = [0., 0., 0.];
        // A galleon's bow enters the search volume while its center does not.
        assert!(hull_distance(hull_parts(6), [0., 0., -22.], 0., yard).is_some());
        assert!(hull_distance(hull_parts(6), [0., 0., -22.], 90., yard).is_none());
        assert!(hull_distance(hull_parts(6), [0., 0., -30.], 0., yard).is_none());
        for kind in 0..7 {
            assert!(hull_distance(hull_parts(kind), yard, 0., yard).is_some());
        }
    }

    #[test]
    fn cycling_wraps_and_missing_selection_returns_to_nearest() {
        let ship = |id, working| Candidate {
            distance: 0.,
            uuid: [id; 16],
            kind: 0,
            wood: 0,
            health: 400.,
            max_health: 400.,
            upgrades: [false; 3],
            mounts: 0,
            capacity: 4,
            shields: 0,
            staff_banner: false,
            sail_banner: false,
            sail_color: 0,
            working,
            name: "Cog".into(),
        };
        let mut ships = [ship(1, false), ship(2, false), ship(3, false)];
        assert_eq!(selected(&ships, None, 0), Some(0));
        assert_eq!(selected(&ships, Some([1; 16]), -1), Some(2));
        assert_eq!(selected(&ships, Some([3; 16]), 1), Some(0));
        assert_eq!(selected(&ships, Some([9; 16]), 1), Some(0));
        ships[1].working = true;
        assert_eq!(selected(&ships, Some([3; 16]), 1), Some(1));
        assert_eq!(selected(&[], None, 0), None);
        let discovery = Discovery {
            ships: vec![ship(1, false)],
            working: true,
        };
        assert_eq!(discovery.selection(None, 0), None);
        assert_eq!(discovery.selection(Some([1; 16]), 1), None);
    }

    #[test]
    fn dockyard_literal_names_preserve_slashes_and_bound_utf16_length() {
        assert_eq!(
            literal_ship_name("  Dawn / 星  "),
            Some(Some(r#"{"text":"Dawn / 星"}"#.into()))
        );
        assert_eq!(literal_ship_name("   "), Some(None));
        assert_eq!(literal_ship_name(&"🌊".repeat(11)), None);
        assert_eq!(literal_ship_name("bad\nname"), None);
    }

    #[test]
    fn configured_upgrade_prices_round_and_preserve_minimum_cost() {
        let config: crate::config::Config =
            serde_json::from_str(r#"{"shipUpgradeCostModifier":150}"#).unwrap();
        assert_eq!(
            upgrade_costs(3, config.ship_upgrade_cost_modifier),
            Some([5, 3, 5])
        );
        assert_eq!(upgrade_costs(6, 1.), Some([1, 1, 1]));
        assert_eq!(upgrade_costs(6, 1000.), Some([160, 80, 120]));
    }

    #[test]
    fn configured_upgrade_times_round_to_ticks_and_allow_zero() {
        let config: crate::config::Config =
            serde_json::from_str(r#"{"shipUpgradeTimeModifier":12.5}"#).unwrap();
        assert_eq!(
            upgrade_times(config.ship_upgrade_time_modifier),
            [113, 75, 75]
        );
        assert_eq!(upgrade_times(0.), [0, 0, 0]);
        assert_eq!(upgrade_times(100.), [900, 600, 600]);
        assert_eq!(upgrade_times(1000.), [9000, 6000, 6000]);
    }

    #[test]
    fn upgrade_removal_times_scale_base_and_enforce_one_second_minimum() {
        assert_eq!(upgrade_removal_times(100.), [300, 200, 200]);
        assert_eq!(upgrade_removal_times(0.), [20, 20, 20]);
        assert_eq!(upgrade_removal_times(7.5), [23, 20, 20]);
        assert_eq!(upgrade_removal_times(12.5), [38, 25, 25]);
        assert_eq!(upgrade_removal_times(1000.), [3000, 2000, 2000]);
    }

    #[test]
    fn upgrade_refunds_floor_scaled_cost_and_allow_zero() {
        let config: crate::config::Config = serde_json::from_str(
            r#"{"shipUpgradeCostModifier":150,"shipUpgradeRefundModifier":50}"#,
        )
        .unwrap();
        let costs = upgrade_costs(3, config.ship_upgrade_cost_modifier).unwrap();
        assert_eq!(costs, [5, 3, 5]);
        assert_eq!(
            upgrade_refunds(costs, config.ship_upgrade_refund_modifier),
            [2, 1, 2]
        );
        assert_eq!(upgrade_refunds([16, 8, 12], 30.), [4, 2, 3]);
        assert_eq!(upgrade_refunds([1, 1, 1], 30.), [0, 0, 0]);
        assert_eq!(upgrade_refunds(costs, 0.), [0, 0, 0]);
        assert_eq!(upgrade_refunds(costs, 100.), costs);
    }

    #[test]
    fn default_service_quotes_are_read_only_and_round_up_missing_hp() {
        assert_eq!(upgrade_costs(6, 100.), Some([16, 8, 12]));
        assert_eq!(upgrade_costs(7, 100.), None);
        assert_eq!(hull_repair(400., 400.), None);
        assert_eq!(hull_repair(389., 400.), Some((8, 2, 168)));
        assert_eq!(hull_repair(200., 400.), Some((80, 20, 320)));
        assert_eq!(hull_repair(0., 400.), Some((160, 40, 480)));
        assert_eq!(hull_repair(-10., 400.), Some((160, 40, 480)));
        assert_eq!(hull_repair(f32::NAN, 400.), None);
    }

    #[test]
    fn service_job_roundtrip_and_repairs_are_separate() {
        let mut ship = crate::Ship::new(0, 0, 0.).unwrap();
        ship.health -= 11.;
        ship.hull_damage = Some(11.);
        ship.sail_health = Some(15.);
        let pending = ServiceJob {
            target: [7; 16],
            claim: [1, 2, 3, 4],
            remaining: 168,
            elapsed: 42,
            step: ServiceStep {
                operation: Service::Hull,
                refund: None,
                refund_stack: None,
                fitted: None,
            },
            additional: Vec::new(),
            finished: false,
            target_removed: false,
        };
        let image = service_image(Compound::new(), Some(&pending)).unwrap();
        let fields: Compound = fastnbt::from_bytes(&image).unwrap();
        let restored = service_job(&fields).unwrap();
        assert_eq!(restored.remaining, pending.remaining);
        assert_eq!(restored.elapsed, pending.elapsed);
        apply_service(&mut ship, restored.step.operation).unwrap();
        assert_eq!(ship.hull_damage, Some(0.));
        assert_eq!(ship.sail_hp(), 15.);
        apply_service(&mut ship, Service::Sail).unwrap();
        assert_eq!(ship.sail_hp(), ship.max_sail_hp());
    }

    #[test]
    fn paid_service_finishes_on_the_same_ship_after_it_sinks() {
        use crate::damage::Wreck;

        let mut ship = crate::Ship::new(0, 0, 0.).unwrap();
        let max = ship.saved_hull_max();
        ship.health = -1.;
        ship.hull_damage = Some(max + 1.);
        ship.wreck = Wreck::Sinking {
            animation: 0,
            ticks: 0,
        };
        let sinking = serde_json::to_vec(&ship).unwrap();
        assert!(service_target(&sinking, false).is_some());

        ship.wreck = Wreck::Sunken { animation: 0 };
        let sunken = serde_json::to_vec(&ship).unwrap();
        assert!(service_target(&sunken, false).is_none());
        let mut target = service_target(&sunken, true).unwrap();
        apply_service(&mut target, Service::Hull).unwrap();
        assert_eq!(target.health, max);
        assert_eq!(target.hull_damage, Some(0.));
        assert_eq!(target.wreck, ship.wreck);
        assert!(target.valid());
        assert!(service_target(b"invalid", true).is_none());
    }

    #[test]
    fn combined_repairs_charge_both_materials_but_share_base_work_time() {
        let mut ship = crate::Ship::new(0, 0, 0.).unwrap();
        assert!(service_quote(&ship, Service::RepairBoth, &HashMap::new(), false).is_none());
        let max = ship.saved_hull_max();
        ship.health = max - 11.;
        ship.hull_damage = Some(11.);
        ship.sail_health = Some(ship.max_sail_hp() - 6.);
        let stock = HashMap::from([
            (format!("minecraft:{}_planks", WOODS[ship.wood]), 8),
            ("minecraft:iron_nugget".into(), 2),
            ("minecraft:red_wool".into(), 1),
            ("minecraft:white_wool".into(), 1),
        ]);
        let (costs, time, _) = service_quote(&ship, Service::RepairBoth, &stock, false).unwrap();
        assert_eq!(time, hull_repair(ship.health, max).unwrap().2 + 80);
        assert!(costs.contains(&("minecraft:iron_nugget".into(), 2)));
        assert!(costs.contains(&("minecraft:red_wool".into(), 1)));
        assert!(costs.contains(&("minecraft:white_wool".into(), 1)));
        assert!(service_quote(&ship, Service::RepairBoth, &HashMap::new(), false).is_none());
        apply_service(&mut ship, Service::RepairBoth).unwrap();
        assert_eq!(ship.health, max);
        assert_eq!(ship.hull_damage, Some(0.));
        assert_eq!(ship.sail_hp(), ship.max_sail_hp());
    }

    #[test]
    fn refund_publication_replans_from_preimage_and_retires_only_committed_items() {
        let stack = |name: &str, marker| {
            fastnbt::to_bytes(&Compound::from([
                ("id".into(), fastnbt::Value::String(name.into())),
                ("count".into(), fastnbt::Value::Int(1)),
                (
                    "components".into(),
                    fastnbt::Value::Compound(Compound::from([(
                        "minecraft:custom_data".into(),
                        fastnbt::Value::Int(marker),
                    )])),
                ),
            ]))
            .unwrap()
        };
        let shield = stack("minecraft:shield", 1);
        let banner = stack("minecraft:blue_banner", 2);
        let mut pending = ServiceJob {
            target: [7; 16],
            claim: [1, 2, 3, 4],
            remaining: 0,
            elapsed: 260,
            step: ServiceStep {
                operation: Service::Shield {
                    slot: 0,
                    install: false,
                },
                refund: None,
                refund_stack: Some(shield.clone()),
                fitted: None,
            },
            additional: vec![ServiceStep {
                operation: Service::Banner {
                    sail: true,
                    install: false,
                },
                refund: None,
                refund_stack: Some(banner.clone()),
                fitted: None,
            }],
            finished: false,
            target_removed: false,
        };
        let unfinished = service_image(Compound::new(), Some(&pending)).unwrap();
        let fields: Compound = fastnbt::from_bytes(&unfinished).unwrap();
        let restored = service_job(&fields).unwrap();
        assert!(plan_refund(fields, restored, |_| Some(64)).is_none());
        pending.finished = true;
        let original = service_image(
            Compound::from([("unrelated".into(), fastnbt::Value::Int(42))]),
            Some(&pending),
        )
        .unwrap();
        let plan = |image: &[u8]| {
            let fields: Compound = fastnbt::from_bytes(image).unwrap();
            let pending = service_job(&fields)?;
            plan_refund(fields, pending, |_| Some(64))
        };
        // Before the host commits, retrying the exact persisted preimage
        // proposes the same first output; it cannot consume the second one.
        let (next, output) = plan(&original).unwrap();
        let (_, retried) = plan(&original).unwrap();
        assert_eq!(output, shield);
        assert_eq!(retried, shield);
        // After the committed replacement is recovered, the shield is gone
        // from intent, regardless of whether the ship is loaded.
        let (empty, output) = plan(&next).unwrap();
        assert_eq!(output, banner);
        assert!(plan(&empty).is_none());
        assert!(plan(&empty).is_none());
        let fields: Compound = fastnbt::from_bytes(&empty).unwrap();
        assert_eq!(fields["unrelated"], fastnbt::Value::Int(42));
    }

    #[test]
    fn paid_staff_and_sail_fittings_survive_reload_and_remove_independently() {
        let banner = |id: &str, marker| {
            fastnbt::to_bytes(&Compound::from([
                ("id".into(), fastnbt::Value::String(id.into())),
                ("count".into(), fastnbt::Value::Int(1)),
                (
                    "components".into(),
                    fastnbt::Value::Compound(Compound::from([(
                        "minecraft:custom_data".into(),
                        fastnbt::Value::Int(marker),
                    )])),
                ),
            ]))
            .unwrap()
        };
        let staff = banner("minecraft:red_banner", 1);
        let sail = banner("minecraft:blue_banner", 2);
        let step = |sail, fitted| ServiceStep {
            operation: Service::Banner {
                sail,
                install: true,
            },
            fitted: Some(fitted),
            refund: None,
            refund_stack: None,
        };
        let job = ServiceJob {
            target: [7; 16],
            claim: [1, 2, 3, 4],
            remaining: 0,
            elapsed: 320,
            step: step(false, staff.clone()),
            additional: vec![step(true, sail.clone())],
            finished: false,
            target_removed: false,
        };
        let bytes = service_image(Compound::new(), Some(&job)).unwrap();
        let fields = fastnbt::from_bytes(&bytes).unwrap();
        let job = service_job(&fields).unwrap();
        let mut ship = crate::Ship::new(0, 0, 0.).unwrap();
        let mut state = ServiceState::default();
        for step in job.steps() {
            assert_eq!(
                state.apply(&mut ship, step.operation, step.fitted.as_deref()),
                Some(None)
            );
        }
        let mut ship: crate::Ship =
            serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
        assert!(ship.valid());
        assert_eq!(ship.staff_banner.as_deref(), Some(staff.as_slice()));
        assert_eq!(ship.sail_banner.as_deref(), Some(sail.as_slice()));
        assert_eq!(
            state.apply(
                &mut ship,
                Service::Banner {
                    sail: true,
                    install: false
                },
                None
            ),
            Some(Some(sail))
        );
        assert_eq!(ship.staff_banner, Some(staff));
        assert!(ship.sail_banner.is_none());
        assert!(
            state
                .apply(
                    &mut ship,
                    Service::Banner {
                        sail: true,
                        install: true
                    },
                    Some(b"invalid")
                )
                .is_none()
        );
        assert!(ship.sail_banner.is_none());
    }

    #[test]
    fn rejected_removal_archive_falls_back_to_exact_loaded_yard() {
        let removed = RemovedTarget {
            target: [7; 16],
            claim: [1, 2, 3, 4],
            dimension: "minecraft:overworld".into(),
            yard: [1, 2, 3],
        };
        let mut pending = ServiceJob {
            target: removed.target,
            claim: removed.claim,
            remaining: 1,
            elapsed: 18,
            step: ServiceStep {
                operation: Service::Upgrade {
                    index: 0,
                    install: false,
                },
                refund: Some(("smallships:iron_scantlings".into(), 3)),
                refund_stack: None,
                fitted: None,
            },
            additional: Vec::new(),
            finished: false,
            target_removed: false,
        };
        let yard = Pos { x: 1, y: 2, z: 3 };
        assert_eq!(removed.yard_in("minecraft:overworld"), Some(yard));
        assert!(removed.yard_in("minecraft:the_nether").is_none());

        let image = |pending: &ServiceJob| {
            service_image(
                Compound::from([("unrelated".into(), fastnbt::Value::Int(42))]),
                Some(pending),
            )
            .unwrap()
        };
        let mut saved_yard = image(&pending);
        let unrelated = RemovedTarget {
            claim: [9; 4],
            ..removed.clone()
        };
        let mut queued = HashSet::from([unrelated.clone()]);
        let reject_archive = |records: &mut HashSet<RemovedTarget>| {
            assert!(records.contains(&removed));
            None
        };
        let rejected = record_removal(&mut queued, removed.clone(), reject_archive, |_| None);
        assert!(rejected.is_none());
        assert!(queued.contains(&removed));

        let fields = fastnbt::from_bytes(&saved_yard).unwrap();
        assert!(mark_removed(fields, &unrelated).is_none());
        let wrong_ship = RemovedTarget {
            target: [8; 16],
            ..removed.clone()
        };
        let fields = fastnbt::from_bytes(&saved_yard).unwrap();
        assert!(mark_removed(fields, &wrong_ship).is_none());

        let recorded = record_removal(&mut queued, removed.clone(), reject_archive, |removal| {
            let fields = fastnbt::from_bytes(&saved_yard).unwrap();
            saved_yard = mark_removed(fields, removal)?;
            Some(())
        });
        assert_eq!(recorded, Some(()));
        assert_eq!(queued, HashSet::from([unrelated]));

        // The saved marker is sufficient with an absent or unreadable archive.
        for archive in [None, Some(b"invalid archive".as_slice())] {
            let mut records = RemovalArchive::read(archive).map(|archive| archive.targets);
            let unmarked = fastnbt::from_bytes(&image(&pending)).unwrap();
            let job = service_job(&unmarked).unwrap();
            assert!(
                tick_removed_service(unmarked, job, &removed.dimension, yard, records.as_mut())
                    .is_none()
            );

            let fields: Compound = fastnbt::from_bytes(&saved_yard).unwrap();
            let restored = service_job(&fields).unwrap();
            assert!(restored.target_removed);
            assert_eq!(restored.remaining, 1);
            assert!(
                plan_refund(fields.clone(), service_job(&fields).unwrap(), |_| Some(64)).is_none()
            );
            let (end, elapsed, forget) =
                tick_removed_service(fields, restored, &removed.dimension, yard, records.as_mut())
                    .unwrap();
            assert_eq!((elapsed, forget), (19, false));
            let fields: Compound = fastnbt::from_bytes(&end).unwrap();
            assert!(service_job(&fields).is_none());
            assert_eq!(fields["unrelated"], fastnbt::Value::Int(42));
            assert!(mark_removed(fields, &removed).is_none());
        }

        pending.finished = true;
        pending.remaining = 0;
        let fields: Compound = fastnbt::from_bytes(&image(&pending)).unwrap();
        assert!(mark_removed(fields.clone(), &removed).is_none());
        let (end, refund) = plan_refund(fields, pending, |_| Some(64)).unwrap();
        let refund: Compound = fastnbt::from_bytes(&refund).unwrap();
        assert_eq!(refund["count"], fastnbt::Value::Int(3));
        assert_eq!(
            refund["id"],
            fastnbt::Value::String("smallships:iron_scantlings".into())
        );
        let fields: Compound = fastnbt::from_bytes(&end).unwrap();
        assert!(service_job(&fields).is_none());
    }

    #[test]
    fn missed_destruction_marker_recovers_after_reload_without_unearned_refunds() {
        let mut pending = ServiceJob {
            target: [7; 16],
            claim: [1, 2, 3, 4],
            remaining: 2,
            elapsed: 18,
            step: ServiceStep {
                operation: Service::Upgrade {
                    index: 0,
                    install: false,
                },
                refund: Some(("smallships:iron_scantlings".into(), 3)),
                refund_stack: None,
                fitted: None,
            },
            additional: Vec::new(),
            finished: false,
            target_removed: false,
        };
        let claim = Reservation {
            dimension: "minecraft:overworld".into(),
            yard: [1, 2, 3],
            job: pending.claim,
            refreshed: 10,
        };
        let image = |pending: &ServiceJob| {
            service_image(
                Compound::from([("unrelated".into(), fastnbt::Value::Int(42))]),
                Some(pending),
            )
            .unwrap()
        };
        let yard = Pos { x: 1, y: 2, z: 3 };
        let removed = RemovedTarget {
            target: pending.target,
            claim: pending.claim,
            dimension: claim.dimension.clone(),
            yard: claim.yard,
        };
        let advance = |yard_image: &[u8], records: &mut HashSet<RemovedTarget>| {
            let fields = fastnbt::from_bytes(yard_image).unwrap();
            let restored = service_job(&fields)?;
            tick_removed_service(fields, restored, &claim.dimension, yard, Some(records))
        };
        let yard_saved = image(&pending);
        let mut unrelated = HashSet::from([
            RemovedTarget {
                target: [8; 16],
                ..removed.clone()
            },
            RemovedTarget {
                claim: [9; 4],
                ..removed.clone()
            },
            RemovedTarget {
                dimension: "minecraft:the_nether".into(),
                ..removed.clone()
            },
            RemovedTarget {
                yard: [4, 5, 6],
                ..removed.clone()
            },
        ]);
        assert!(advance(&yard_saved, &mut HashSet::new()).is_none());
        assert!(advance(&yard_saved, &mut unrelated).is_none());

        // Only the archive was written while the yard was unloaded. Reload both
        // images from disk bytes with no process-local removal or yard marker.
        let mut committed = unrelated.clone();
        committed.insert(removed.clone());
        let archive_saved = serde_json::to_vec(&committed).unwrap();
        let mut records = RemovalArchive::read(Some(&archive_saved)).unwrap().targets;
        let (_, elapsed, forget) = advance(&yard_saved, &mut records).unwrap();
        assert_eq!(elapsed, 19);
        assert!(!forget);
        assert_eq!(records, committed);

        // Reject the first yard write and retry from the same durable preimages.
        let (next, elapsed, forget) = advance(&yard_saved, &mut records).unwrap();
        assert_eq!(elapsed, 19);
        assert!(!forget);
        let fields: Compound = fastnbt::from_bytes(&next).unwrap();
        assert_eq!(service_job(&fields).unwrap().remaining, 1);
        assert!(!yard_holds_claim(&fields, &claim, pending.target).unwrap());
        assert!(plan_refund(fields.clone(), service_job(&fields).unwrap(), |_| Some(64)).is_none());

        // The host must commit both replacements together. A rejected settlement
        // leaves the old archive readable and replanable even after restart.
        let mut retry_records = RemovalArchive::read(Some(&archive_saved)).unwrap().targets;
        let (_, elapsed, forget) = advance(&next, &mut records).unwrap();
        assert_eq!((elapsed, forget), (20, true));
        let (end, elapsed, forget) = advance(&next, &mut retry_records).unwrap();
        assert_eq!((elapsed, forget), (20, true));
        assert_eq!(retry_records, unrelated);
        assert!(advance(&end, &mut retry_records).is_none());
        let fields: Compound = fastnbt::from_bytes(&end).unwrap();
        assert!(!fields.contains_key(SERVICE_KEY));
        assert_eq!(fields["unrelated"], fastnbt::Value::Int(42));

        pending.finished = true;
        pending.remaining = 0;
        let finished = image(&pending);
        assert!(advance(&finished, &mut committed).is_none());
        assert!(committed.contains(&removed));
        let fields: Compound = fastnbt::from_bytes(&finished).unwrap();
        assert!(plan_refund(fields.clone(), service_job(&fields).unwrap(), |_| Some(64)).is_some());
    }

    #[test]
    fn ground_cannon_removal_archives_the_exact_slot_only_on_destruction() {
        use fastnbt::{ByteArray, Value};
        let payload = b"cannon pending removal";
        let stack = Compound::from([
            ("id".into(), Value::String("minecraft:diamond".into())),
            ("count".into(), Value::Int(7)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([("manifest".into(), Value::Byte(1))])),
                )])),
            ),
        ]);
        let save = fastnbt::to_bytes(&Compound::from([(
            "data".into(),
            Value::Compound(Compound::from([
                (
                    crate::ground_cannon::INVENTORY.into(),
                    Value::Compound(stack.clone()),
                ),
                (
                    "moddedmc".into(),
                    Value::Compound(Compound::from([(
                        "native_actor_data".into(),
                        Value::ByteArray(ByteArray::new(
                            payload.iter().copied().map(u8::cast_signed).collect(),
                        )),
                    )])),
                ),
            ])),
        )]))
        .unwrap();
        let location = ("minecraft:overworld", [1., 2., 3.]);
        assert!(
            plan_ground_discard(RemovalArchive::default(), &save, b"stale", location, true)
                .is_none()
        );
        let archive =
            plan_ground_discard(RemovalArchive::default(), &save, payload, location, true).unwrap();
        let mut recovered = RemovalArchive::read(archive.encode().as_deref()).unwrap();
        assert_eq!(recovered.drops[0].position, location.1);
        let drops = recovered.take_drops(0);
        assert_eq!(drops.len(), 1);
        assert_eq!(fastnbt::from_bytes::<Compound>(&drops[0]).unwrap(), stack);
        assert!(recovered.drops.is_empty());
        let creative =
            plan_ground_discard(RemovalArchive::default(), &save, payload, location, false)
                .unwrap();
        assert!(creative.drops.is_empty());
        assert_eq!(creative.revision, 1);
    }

    #[test]
    fn wreck_removal_preserves_exact_stacks_and_claim_across_drop_batches() {
        use fastnbt::{ByteArray, Value};

        let target = [7; 16];
        let dimension = "minecraft:overworld";
        let position = [1., 2., 3.];
        let claim = Reservation {
            dimension: dimension.into(),
            yard: [4, 5, 6],
            job: [1, 2, 3, 4],
            refreshed: 10,
        };
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.removal = Some(crate::damage::Removal::Wreck);
        let payload = serde_json::to_vec(&ship).unwrap();
        let stack = Compound::from([
            ("id".into(), Value::String("minecraft:diamond".into())),
            ("count".into(), Value::Int(7)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([("manifest".into(), Value::Byte(1))])),
                )])),
            ),
        ]);
        let claim_tag = fastnbt::from_bytes(&fastnbt::to_bytes(&claim).unwrap()).unwrap();
        let page = Value::Compound(Compound::from([(
            "slots".into(),
            Value::List(vec![Value::Compound(stack.clone()); 54]),
        )]));
        let save = fastnbt::to_bytes(&Compound::from([(
            "data".into(),
            Value::Compound(Compound::from([
                (CLAIM_KEY.into(), claim_tag),
                ("smallships:cargo/0".into(), page.clone()),
                ("smallships:cargo/1".into(), page),
                (
                    "moddedmc".into(),
                    Value::Compound(Compound::from([(
                        "native_actor_data".into(),
                        Value::ByteArray(ByteArray::new(
                            payload.iter().copied().map(u8::cast_signed).collect(),
                        )),
                    )])),
                ),
            ])),
        )]))
        .unwrap();
        assert!(
            plan_hull_discard(
                RemovalArchive::default(),
                &save,
                b"stale",
                target,
                (dimension, position),
                true
            )
            .is_none()
        );
        let archive = plan_hull_discard(
            RemovalArchive::default(),
            &save,
            &payload,
            target,
            (dimension, position),
            true,
        )
        .unwrap();
        let persisted = archive.encode().unwrap();
        let mut recovered = RemovalArchive::read(Some(&persisted)).unwrap();
        assert!(recovered.targets.contains(&RemovedTarget {
            target,
            claim: claim.job,
            dimension: claim.dimension,
            yard: claim.yard
        }));
        let first = recovered.take_drops(0);
        assert_eq!(first.len(), moddedmc_api::abi::MAX_BLOCK_BREAK_DROPS);
        assert!(!recovered.drops.is_empty());
        let mut recovered = RemovalArchive::read(recovered.encode().as_deref()).unwrap();
        let rest = recovered.take_drops(0);
        assert_eq!(first.len() + rest.len(), 108);
        assert!(recovered.drops.is_empty());
        assert_eq!(recovered.targets.len(), 1);
        for bytes in first.into_iter().chain(rest) {
            assert_eq!(fastnbt::from_bytes::<Compound>(&bytes).unwrap(), stack);
        }
        let discard = plan_hull_discard(
            RemovalArchive::default(),
            &save,
            &payload,
            target,
            (dimension, position),
            false,
        )
        .unwrap();
        assert!(discard.drops.is_empty());
        assert_eq!(discard.targets.len(), 1);
        let before = discard.encode().unwrap();
        let again = plan_hull_discard(
            discard,
            &save,
            &payload,
            target,
            (dimension, position),
            false,
        )
        .unwrap();
        assert_ne!(again.encode().unwrap(), before);
    }

    #[test]
    fn refunds_preserve_components_and_split_to_native_stack_limit() {
        let mut job = ServiceJob {
            target: [7; 16],
            claim: [1, 2, 3, 4],
            remaining: 0,
            elapsed: 200,
            step: ServiceStep {
                operation: Service::Upgrade {
                    index: 0,
                    install: false,
                },
                refund: Some(("smallships:iron_scantlings".into(), 3)),
                refund_stack: Some(vec![1, 2, 3]),
                fitted: None,
            },
            additional: vec![ServiceStep {
                operation: Service::Cannon {
                    slot: 0,
                    install: false,
                },
                refund: Some(("smallships:cannon".into(), 1)),
                refund_stack: None,
                fitted: None,
            }],
            finished: true,
            target_removed: false,
        };
        assert_eq!(
            take_refund(&mut job, |_| panic!("saved stack is preserved")),
            Some(vec![1, 2, 3])
        );
        for remaining in (0..3).rev() {
            let bytes = take_refund(&mut job, |_| Some(1)).unwrap();
            let stack: Compound = fastnbt::from_bytes(&bytes).unwrap();
            assert_eq!(stack["count"], fastnbt::Value::Int(1));
            assert_eq!(job.step.refund.as_ref().unwrap().1, remaining);
        }
        assert!(has_refund(&job));
        let image = service_image(Compound::new(), Some(&job)).unwrap();
        let mut job = service_job(&fastnbt::from_bytes(&image).unwrap()).unwrap();
        let bytes = take_refund(&mut job, |_| Some(64)).unwrap();
        let stack: Compound = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(
            stack["id"],
            fastnbt::Value::String("smallships:cannon".into())
        );
        assert!(!has_refund(&job));
        assert!(take_refund(&mut job, |_| Some(1)).is_none());
    }

    #[test]
    fn fitting_actions_require_a_source_for_every_selected_row() {
        let shield = Service::Shield {
            slot: 0,
            install: true,
        };
        let banner = Service::Banner {
            sail: true,
            install: true,
        };
        let mut sources = FittingSlots::default();
        let mask = (1 << 31) | (1 << 53);
        assert!(parse_batch_action(&format!("s{mask:x}")).is_none());
        assert_eq!(sources.set(shield, Some(35)), Some(()));
        assert_eq!(sources.set(banner, Some(4)), Some(()));
        assert_eq!(sources.set(Service::Dye, Some(36)), None);
        assert_eq!(
            parse_batch_action(&format!("s{mask:x}.{:x}", sources.0)),
            Some((BatchAction::Start, mask, sources))
        );
        assert!(parse_batch_action(&format!("p{mask:x}.{:x}.253", sources.0)).is_none());
        assert!(parse_batch_action(&format!("s{mask:x}.{:x}", sources.0 | (1 << 100))).is_none());
        assert_eq!(
            parse_batch_action("p0.0.231"),
            Some((BatchAction::Pick(231), 0, FittingSlots::default()))
        );
        assert!(parse_batch_action("p0.0.-2147483648").is_none());
    }

    #[test]
    fn fitting_sources_preserve_components_and_debit_shared_slots_once() {
        let make = |index, item: &str, count, marker| {
            let stack = Compound::from([
                ("id".into(), fastnbt::Value::String(item.into())),
                ("count".into(), fastnbt::Value::Int(count)),
                (
                    "components".into(),
                    fastnbt::Value::Compound(Compound::from([(
                        "minecraft:custom_data".into(),
                        fastnbt::Value::Int(marker),
                    )])),
                ),
            ]);
            crate::supplies::Slot {
                index,
                before: fastnbt::to_bytes(&stack).unwrap(),
                stack,
            }
        };
        let mut inputs = FittingInputs::default();
        let staff = Service::Banner {
            sail: false,
            install: true,
        };
        let sail = Service::Banner {
            sail: true,
            install: true,
        };
        let shield = Service::Shield {
            slot: 0,
            install: true,
        };
        let first = make(12, "minecraft:red_banner", 2, 100);
        let second = make(35, "minecraft:shield", 1, 200);
        let first_fit = inputs.fit(12, staff, 0, |_| Some(first.clone())).unwrap();
        let second_fit = inputs
            .fit(12, sail, 0, |_| panic!("must reuse exact preimage"))
            .unwrap();
        let shield_fit = inputs.fit(35, shield, 0, |_| Some(second.clone())).unwrap();
        assert!(inputs.fit(12, staff, 0, |_| None).is_none());
        let fitted: Compound = fastnbt::from_bytes(&first_fit).unwrap();
        assert_eq!(
            fitted,
            fastnbt::from_bytes::<Compound>(&second_fit).unwrap()
        );
        assert_eq!(fitted["components"], first.stack["components"]);
        assert_eq!(fitted["count"], fastnbt::Value::Int(1));
        let fitted: Compound = fastnbt::from_bytes(&shield_fit).unwrap();
        assert_eq!(fitted["components"], second.stack["components"]);
        assert_eq!(inputs.0.len(), 2);
        for (slot, count) in inputs.0 {
            let expected = slot.before.clone();
            let debit = slot.debit(count).unwrap();
            let edit = debit.edit();
            assert_eq!(edit.expected, expected);
            assert!(edit.replacement.is_empty());
        }
    }

    #[test]
    fn batch_masks_reject_conflicts_and_repairs_and_aggregate_costs() {
        let mask = (1 << 3) | (1 << 9) | (1 << 11);
        let operations = batch_operations(mask).unwrap();
        assert_eq!(
            operations,
            vec![
                Service::Upgrade {
                    index: 0,
                    install: true
                },
                Service::Cannon {
                    slot: 0,
                    install: true
                },
                Service::Cannon {
                    slot: 1,
                    install: true
                },
            ]
        );
        assert!(batch_operations(mask | 1).is_none());
        assert!(batch_operations(mask | (1 << 8)).is_none());
        assert!(batch_operations(1 << 63).is_none());
        assert!(batch_operations(1 << 28).is_none());
        let mut costs = Costs::new();
        let mut ticks = 0;
        let ship = crate::Ship::new(0, 0, 0.).unwrap();
        for operation in operations {
            let (quoted, time, _) =
                service_quote(&ship, operation, &HashMap::new(), false).unwrap();
            merge_costs(&mut costs, quoted).unwrap();
            ticks += time;
        }
        assert!(costs.contains(&("smallships:cannon".into(), 2)));
        assert!(ticks > 400);
    }

    #[test]
    fn legacy_service_job_without_batch_field_still_loads() {
        let old = r#"{"target":[7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7],"claim":[1,2,3,4],"remaining":168,"operation":"Hull","refund":null,"finished":false}"#;
        let pending: ServiceJob = serde_json::from_str(old).unwrap();
        assert_eq!(pending.step.operation, Service::Hull);
        assert_eq!(pending.elapsed, 0);
        assert!(pending.additional.is_empty());
        let saved = serde_json::to_value(&pending).unwrap();
        assert_eq!(saved["operation"], "Hull");
        assert!(saved.get("additional").is_none());
    }

    #[test]
    fn batch_applies_distinct_carriages_to_one_named_replacement() {
        let mut ship = crate::Ship::new(0, 0, 0.).unwrap();
        let mut state = ServiceState::default();
        for slot in [0, 2] {
            assert_eq!(
                state.apply(
                    &mut ship,
                    Service::Cannon {
                        slot,
                        install: true
                    },
                    None
                ),
                Some(None)
            );
        }
        assert!(
            state
                .apply(
                    &mut ship,
                    Service::Cannon {
                        slot: 2,
                        install: true
                    },
                    None
                )
                .is_none()
        );
        let encoded = fastnbt::to_bytes(state.guns.as_ref().unwrap()).unwrap();
        let mut resumed = ServiceState {
            guns_before: Some(&encoded),
            ..ServiceState::default()
        };
        assert_eq!(
            resumed.apply(
                &mut ship,
                Service::Cannon {
                    slot: 0,
                    install: false
                },
                None
            ),
            Some(None)
        );
        let guns = resumed.guns.unwrap();
        assert_eq!(guns.installed, 1);
        assert_eq!(guns.guns[0].slot, Some(2));
    }

    #[test]
    fn batch_shield_replacement_retains_distinct_component_stacks() {
        let mut ship = crate::Ship::new(0, crate::shields::DRAKKAR, 0.).unwrap();
        let fitted = |damage| {
            let stack = Compound::from([
                (
                    "id".into(),
                    fastnbt::Value::String("minecraft:shield".into()),
                ),
                ("count".into(), fastnbt::Value::Int(1)),
                (
                    "components".into(),
                    fastnbt::Value::Compound(Compound::from([(
                        "minecraft:damage".into(),
                        fastnbt::Value::Int(damage),
                    )])),
                ),
            ]);
            fastnbt::to_bytes(&stack).unwrap()
        };
        let first = fitted(3);
        let second = fitted(17);
        let mut state = ServiceState::default();
        for (slot, stack) in [(0, &first), (1, &second)] {
            assert_eq!(
                state.apply(
                    &mut ship,
                    Service::Shield {
                        slot,
                        install: true
                    },
                    Some(stack)
                ),
                Some(None)
            );
        }
        let saved = state.shields.unwrap();
        let mut resumed = ServiceState {
            shields_before: Some(&saved),
            ..ServiceState::default()
        };
        for (slot, expected) in [(0, &first), (1, &second)] {
            let returned = resumed
                .apply(
                    &mut ship,
                    Service::Shield {
                        slot,
                        install: false,
                    },
                    None,
                )
                .unwrap()
                .unwrap();
            assert_eq!(
                fastnbt::from_bytes::<Compound>(&returned).unwrap(),
                fastnbt::from_bytes::<Compound>(expected).unwrap()
            );
        }
        assert!(
            resumed
                .apply(
                    &mut ship,
                    Service::Shield {
                        slot: 0,
                        install: false
                    },
                    None
                )
                .is_none()
        );
    }

    #[test]
    fn paid_carriage_quotes_are_slot_specific() {
        let ship = crate::Ship::new(0, 0, 0.).unwrap();
        let stock = HashMap::new();
        let (costs, ticks, refund) = service_quote(
            &ship,
            Service::Cannon {
                slot: 3,
                install: true,
            },
            &stock,
            false,
        )
        .unwrap();
        assert_eq!(costs, vec![("smallships:cannon".into(), 1)]);
        assert_eq!(ticks, 200);
        assert!(refund.is_none());
        let (costs, _, refund) = service_quote(
            &ship,
            Service::Cannon {
                slot: 3,
                install: false,
            },
            &stock,
            false,
        )
        .unwrap();
        assert!(costs.is_empty());
        assert_eq!(refund, Some(("smallships:cannon".into(), 1)));
    }
}

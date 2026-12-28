//! Durable ordinary Drop Items outputs. Paid cargo lives in its own archive
//! until the native item publication commits, independent of the machine.
use super::{Constructor, DispenseMotion, DropResult, Filter, ROCKET, placement_contacts};
use crate::{
    Runtime,
    item_exchange::{Change, ExternalSlots},
    network::{self, Network, Role},
    settings::{Compound, Settings},
    stack::Stack,
    storage_policy::{Access, Target},
    transfer::{self, Endpoint, External, Provider},
};
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{MAX_SAVED_DATA_BYTES, UNLOADED_STATE},
    block_output::ArchiveEdit,
    containers::{self, GuardedArchiveTransfer},
    content::{EntitySnapshot, World},
    multi_entity_cas::{self, MultiEntityArchiveCas, Participant},
    player_transactions::{self, ArchiveTransfers},
    saved_data,
    stacks::{self, ArchiveSpawn},
};
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex, OnceLock},
};

const MAX_PENDING: usize = 64;
const ARCHIVE: &str = "constructor_paid_drops";

struct Host {
    key: saved_data::Key,
    read: ArchiveTransfers,
    native: GuardedArchiveTransfer,
    digital: MultiEntityArchiveCas,
    output: ArchiveSpawn,
}

static HOST: OnceLock<Host> = OnceLock::new();
// An actual payment asks its own dimension to deliver on the next tick.
// Failed/unloaded publications retry only on the bounded periodic pass.
static SOON: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let (Ok(saved), Ok(read), Ok(native), Ok(digital), Ok(output)) = (
        saved_data::require(),
        player_transactions::require_archive_transfers(),
        containers::require_guarded_archive_transfer(),
        multi_entity_cas::require_archive(),
        stacks::require_archive_spawn(),
    ) else {
        return Ok(());
    };
    HOST.set(Host {
        key: saved.register(reg, ARCHIVE)?,
        read,
        native,
        digital,
        output,
    })
    .map_err(|_| RegistrationError::DuplicateId)
}

struct Pending {
    dimension: String,
    machine: Pos,
    incarnation: u64,
    face: u8,
    item: Stack,
    velocity: [f64; 3],
}

impl Pending {
    fn belongs(&self, dimension: &str, site: Pos) -> bool {
        self.dimension == dimension && self.machine == site
    }

    fn outlet(&self) -> Option<Pos> {
        network::neighbor(self.machine, self.face)
    }

    fn valid(&self) -> bool {
        !self.dimension.is_empty()
            && self.dimension.len() <= 256
            && self.incarnation != 0
            && self.outlet().is_some()
            && self.item.count == 1
            && self.item.id != ROCKET
            && self
                .velocity
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 1.0)
    }

    fn decode(row: &Value) -> Option<Self> {
        let Value::Compound(row) = row else {
            return None;
        };
        let (
            Value::String(dimension),
            Value::List(position),
            Value::Long(incarnation),
            Value::Byte(face),
            Value::Compound(item),
            Value::List(motion),
        ) = (
            row.get("dimension")?,
            row.get("machine")?,
            row.get("incarnation")?,
            row.get("face")?,
            row.get("item")?,
            row.get("motion")?,
        )
        else {
            return None;
        };
        let [Value::Int(x), Value::Int(y), Value::Int(z)] = position.as_slice() else {
            return None;
        };
        let [Value::Double(vx), Value::Double(vy), Value::Double(vz)] = motion.as_slice() else {
            return None;
        };
        let pending = Self {
            dimension: dimension.clone(),
            machine: Pos {
                x: *x,
                y: *y,
                z: *z,
            },
            incarnation: *incarnation as u64,
            face: u8::try_from(*face).ok()?,
            item: Stack::parse(&fastnbt::to_bytes(item).ok()?)?,
            velocity: [*vx, *vy, *vz],
        };
        pending.valid().then_some(pending)
    }

    fn encode(&self) -> Option<Value> {
        if !self.valid() {
            return None;
        }
        Some(Value::Compound(Compound::from([
            ("dimension".into(), Value::String(self.dimension.clone())),
            (
                "machine".into(),
                Value::List(
                    [self.machine.x, self.machine.y, self.machine.z]
                        .map(Value::Int)
                        .to_vec(),
                ),
            ),
            ("incarnation".into(), Value::Long(self.incarnation as i64)),
            ("face".into(), Value::Byte(self.face as i8)),
            (
                "item".into(),
                Value::Compound(fastnbt::from_bytes(&self.item.raw).ok()?),
            ),
            (
                "motion".into(),
                Value::List(self.velocity.map(Value::Double).to_vec()),
            ),
        ])))
    }
}

#[derive(Default)]
struct Queue(Vec<Pending>);

impl Queue {
    fn decode(raw: Option<&[u8]>) -> Option<Self> {
        let Some(raw) = raw else {
            return Some(Self::default());
        };
        if raw.len() > MAX_SAVED_DATA_BYTES {
            return None;
        }
        let fields: Compound = fastnbt::from_bytes(raw).ok()?;
        let (Some(Value::Int(1)), Some(Value::List(entries))) =
            (fields.get("version"), fields.get("drops"))
        else {
            return None;
        };
        if entries.len() > MAX_PENDING {
            return None;
        }
        let mut queue = Vec::<Pending>::with_capacity(entries.len());
        for row in entries {
            let pending = Pending::decode(row)?;
            if queue
                .iter()
                .any(|other| other.belongs(&pending.dimension, pending.machine))
            {
                return None;
            }
            queue.push(pending);
        }
        Some(Self(queue))
    }

    fn encode(&self) -> Option<Vec<u8>> {
        let bytes = fastnbt::to_bytes(&Compound::from([
            ("version".into(), Value::Int(1)),
            (
                "drops".into(),
                Value::List(
                    self.0
                        .iter()
                        .map(Pending::encode)
                        .collect::<Option<Vec<_>>>()?,
                ),
            ),
        ]))
        .ok()?;
        (self.0.len() <= MAX_PENDING && bytes.len() <= MAX_SAVED_DATA_BYTES).then_some(bytes)
    }
}

fn read(host: &Host, world: World<'_>) -> Option<(Option<Vec<u8>>, Queue)> {
    let before = host.read.read(world, host.key)?;
    let queue = Queue::decode(before.as_deref())?;
    Some((before, queue))
}

fn soon(dimension: &str) {
    if let Ok(mut dimensions) = SOON.lock() {
        dimensions.insert(dimension.to_owned());
    }
}

fn loaded(world: World<'_>, pos: Pos) -> bool {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state) && state[0] != UNLOADED_STATE
}

/// The archive is save-global; only the original destination dimension may
/// publish a receipt. It does not need the original machine to remain present.
pub(crate) fn tick(world: World<'_>, now: u64) {
    let (Some(host), Some(dimension)) = (HOST.get(), world.dimension_id()) else {
        return;
    };
    let requested = SOON
        .lock()
        .is_ok_and(|mut dimensions| dimensions.remove(dimension));
    if !requested && !now.is_multiple_of(20) {
        return;
    }
    let Some((Some(before), mut queue)) = read(host, world) else {
        return;
    };
    let length = queue.0.len();
    if length == 0 {
        return;
    }
    let start = (now / 20 % length as u64) as usize;
    let index = (0..length)
        .map(|offset| (start + offset) % length)
        .find(|&index| {
            let pending = &queue.0[index];
            pending.dimension == dimension && pending.outlet().is_some_and(|pos| loaded(world, pos))
        });
    let Some(index) = index else {
        return;
    };
    let pending = queue.0.remove(index);
    let (Some(outlet), Some(after)) = (pending.outlet(), queue.encode()) else {
        return;
    };
    let position = DispenseMotion::new(pending.machine, outlet, 0).position;
    // Every archive write is itself durable; the output operation compares
    // the persisted archive and records the absent publication UUID atomically.
    if host.output.spawn(
        world,
        position,
        pending.velocity,
        &pending.item.raw,
        host.key,
        &before,
        &after,
    ) && queue.0.iter().any(|pending| pending.dimension == dimension)
    {
        soon(dimension);
    }
}

enum Payment {
    Native {
        endpoint: Endpoint,
        state: u32,
        slot: u32,
        expected: Vec<u8>,
        raw: Vec<u8>,
    },
    Digital {
        site: Pos,
        before: EntitySnapshot,
        replacement: Vec<u8>,
        raw: Vec<u8>,
    },
}

impl Payment {
    fn item(&self) -> Option<Stack> {
        match self {
            Self::Native { raw, .. } | Self::Digital { raw, .. } => Stack::parse(raw),
        }
    }

    fn commit(
        self,
        host: &Host,
        world: World<'_>,
        site: Pos,
        machine: &EntitySnapshot,
        contact: &super::PlacementContact,
        archive: ArchiveEdit<'_>,
    ) -> bool {
        match self {
            Self::Native {
                endpoint,
                state,
                slot,
                expected,
                raw,
            } => host.native.compare_at(
                world,
                endpoint.pos,
                endpoint.face,
                slot,
                state,
                &expected,
                &raw,
                false,
                (site, machine),
                archive,
            ),
            Self::Digital {
                site: source,
                before,
                replacement,
                ..
            } => host.digital.compare_archive(
                world,
                &[
                    Participant {
                        position: site,
                        expected: machine,
                        replacement: &machine.nbt,
                    },
                    Participant {
                        position: contact.site,
                        expected: &contact.before,
                        replacement: &contact.before.nbt,
                    },
                    Participant {
                        position: source,
                        expected: &before,
                        replacement: &replacement,
                    },
                ],
                archive,
            ),
        }
    }
}

fn quote(
    api: Runtime,
    world: World<'_>,
    targets: &[Target],
    external: &[(Endpoint, External)],
    filter: &Stack,
) -> Option<Option<Payment>> {
    let [(endpoint, _)] = external else {
        return None;
    };
    let slots = ExternalSlots::open_readonly(api, world, *endpoint)?;
    for provider in transfer::providers(external, targets, false) {
        match provider {
            Provider::Physical(_, policy) => {
                let Some((_, change)) = slots.first_exact_debit(policy, filter)? else {
                    continue;
                };
                let Change::Slot {
                    endpoint,
                    state,
                    slot,
                    expected,
                    raw,
                    insert: false,
                    ..
                } = change
                else {
                    return None;
                };
                return Some(Some(Payment::Native {
                    endpoint,
                    state,
                    slot,
                    expected,
                    raw,
                }));
            }
            Provider::Digital(target) => {
                if target.policy.access == Access::Insert {
                    continue;
                }
                let Some(row) = target
                    .records(world)?
                    .into_iter()
                    .find(|row| row.count > 0 && row.sample.same_item(filter))
                else {
                    continue;
                };
                let item = Stack::parse(&row.sample.with_count(1)?)?;
                let (before, replacement, moved) = target.prepare_move(world, &item, 1, false)?;
                if moved.accepted != 1 || moved.stored != 1 {
                    return None;
                }
                return Some(Some(Payment::Digital {
                    site: target.site,
                    before,
                    replacement,
                    raw: item.raw,
                }));
            }
        }
    }
    Some(None)
}

fn prepare(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    (site, face): (Pos, u8),
    motion: &mut DispenseMotion,
    filter: &Stack,
) -> Option<bool> {
    let host = HOST.get()?;
    let dimension = world.dimension_id()?;
    let machine = world.entity_snapshot(site)?;
    let node = crate::blocks::node(api.content, machine.state)?;
    let config = Constructor::decode(&fastnbt::from_bytes(&machine.nbt).ok()?)?;
    if node.role != Role::Constructor
        || node.face != face
        || network::neighbor(site, face ^ 1) != Some(net.controller)
        || !config.drop_items
        || config.quota() != 1
        || !config.redstone.active(world.has_neighbor_signal(site))
        || !config
            .resources()
            .flatten()
            .any(|entry| matches!(entry, Filter::Item(item) if item.same_item(filter)))
        || net.external.len() != 1
        || !net.bridges.is_empty()
    {
        return None;
    }
    let outlet = network::neighbor(site, face)?;
    if !loaded(world, outlet) {
        return None;
    }
    let (before, mut queue) = read(host, world)?;
    if queue.0.len() >= MAX_PENDING || queue.0.iter().any(|p| p.belongs(dimension, site)) {
        return None;
    }
    let targets = crate::storage_policy::targets(api, world, net, false)?;
    if targets.is_empty() {
        return None;
    }
    let contacts = placement_contacts(api, world, net)?;
    let [contact] = contacts.as_slice() else {
        return None;
    };
    let mut state = [UNLOADED_STATE];
    if !world.read(&[contact.endpoint.pos], &mut state)
        || !api
            .content
            .describe_state(state[0])
            .is_some_and(|name| name.split('[').next() == Some("minecraft:barrel"))
    {
        return None;
    }
    let external = [(contact.endpoint, contact.policy.clone())];
    let payment = quote(api, world, &targets, &external, filter)??;
    let pending = Pending {
        dimension: dimension.to_owned(),
        machine: site,
        incarnation: machine.incarnation,
        face,
        item: payment.item()?,
        velocity: motion.next(),
    };
    if !pending.valid() {
        return None;
    }
    queue.0.push(pending);
    let replacement = queue.encode()?;
    let archive = ArchiveEdit {
        key: host.key,
        expected: before.as_deref(),
        replacement: &replacement,
    };
    if !payment.commit(host, world, site, &machine, contact, archive) {
        return Some(false);
    }
    soon(dimension);
    Some(true)
}

pub(super) fn supported(net: &Network, (site, face): (Pos, u8), quota: u32) -> bool {
    HOST.get().is_some()
        && quota == 1
        && net.external.len() == 1
        && net.bridges.is_empty()
        && network::neighbor(site, face ^ 1) == Some(net.controller)
        && !(net.drives.is_empty() && net.storage_blocks.is_empty())
}

pub(super) fn dispense(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    site: (Pos, u8),
    motion: &mut DispenseMotion,
    filter: &Stack,
    quota: u32,
) -> DropResult {
    if !supported(net, site, quota) || filter.id == ROCKET {
        return DropResult::Skipped;
    }
    if prepare(api, world, net, site, motion, filter) == Some(true) {
        DropResult::Success
    } else {
        // Unavailable or unsupported mixed roots keep the old refusal. Do
        // not turn an unproved mixed quote into a new autocrafting request.
        DropResult::Skipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(dimension: &str, incarnation: u64) -> Pending {
        Pending {
            dimension: dimension.into(),
            machine: Pos { x: 7, y: 90, z: -2 },
            incarnation,
            face: 3,
            item: Stack::of("minecraft:diamond").unwrap(),
            velocity: [0.05, 0.2, -0.25],
        }
    }

    #[test]
    fn paid_receipts_preserve_original_destination_and_reject_same_site_replay() {
        let same = Queue(vec![
            pending("minecraft:overworld", 1),
            pending("minecraft:overworld", 2),
        ]);
        assert!(Queue::decode(Some(&same.encode().unwrap())).is_none());
        let separate = Queue(vec![
            pending("minecraft:overworld", 1),
            pending("minecraft:the_nether", 2),
        ]);
        let saved = separate.encode().unwrap();
        let recovered = Queue::decode(Some(&saved)).unwrap();
        assert_eq!(recovered.0.len(), 2);
        let first = &recovered.0[0];
        let second = &recovered.0[1];
        assert_ne!(first.dimension, second.dimension);
        assert_eq!(first.incarnation, 1);
        assert_eq!(second.incarnation, 2);
        assert_eq!(first.outlet(), Some(Pos { x: 7, y: 90, z: -1 }));
        assert_eq!(first.velocity, [0.05, 0.2, -0.25]);
        assert_eq!(first.item.count, 1);
        assert_eq!(first.item.id, "minecraft:diamond");
    }
}

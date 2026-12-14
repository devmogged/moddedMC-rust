//! A chunkload upgrade retains its own cable's ticking chunk. A save-global
//! index is a bootstrap hint, not inventory authority: on cold start it loads
//! each indexed chunk, then the actual cable policy decides whether to keep it.
use crate::{
    Runtime, blocks, filter,
    receiver::{self, Address},
    topology::Role,
};
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    chunks::{self, ChunkTicket, ChunkTickets},
    content::{self, ContentEvent, World},
    saved_data::{self, Key, SavedData},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

type Compound = HashMap<String, Value>;

#[derive(Clone, Copy)]
pub struct Hooks {
    tickets: ChunkTickets,
    saved: SavedData,
}

#[derive(Clone, Copy)]
pub struct Registered {
    hooks: Hooks,
    key: Key,
}

impl Hooks {
    pub fn require() -> Result<Self, InterfaceUnavailable> {
        Ok(Self {
            tickets: chunks::require_tickets("storagenetwork")?,
            saved: saved_data::require()?,
        })
    }

    pub fn register(self, registry: &mut Registry<'_>) -> Result<Registered, RegistrationError> {
        Ok(Registered {
            hooks: self,
            key: self.saved.register(registry, "chunkload_sites")?,
        })
    }
}

#[derive(Default)]
struct Lease {
    own: Option<ChunkTicket>,
    master: Option<(Address, ChunkTicket)>,
}

#[derive(Default)]
struct Sites {
    leases: HashMap<Pos, Lease>,
    dirty: bool,
}

static SITES: LazyLock<Mutex<HashMap<String, Sites>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn decode_index(data: Option<&[u8]>) -> Option<Compound> {
    match data {
        Some(data) => fastnbt::from_bytes(data).ok(),
        None => Some(Compound::new()),
    }
}

fn positions(index: &Compound, dimension: &str) -> Option<HashSet<Pos>> {
    let Some(value) = index.get(dimension) else {
        return Some(HashSet::new());
    };
    let Value::List(rows) = value else {
        return None;
    };
    rows.iter()
        .map(|row| {
            let Value::IntArray(coords) = row else {
                return None;
            };
            let [x, y, z]: [i32; 3] = coords.as_ref().try_into().ok()?;
            Some(Pos { x, y, z })
        })
        .collect()
}

fn replace_dimension(index: &mut Compound, dimension: &str, positions: impl Iterator<Item = Pos>) {
    let mut rows: Vec<_> = positions.map(|p| [p.x, p.y, p.z]).collect();
    rows.sort_unstable();
    if rows.is_empty() {
        index.remove(dimension);
    } else {
        index.insert(
            dimension.to_owned(),
            Value::List(
                rows.into_iter()
                    .map(|p| Value::IntArray(IntArray::new(p.to_vec())))
                    .collect(),
            ),
        );
    }
}

impl Registered {
    fn initial(self, world: World<'_>, dimension: &str) -> Option<Sites> {
        let bytes = self.hooks.saved.read(&world, self.key);
        let index = decode_index(bytes.as_deref())?;
        Some(Sites {
            leases: positions(&index, dimension)?
                .into_iter()
                .map(|pos| (pos, Lease::default()))
                .collect(),
            dirty: false,
        })
    }

    fn persist(self, world: World<'_>, dimension: &str, sites: &mut Sites) {
        if !sites.dirty {
            return;
        }
        // Other dimensions may share this world-save archive. Preserve their hints.
        let raw = self.hooks.saved.read(&world, self.key);
        let Some(mut index) = decode_index(raw.as_deref()) else {
            return;
        };
        if positions(&index, dimension).is_none() {
            return;
        }
        replace_dimension(&mut index, dimension, sites.leases.keys().copied());
        if let Ok(bytes) = fastnbt::to_bytes(&index)
            && self.hooks.saved.write(&world, self.key, &bytes)
        {
            sites.dirty = false;
        }
    }
}

fn supports(role: Role) -> bool {
    matches!(
        role,
        Role::Import | Role::Export | Role::Process | Role::Receiver
    )
}

enum Retention {
    Release,
    Cable,
    Receiver(Address),
}

/// None is unknown (unloaded chunk or entity not yet published), never proof
/// that a saved upgrade disappeared.
fn desired(api: Runtime, world: World<'_>, pos: Pos) -> Option<Retention> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || state[0] == content::UNLOADED_STATE {
        return None;
    }
    let Some((block, _)) = blocks::kind(api.content, state[0]) else {
        return Some(Retention::Release);
    };
    if !supports(block.role) {
        return Some(Retention::Release);
    }
    let snapshot = world.entity_snapshot(pos)?;
    if block.role == Role::Receiver {
        return Some(
            if let Some(master) = receiver::master(&snapshot.nbt)
                && receiver::upgrade(&snapshot.nbt)?.is_some()
            {
                Retention::Receiver(master)
            } else {
                Retention::Release
            },
        );
    }
    Some(
        if filter::load(world, pos, block.id)?.has_upgrade(filter::Upgrade::Chunkload) {
            Retention::Cable
        } else {
            Retention::Release
        },
    )
}

fn reconcile(api: Runtime, world: World<'_>, dimension: &str, sites: &mut Sites, pos: Pos) {
    let desired = desired(api, world, pos);
    match &desired {
        Some(Retention::Release) => {
            if sites.leases.remove(&pos).is_some() {
                sites.dirty = true;
            }
            return;
        }
        Some(Retention::Cable | Retention::Receiver(_)) => {
            if let std::collections::hash_map::Entry::Vacant(entry) = sites.leases.entry(pos) {
                sites.dirty = true;
                entry.insert(Lease::default());
            }
        }
        None => {}
    }
    // For an unknown chunk, only a persisted bootstrap hint can request a ticket.
    let Some(lease) = sites.leases.get_mut(&pos) else {
        return;
    };
    let acquire = |dimension: &str, site: Pos| {
        api.chunkload.hooks.tickets.acquire(
            dimension,
            site.x.div_euclid(16),
            site.z.div_euclid(16),
            0,
            true,
        )
    };
    if lease.own.is_none() {
        lease.own = acquire(dimension, pos);
    }
    match desired {
        Some(Retention::Receiver(root))
            if lease.master.as_ref().is_none_or(|(old, _)| *old != root) =>
        {
            lease.master = acquire(&root.dimension, root.pos).map(|ticket| (root, ticket));
        }
        Some(Retention::Cable) => lease.master = None,
        _ => {}
    }
}

fn with_sites(api: Runtime, world: World<'_>, visit: impl FnOnce(&str, &mut Sites)) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(mut all) = SITES.lock() else { return };
    let sites = if let Some(existing) = all.get_mut(dimension) {
        existing
    } else {
        let Some(initial) = api.chunkload.initial(world, dimension) else {
            return;
        };
        all.entry(dimension.to_owned()).or_insert(initial)
    };
    visit(dimension, sites);
    api.chunkload.persist(world, dimension, sites);
}

/// Install/remove paths reconcile immediately, before a player can leave the area.
pub fn refresh(api: Runtime, world: World<'_>, pos: Pos) {
    with_sites(api, world, |dimension, sites| {
        reconcile(api, world, dimension, sites, pos)
    });
}

pub fn tick(api: Runtime, world: World<'_>, tick: u64, events: &[ContentEvent]) {
    if events.is_empty() && !tick.is_multiple_of(20) {
        return;
    }
    with_sites(api, world, |dimension, sites| {
        if events.is_empty() && (!tick.is_multiple_of(20) || sites.leases.is_empty()) {
            return;
        }
        let mut candidates = HashSet::new();
        for event in events {
            if event.reason != content::UNLOADED
                && (sites.leases.contains_key(&event.position)
                    || blocks::kind(api.content, event.state)
                        .is_some_and(|(def, _)| supports(def.role)))
            {
                candidates.insert(event.position);
            }
        }
        if tick.is_multiple_of(20) {
            candidates.extend(sites.leases.keys().copied());
        }
        for pos in candidates {
            reconcile(api, world, dimension, sites, pos);
        }
    });
}

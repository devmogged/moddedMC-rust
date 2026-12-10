//! A chunkload upgrade retains its own cable's ticking chunk. A save-global
//! index is a bootstrap hint, not inventory authority: on cold start it loads
//! each indexed chunk, then the actual cable policy decides whether to keep it.
use crate::{Runtime, blocks, filter, topology::Role};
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
struct Sites {
    leases: HashMap<Pos, Option<ChunkTicket>>,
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
                .map(|pos| (pos, None))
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
    matches!(role, Role::Import | Role::Export | Role::Process)
}

/// None is unknown (unloaded chunk or entity not yet published), never proof
/// that a saved upgrade disappeared.
fn desired(api: Runtime, world: World<'_>, pos: Pos) -> Option<bool> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || state[0] == content::UNLOADED_STATE {
        return None;
    }
    let Some((block, _)) = blocks::kind(api.content, state[0]) else {
        return Some(false);
    };
    if !supports(block.role) {
        return Some(false);
    }
    world.entity_snapshot(pos)?;
    Some(
        filter::load(world, pos, block.id)
            .is_some_and(|p| p.has_upgrade(filter::Upgrade::Chunkload)),
    )
}

fn reconcile(api: Runtime, world: World<'_>, dimension: &str, sites: &mut Sites, pos: Pos) {
    match desired(api, world, pos) {
        Some(false) => {
            if sites.leases.remove(&pos).is_some() {
                sites.dirty = true;
            }
            return;
        }
        Some(true) => {
            if let std::collections::hash_map::Entry::Vacant(entry) = sites.leases.entry(pos) {
                sites.dirty = true;
                entry.insert(None);
            }
        }
        None => {}
    }
    // For an unknown chunk, only a persisted bootstrap hint can request a ticket.
    if let Some(lease) = sites.leases.get_mut(&pos)
        && lease.is_none()
    {
        *lease = api.chunkload.hooks.tickets.acquire(
            dimension,
            pos.x.div_euclid(16),
            pos.z.div_euclid(16),
            0,
            true,
        );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_roundtrip_preserves_dimensions_and_signed_coordinates() {
        let a = Pos {
            x: -17,
            y: -64,
            z: 31,
        };
        let b = Pos {
            x: 2,
            y: 200,
            z: -1,
        };
        let mut index = Compound::new();
        replace_dimension(&mut index, "minecraft:overworld", [a].into_iter());
        replace_dimension(&mut index, "minecraft:the_nether", [b].into_iter());
        let raw = fastnbt::to_bytes(&index).unwrap();
        let mut restored = decode_index(Some(&raw)).unwrap();
        assert_eq!(
            positions(&restored, "minecraft:overworld"),
            Some(HashSet::from([a]))
        );
        assert_eq!(
            positions(&restored, "minecraft:the_nether"),
            Some(HashSet::from([b]))
        );
        replace_dimension(&mut restored, "minecraft:overworld", std::iter::empty());
        assert_eq!(
            positions(&restored, "minecraft:overworld"),
            Some(HashSet::new())
        );
        assert_eq!(
            positions(&restored, "minecraft:the_nether"),
            Some(HashSet::from([b]))
        );
        assert_eq!((a.x.div_euclid(16), b.z.div_euclid(16)), (-2, -1));
    }

    #[test]
    fn malformed_saved_hint_is_not_treated_as_an_empty_index() {
        assert!(decode_index(Some(b"bad")).is_none());
        let malformed = Compound::from([(
            "minecraft:overworld".into(),
            Value::List(vec![Value::IntArray(IntArray::new(vec![1, 2]))]),
        )]);
        assert!(positions(&malformed, "minecraft:overworld").is_none());
    }
}

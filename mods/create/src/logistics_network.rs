//! Save-global logistics membership, permissions and production promises.
use crate::{belt_inventory::with_count, filtering::same_item};
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        World,
        loaded_worlds::{self, LoadedWorlds},
    },
    entities::Entity,
    mobs::{self, Mobs, MobsExtension},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

pub(crate) type Frequency = [i32; 4];
static TABLE: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static WORLDS: OnceLock<LoadedWorlds> = OnceLock::new();
// The host key is shared across dimensions. Serialize read/modify/write operations.
// World IDs are callback-independent; cache each dimension separately and
// invalidate other dimension snapshots on a successful save-global write.
static ACCESS: LazyLock<Mutex<HashMap<usize, Data>>> = LazyLock::new(Mutex::default);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TABLE.set(saved_data::require()?);
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = MOBS.set(mobs);
    // Older hosts can still service local networks; remote links remain unavailable.
    if let Ok(worlds) = loaded_worlds::require() {
        let _ = WORLDS.set(worlds);
    }
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = TABLE
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(registry, "create_logistics")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn player_uuid(player: Entity<'_>) -> Option<Frequency> {
    let bytes = MOBS.get()?.uuid(player)?;
    Some(std::array::from_fn(|i| {
        i32::from_be_bytes(bytes[i * 4..i * 4 + 4].try_into().expect("four bytes"))
    }))
}

fn array(id: Frequency) -> IntArray {
    IntArray::new(id.to_vec())
}

fn overworld() -> String {
    "minecraft:overworld".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Link {
    #[serde(rename = "Pos")]
    pos: IntArray,
    #[serde(rename = "Dim", default = "overworld")]
    dimension: String,
}

impl Link {
    fn at(dimension: &str, pos: Pos) -> Self {
        Self {
            pos: IntArray::new(vec![pos.x, pos.y, pos.z]),
            dimension: dimension.into(),
        }
    }
}

/// Owned coordinate for a loaded-world operation. No world or container borrow
/// may escape the visitor, including when a remote dimension is visited.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Location {
    pub(crate) dimension: String,
    pub(crate) pos: Pos,
}

impl Location {
    pub(crate) fn local(world: World<'_>, pos: Pos) -> Option<Self> {
        Some(Self {
            dimension: world.dimension_id()?.into(),
            pos,
        })
    }

    pub(crate) fn visit<R>(
        &self,
        origin: World<'_>,
        f: impl for<'w> FnOnce(World<'w>, Pos) -> R,
    ) -> Option<R> {
        if origin.dimension_id() == Some(self.dimension.as_str()) {
            Some(f(origin, self.pos))
        } else {
            WORLDS
                .get()?
                .with_world(&self.dimension, |world| f(world, self.pos))
        }
    }

    pub(crate) fn at(&self, pos: Pos) -> Self {
        Self {
            dimension: self.dimension.clone(),
            pos,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PromisedStack {
    item_stack: Value,
    count: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Promise {
    ticks_existed: i32,
    promised_stack: PromisedStack,
    // Game time is persisted by the engine; do not age promises during downtime.
    #[serde(default)]
    issued_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Promises {
    #[serde(rename = "List", default)]
    list: Vec<Promise>,
}

impl Promises {
    fn unexpired(&self, item: &Value, now: i64, expiry: i64) -> (i32, bool) {
        let mut total = 0i32;
        let mut expired = false;
        for p in &self.list {
            if !same_item(&p.promised_stack.item_stack, item, true) {
                continue;
            }
            let age =
                i64::from(p.ticks_existed).saturating_add(now.saturating_sub(p.issued_at).max(0));
            if expiry >= 0 && age >= expiry {
                expired = true;
            } else {
                total = total.saturating_add(p.promised_stack.count.max(0));
            }
        }
        (total, expired)
    }
    pub(crate) fn expire(&mut self, item: &Value, now: i64, expiry: i64) -> i32 {
        let mut total = 0i32;
        self.list.retain(|p| {
            if !same_item(&p.promised_stack.item_stack, item, true) {
                return true;
            }
            let age =
                i64::from(p.ticks_existed).saturating_add(now.saturating_sub(p.issued_at).max(0));
            if expiry >= 0 && age >= expiry {
                return false;
            }
            total = total.saturating_add(p.promised_stack.count.max(0));
            true
        });
        total
    }

    pub(crate) fn arrive(&mut self, item: &Value, mut amount: i32) {
        for p in &mut self.list {
            if amount <= 0 {
                break;
            }
            if !same_item(&p.promised_stack.item_stack, item, true) {
                continue;
            }
            let consumed = amount.min(p.promised_stack.count.max(0));
            p.promised_stack.count -= consumed;
            amount -= consumed;
        }
        self.list.retain(|p| p.promised_stack.count > 0);
    }

    pub(crate) fn clear(&mut self, item: &Value) {
        self.list
            .retain(|p| !same_item(&p.promised_stack.item_stack, item, true));
    }

    pub(crate) fn add(&mut self, item: &Value, count: i32, now: i64) {
        if count > 0 {
            self.list.push(Promise {
                ticks_existed: 0,
                issued_at: now,
                promised_stack: PromisedStack {
                    item_stack: with_count(item, 1),
                    count,
                },
            });
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Network {
    #[serde(rename = "Id")]
    id: IntArray,
    #[serde(rename = "Promises", default)]
    promises: Promises,
    #[serde(rename = "Links", default)]
    links: Vec<Link>,
    #[serde(rename = "Owner", default, skip_serializing_if = "Option::is_none")]
    owner: Option<IntArray>,
    #[serde(rename = "Locked", default)]
    locked: bool,
}

impl Network {
    fn new(freq: Frequency) -> Self {
        Self {
            id: array(freq),
            promises: Promises::default(),
            links: Vec::new(),
            owner: None,
            locked: false,
        }
    }
    fn matches(&self, freq: Frequency) -> bool {
        self.id[..] == freq
    }
    fn administrate(&self, player: Option<Frequency>) -> bool {
        self.owner
            .as_ref()
            .is_none_or(|owner| player.is_some_and(|id| owner[..] == id))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Data {
    #[serde(rename = "LogisticsNetworks", default)]
    networks: Vec<Network>,
}

impl Data {
    fn find(&self, freq: Frequency) -> Option<&Network> {
        self.networks.iter().find(|n| n.matches(freq))
    }
    fn find_mut(&mut self, freq: Frequency) -> Option<&mut Network> {
        self.networks.iter_mut().find(|n| n.matches(freq))
    }
    fn add(&mut self, freq: Frequency, link: Link, owner: Option<Frequency>) {
        for n in &mut self.networks {
            if !n.matches(freq) {
                n.links.retain(|p| p != &link);
            }
        }
        self.networks
            .retain(|n| n.matches(freq) || !n.links.is_empty());
        if self.find(freq).is_none() {
            self.networks.push(Network::new(freq));
        }
        let n = self.find_mut(freq).expect("network inserted");
        if !n.links.contains(&link) {
            n.links.push(link);
        }
        if n.owner.is_none() {
            n.owner = owner.map(array);
        }
    }
    fn remove(&mut self, link: &Link) {
        for n in &mut self.networks {
            n.links.retain(|p| p != link);
        }
        self.networks.retain(|n| !n.links.is_empty());
    }
}

fn cached<'a>(world: World<'_>, cache: &'a mut HashMap<usize, Data>) -> Option<&'a Data> {
    let entry = match cache.entry(world.id()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            let data = match TABLE.get()?.read(&world, *KEY.get()?) {
                Some(bytes) => fastnbt::from_bytes(&bytes).ok()?,
                None => Data::default(),
            };
            entry.insert(data)
        }
    };
    Some(entry)
}
fn inspect<T>(world: World<'_>, f: impl FnOnce(&Data) -> T) -> Option<T> {
    let mut cache = ACCESS.lock().unwrap_or_else(PoisonError::into_inner);
    Some(f(cached(world, &mut cache)?))
}
fn access<T>(world: World<'_>, f: impl FnOnce(&mut Data) -> T) -> Option<T> {
    let mut cache = ACCESS.lock().unwrap_or_else(PoisonError::into_inner);
    let previous = cached(world, &mut cache)?;
    let mut data = previous.clone();
    let result = f(&mut data);
    if &data != previous {
        if !TABLE
            .get()?
            .write(&world, *KEY.get()?, &fastnbt::to_bytes(&data).ok()?)
        {
            return None;
        }
        cache.clear();
        cache.insert(world.id(), data);
    }
    Some(result)
}

pub(crate) fn reconcile(
    world: World<'_>,
    observed: &[(Pos, Frequency, Option<Frequency>)],
    removed: &[Pos],
) {
    let Some(dim) = world.dimension_id() else {
        return;
    };
    if observed.is_empty() && removed.is_empty() {
        return;
    }
    let _ = access(world, |data| {
        for &pos in removed {
            data.remove(&Link::at(dim, pos));
        }
        for &(pos, freq, owner) in observed {
            data.add(freq, Link::at(dim, pos), owner);
        }
    });
}

/// Locking is permission-only: the release allows existing automation to run.
pub(crate) fn may_interact(world: World<'_>, freq: Frequency, player: Entity<'_>) -> bool {
    let player = player_uuid(player);
    inspect(world, |d| {
        d.find(freq)
            .is_none_or(|n| !n.locked || n.administrate(player))
    })
    .unwrap_or(false)
}

pub(crate) fn lock_state(world: World<'_>, freq: Frequency, player: Entity<'_>) -> Option<bool> {
    let player = player_uuid(player);
    inspect(world, |d| {
        d.find(freq)
            .filter(|n| n.administrate(player))
            .map(|n| n.locked)
    })
    .flatten()
}

pub(crate) fn toggle_lock(world: World<'_>, freq: Frequency, player: Entity<'_>) -> Option<bool> {
    let player = player_uuid(player);
    access(world, |d| {
        let n = d.find_mut(freq)?;
        if !n.administrate(player) {
            return None;
        }
        n.locked = !n.locked;
        Some(n.locked)
    })
    .flatten()
}

/// Copy membership under the saved-data lock; callers must release it before
/// visiting any world's live blocks or containers.
pub(crate) fn links(world: World<'_>, freq: Frequency) -> Option<Vec<Location>> {
    inspect(world, |d| {
        d.find(freq).map_or_else(Vec::new, |n| {
            n.links
                .iter()
                .filter_map(|p| {
                    let [x, y, z] = <[i32; 3]>::try_from(&p.pos[..]).ok()?;
                    Some(Location {
                        dimension: p.dimension.clone(),
                        pos: Pos { x, y, z },
                    })
                })
                .collect()
        })
    })
}

pub(crate) fn promised(
    world: World<'_>,
    freq: Frequency,
    item: &Value,
    expiry: i64,
) -> Option<i32> {
    let now = world.game_time()?;
    let (amount, expired) = inspect(world, |d| {
        d.find(freq)
            .map_or((0, false), |n| n.promises.unexpired(item, now, expiry))
    })?;
    if !expired {
        return Some(amount);
    }
    access(world, |d| {
        d.find_mut(freq)
            .map_or(0, |n| n.promises.expire(item, now, expiry))
    })
}

pub(crate) fn exists(world: World<'_>, freq: Frequency) -> bool {
    inspect(world, |d| d.find(freq).is_some()).unwrap_or(false)
}

/// Force-clear only the requested exact item from the network's promises.
pub(crate) fn clear_promises(world: World<'_>, freq: Frequency, item: &Value) -> bool {
    access(world, |d| {
        if let Some(n) = d.find_mut(freq) {
            n.promises.clear(item);
        }
    })
    .is_some()
}

pub(crate) fn promise(world: World<'_>, freq: Frequency, item: &Value, count: i32) -> bool {
    let Some(now) = world.game_time() else {
        return false;
    };
    if count <= 0 {
        return false;
    }
    access(world, |d| {
        let Some(n) = d.find_mut(freq) else {
            return false;
        };
        n.promises.add(item, count, now);
        true
    })
    .unwrap_or(false)
}

pub(crate) fn arrived(world: World<'_>, freq: Frequency, item: &Value, amount: i32) {
    if amount <= 0 {
        return;
    }
    if !inspect(world, |d| {
        d.find(freq).is_some_and(|n| {
            n.promises
                .list
                .iter()
                .any(|p| same_item(&p.promised_stack.item_stack, item, true))
        })
    })
    .unwrap_or(false)
    {
        return;
    }
    let _ = access(world, |d| {
        if let Some(n) = d.find_mut(freq) {
            n.promises.arrive(item, amount);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn membership_retunes_without_leaking_owner_or_duplicating_positions() {
        let mut data = Data::default();
        let a = [1, 2, 3, 4];
        let b = [5, 6, 7, 8];
        let p = Link::at("minecraft:overworld", Pos { x: 1, y: 2, z: 3 });
        data.add(a, p.clone(), Some(a));
        data.add(a, p.clone(), Some(b));
        assert_eq!(data.find(a).unwrap().links.len(), 1);
        assert!(!data.find(a).unwrap().administrate(Some(b)));
        data.add(b, p.clone(), Some(b));
        assert!(data.find(a).is_none());
        assert!(data.find(b).unwrap().administrate(Some(b)));
        let bytes = fastnbt::to_bytes(&data).unwrap();
        assert_eq!(fastnbt::from_bytes::<Data>(&bytes).unwrap(), data);
        data.remove(&p);
        assert!(data.networks.is_empty());
    }
    #[test]
    fn promises_expire_and_reconcile_exact_components() {
        let item = fastnbt::nbt!({"id":"minecraft:stone","count":1i32});
        let other = fastnbt::nbt!({"id":"minecraft:stone","count":1i32,"components":{"minecraft:custom_data":{"test":1i32}}});
        let mut p = Promises::default();
        for stack in [&item, &other] {
            p.list.push(Promise {
                ticks_existed: 0,
                issued_at: 100,
                promised_stack: PromisedStack {
                    item_stack: stack.clone(),
                    count: 4,
                },
            });
        }
        p.arrive(&item, 3);
        assert_eq!(p.unexpired(&item, 199, 100), (1, false));
        assert_eq!(p.unexpired(&item, 200, 100), (0, true));
        assert_eq!(p.expire(&item, 199, 100), 1);
        assert_eq!(p.expire(&item, 200, 100), 0);
        assert_eq!(p.expire(&other, 1000, -1), 4);
    }
    #[test]
    fn force_clear_is_component_exact() {
        let item = fastnbt::nbt!({"id":"minecraft:stone","count":1i32});
        let other = fastnbt::nbt!({"id":"minecraft:stone","count":1i32,"components":{"minecraft:custom_data":{"test":1i32}}});
        let mut promises = Promises::default();
        promises.add(&item, 3, 100);
        promises.add(&item, 7, 200);
        promises.add(&other, 4, 200);
        promises.clear(&item);
        assert_eq!(promises.expire(&item, 300, -1), 0);
        assert_eq!(promises.expire(&other, 300, -1), 4);
    }
}

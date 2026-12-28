//! Refined Storage's item FE provider. Wireless batteries live in custom data;
//! Portable Grids and ordinary Controllers carry the typed block-entity payload.
use crate::release_scalar_components::{
    ENERGY, read_stack_energy, stack_custom_data_mut_energy as custom_mut, write_stack_energy,
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    entities::Entity,
    items::{self, ItemEnergyGauge},
    services::{
        self,
        item_energy::{self, Energy, Table},
    },
};
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{
        LazyLock, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

type Compound = HashMap<String, Value>;
const SESSION_KEY: &str = "refinedstorage:wireless_session";
const SERVICE: &str = "refinedstorage:item_energy";
const GRID: &str = "refinedstorage:wireless_grid";
const MONITOR: &str = "refinedstorage:wireless_autocrafting_monitor";
static HOST: OnceLock<services::Services> = OnceLock::new();
static CONFIG: OnceLock<Config> = OnceLock::new();
// Old stack markers survive a server restart, but the old session does not.
// Seed the sequence from process time so it cannot restart at the old menu ID.
static NONCE: LazyLock<AtomicU64> = LazyLock::new(|| {
    AtomicU64::new(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |v| v.as_nanos() as u64),
    )
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PortableEnergy {
    pub capacity: i64,
    pub open: i64,
    pub insert: i64,
    pub extract: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Config {
    grid: i64,
    monitor: i64,
    portable: PortableEnergy,
    costs: [i64; 6],
}
const DEFAULT: Config = Config {
    grid: 1000,
    monitor: 1000,
    portable: PortableEnergy {
        capacity: 1000,
        open: 5,
        insert: 5,
        extract: 5,
    },
    costs: [5; 6],
};

impl Config {
    fn parse(text: &str) -> Result<Self, String> {
        let root: toml::Value = toml::from_str(text).map_err(|e| e.to_string())?;
        let capacity = |section: &str| -> Result<i64, String> {
            let Some(section_value) = root.get(section) else {
                return Ok(1000);
            };
            let table = section_value
                .as_table()
                .ok_or_else(|| format!("{section} must be a table"))?;
            let Some(value) = table.get("energyCapacity") else {
                return Ok(1000);
            };
            value
                .as_integer()
                .map(|v| v.max(1))
                .ok_or_else(|| format!("{section}.energyCapacity must be a long"))
        };
        let usage = |section: &str, key: &str, default: i64| -> Result<i64, String> {
            let Some(value) = root.get(section).and_then(|section| section.get(key)) else {
                return Ok(default);
            };
            value
                .as_integer()
                .filter(|v| *v >= 0)
                .ok_or_else(|| format!("{section}.{key} must be a nonnegative long"))
        };
        let mut costs = DEFAULT.costs;
        for (i, (section, key)) in [
            ("wirelessGrid", "openEnergyUsage"),
            ("wirelessGrid", "extractEnergyUsage"),
            ("wirelessAutocraftingMonitor", "openEnergyUsage"),
            ("wirelessAutocraftingMonitor", "cancelEnergyUsage"),
            ("wirelessAutocraftingMonitor", "cancelAllEnergyUsage"),
            ("wirelessGrid", "insertEnergyUsage"),
        ]
        .into_iter()
        .enumerate()
        {
            costs[i] = usage(section, key, costs[i])?;
        }
        Ok(Self {
            grid: capacity("wirelessGrid")?,
            monitor: capacity("wirelessAutocraftingMonitor")?,
            portable: PortableEnergy {
                capacity: capacity("portableGrid")?,
                open: usage("portableGrid", "openEnergyUsage", DEFAULT.portable.open)?,
                insert: usage("portableGrid", "insertEnergyUsage", DEFAULT.portable.insert)?,
                extract: usage(
                    "portableGrid",
                    "extractEnergyUsage",
                    DEFAULT.portable.extract,
                )?,
            },
            costs,
        })
    }

    fn capacity(self, id: &str) -> Option<i64> {
        match id {
            GRID => Some(self.grid),
            MONITOR => Some(self.monitor),
            _ => None,
        }
    }

    fn gauge_profiles(
        self,
        required: bool,
    ) -> Option<[(&'static str, ItemEnergyGauge<'static>); 2]> {
        required.then_some(
            [(GRID, self.grid), (MONITOR, self.monitor)].map(|(id, capacity)| {
                (
                    id,
                    ItemEnergyGauge {
                        data_key: ENERGY,
                        capacity,
                        tooltip_key: "",
                    },
                )
            }),
        )
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    CONFIG.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("refinedstorage.toml");
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text).unwrap_or_else(|error| {
                moddedmc_api::warn(&format!(
                    "refinedstorage: invalid item energy settings: {error}"
                ));
                DEFAULT
            }),
            Err(_) => DEFAULT,
        }
    });
    Ok(())
}

static TABLE: Table = Table {
    size: size_of::<Table>(),
    inspect,
    transfer,
};
pub fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime table implementing the documented v1 contract.
    unsafe {
        host.publish(
            reg,
            SERVICE,
            item_energy::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

/// Presentation only: these two already staged ordinary wireless items use
/// the same typed long and capacities as the existing battery provider.
pub fn register_gauges(
    reg: &mut Registry<'_>,
    host: items::Items,
) -> Result<(), RegistrationError> {
    let Some(profiles) = config().gauge_profiles(crate::energy::required()) else {
        return Ok(());
    };
    // The presentation tail is optional on otherwise compatible older hosts.
    // Keep ordinary item admission and every energy transaction unchanged.
    if host.require_item_energy_gauge().is_err() {
        return Ok(());
    }
    for (id, profile) in profiles {
        host.item_energy_gauge(reg, id, &profile)?;
    }
    Ok(())
}

fn compound(value: Option<&Value>) -> Option<Option<&Compound>> {
    match value {
        None => Some(None),
        Some(Value::Compound(value)) => Some(Some(value)),
        _ => None,
    }
}

fn decode(bytes: &[u8], config: Config) -> Option<(Compound, i64, i64)> {
    if bytes.is_empty() || bytes.len() > abi::MAX_STACK_BYTES {
        return None;
    }
    decode_wireless(fastnbt::from_bytes(bytes).ok()?, config)
}

fn decode_wireless(root: Compound, config: Config) -> Option<(Compound, i64, i64)> {
    if !matches!(root.get("count"), Some(Value::Int(1))) {
        return None;
    }
    let Value::String(id) = root.get("id")? else {
        return None;
    };
    let capacity = config.capacity(id)?;
    let stored = read_stack_energy(&root)?.unwrap_or(0).clamp(0, capacity);
    Some((root, stored, capacity))
}

fn set_stored(root: &mut Compound, stored: i64) -> Option<()> {
    write_stack_energy(root, stored)?;
    Some(())
}

fn config() -> Config {
    *CONFIG.get().unwrap_or(&DEFAULT)
}

pub(crate) fn portable_energy() -> PortableEnergy {
    config().portable
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Remote {
    pub slot: u32,
    pub nonce: i64,
    pub anchor: Option<Pos>,
    pub foreign: Option<crate::bridge::WorldKey>,
}

impl Remote {
    pub fn new(slot: u32, anchor: Option<Pos>, foreign: Option<crate::bridge::WorldKey>) -> Self {
        Self {
            slot,
            nonce: NONCE.fetch_add(1, Ordering::Relaxed) as i64,
            anchor,
            foreign,
        }
    }

    /// The host validates a managed menu synchronously before the detached
    /// item-use stack is written back to the live player slot. Authorize only
    /// that one opening validation; actions always compare the live slot.
    pub fn opening<T>(self, active: bool, call: impl FnOnce() -> T) -> T {
        OPENING.with(|current| {
            struct Restore<'a>(&'a Cell<Option<(Remote, bool)>>, Option<(Remote, bool)>);
            impl Drop for Restore<'_> {
                fn drop(&mut self) {
                    self.0.set(self.1);
                }
            }
            let _restore = Restore(current, current.replace(Some((self, active))));
            call()
        })
    }

    pub fn is_opening(self) -> bool {
        self.opening_active().is_some()
    }

    pub fn opening_active(self) -> Option<bool> {
        OPENING.with(|current| {
            current
                .get()
                .filter(|(remote, _)| *remote == self)
                .map(|(_, active)| active)
        })
    }
}

thread_local! {
    static OPENING: Cell<Option<(Remote, bool)>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
pub enum Cost {
    Extract,
    Cancel,
    CancelAll,
    Insert,
}

pub struct Charge {
    pub slot: u32,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

impl Charge {
    pub(super) fn spent_energy(&self) -> bool {
        let config = config();
        decode(&self.before, config)
            .zip(decode(&self.after, config))
            .is_some_and(|((_, before, _), (_, after, _))| before > after)
    }
}

fn creative(id: &str) -> bool {
    matches!(
        id,
        "refinedstorage:creative_wireless_grid"
            | "refinedstorage:creative_wireless_autocrafting_monitor"
    )
}

/// A rebind invalidates all prior menu tokens but keeps the battery and other
/// components. This replaces only the mod's own two custom-data entries.
pub fn rebind(raw: &[u8], binding: &[u8]) -> Option<Vec<u8>> {
    let mut root: Compound = fastnbt::from_bytes(raw).ok()?;
    let custom = custom_mut(&mut root)?;
    custom.remove(SESSION_KEY);
    custom.insert(
        "moddedmc:data".into(),
        Value::ByteArray(ByteArray::new(binding.iter().map(|v| *v as i8).collect())),
    );
    let bytes = fastnbt::to_bytes(&root).ok()?;
    (bytes.len() <= abi::MAX_STACK_BYTES).then_some(bytes)
}

/// Mark the exact physical item that opened a menu and debit its open cost once.
pub fn begin(raw: &[u8], id: &str, remote: Remote) -> Option<Vec<u8>> {
    let mut root = if creative(id) {
        let root: Compound = fastnbt::from_bytes(raw).ok()?;
        if root.get("id") != Some(&Value::String(id.into()))
            || root.get("count") != Some(&Value::Int(1))
        {
            return None;
        }
        root
    } else {
        let (mut root, stored, _) = decode(raw, config())?;
        // Both released wireless screens can open while discharged.
        if root.get("id") != Some(&Value::String(id.into())) {
            return None;
        }
        let cost = config().costs[if id == GRID { 0 } else { 2 }];
        set_stored(&mut root, stored.saturating_sub(cost).max(0))?;
        root
    };
    custom_mut(&mut root)?.insert(SESSION_KEY.into(), Value::Long(remote.nonce));
    let bytes = fastnbt::to_bytes(&root).ok()?;
    (bytes.len() <= abi::MAX_STACK_BYTES).then_some(bytes)
}

pub fn active(raw: &[u8], id: &str, required: bool) -> bool {
    !required || creative(id) || decode(raw, config()).is_some_and(|(_, stored, _)| stored > 0)
}

/// Validate the original physical slot, binding, per-open identity and charge.
/// The returned preimage can participate in the same transaction as a Grid withdrawal.
pub fn charge(
    entity: Entity<'_>,
    remote: Remote,
    id: &str,
    dimension: &str,
    site: Pos,
    required: bool,
    cost: Option<Cost>,
) -> Option<Charge> {
    let before = entity.player_inventory_stack(remote.slot)?;
    charge_bytes(before, remote, id, dimension, site, required, cost)
}

fn charge_bytes(
    before: Vec<u8>,
    remote: Remote,
    id: &str,
    dimension: &str,
    site: Pos,
    required: bool,
    cost: Option<Cost>,
) -> Option<Charge> {
    let mut root: Compound = fastnbt::from_bytes(&before).ok()?;
    if root.get("id") != Some(&Value::String(id.into()))
        || root.get("count") != Some(&Value::Int(1))
    {
        return None;
    }
    let components = compound(root.get("components"))??;
    let custom = compound(components.get("minecraft:custom_data"))??;
    if custom.get(SESSION_KEY) != Some(&Value::Long(remote.nonce)) {
        return None;
    }
    let Value::ByteArray(binding) = custom.get("moddedmc:data")? else {
        return None;
    };
    let binding: Vec<u8> = binding.iter().map(|b| *b as u8).collect();
    let (bound_dimension, bound_site) = crate::wireless::bound(&binding)?;
    if !remote
        .foreign
        .map_or(bound_dimension == dimension, |expected| {
            expected.matches(&bound_dimension)
        })
        || bound_site != remote.anchor.unwrap_or(site)
    {
        return None;
    }
    let after = if creative(id) {
        before.clone()
    } else {
        let (_, stored, _) = decode(&before, config())?;
        if required && stored == 0 {
            return None;
        }
        if let Some(cost) = cost {
            let amount = config().costs[match cost {
                Cost::Extract => 1,
                Cost::Cancel => 3,
                Cost::CancelAll => 4,
                Cost::Insert => 5,
            }];
            set_stored(&mut root, stored.saturating_sub(amount).max(0))?;
            fastnbt::to_bytes(&root).ok()?
        } else {
            before.clone()
        }
    };
    Some(Charge {
        slot: remote.slot,
        before,
        after,
    })
}

struct ServiceItem {
    root: Compound,
    stored: i64,
    capacity: i32,
    block_type: Option<&'static str>,
}

impl ServiceItem {
    fn read(raw: &[u8], config: Config) -> Option<Self> {
        let root: Compound = fastnbt::from_bytes(raw).ok()?;
        let Value::String(id) = root.get("id")? else {
            return None;
        };
        if root.get("count") != Some(&Value::Int(1)) {
            return None;
        }
        let block_type = if id == crate::portable_grid::NORMAL {
            Some((crate::portable_grid::NORMAL, config.portable.capacity))
        } else if crate::colors::base_name(id) == Some("controller") {
            Some(("refinedstorage:controller", crate::energy::capacity()))
        } else {
            None
        };
        let (root, stored, capacity) = if let Some((kind, capacity)) = block_type {
            let stored = crate::energy::block_item_charge(&root, kind, capacity)?;
            (root, stored, capacity)
        } else {
            decode_wireless(root, config)?
        };
        // The ABI uses i32. A larger server config remains available to its
        // internal i64 Portable Grid handlers, not truncated for other mods.
        Some(Self {
            root,
            stored,
            capacity: i32::try_from(capacity).ok()?,
            block_type: block_type.map(|(kind, _)| kind),
        })
    }

    fn accepted(&self, amount: i32, receive: bool) -> i32 {
        // 3.2.1 Fabric EnergyStorageAdapter.extract returns zero, even for
        // internally drainable Portable Grids and ordinary Controllers.
        if !receive {
            return 0;
        }
        let available = i64::from(self.capacity) - self.stored;
        i64::from(amount.max(0)).min(available) as i32
    }

    fn updated(mut self, accepted: i32, receive: bool) -> Option<Vec<u8>> {
        if accepted <= 0 || self.accepted(accepted, receive) != accepted {
            return None;
        }
        let stored = self.stored + i64::from(accepted);
        if let Some(kind) = self.block_type {
            crate::energy::set_block_item_charge(&mut self.root, kind, stored)?;
        } else {
            set_stored(&mut self.root, stored)?;
        }
        let after = fastnbt::to_bytes(&self.root).ok()?;
        (after.len() <= abi::MAX_STACK_BYTES).then_some(after)
    }
}

unsafe extern "C" fn inspect(raw: abi::Str, out: *mut Energy) -> bool {
    if raw.len > abi::MAX_STACK_BYTES || raw.len == 0 || out.is_null() {
        return false;
    }
    std::panic::catch_unwind(|| {
        // SAFETY: the caller lends a bounded stack descriptor for this synchronous call.
        let Some(item) = ServiceItem::read(unsafe { raw.bytes() }, config()) else {
            return false;
        };
        // SAFETY: the caller lends a non-null Energy output for this call.
        unsafe {
            out.write(Energy {
                stored: item.stored as i32,
                capacity: item.capacity,
                can_receive: true,
                can_extract: false,
            })
        };
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn transfer(
    raw: abi::Str,
    amount: i32,
    receive: bool,
    simulate: bool,
    sink: abi::Sink,
) -> i32 {
    if amount <= 0 || raw.len == 0 || raw.len > abi::MAX_STACK_BYTES {
        return 0;
    }
    std::panic::catch_unwind(|| {
        // SAFETY: the caller lends a bounded stack descriptor for this synchronous call.
        let Some(item) = ServiceItem::read(unsafe { raw.bytes() }, config()) else {
            return 0;
        };
        let accepted = item.accepted(amount, receive);
        if accepted > 0 && !simulate {
            let Some(after) = item.updated(accepted, receive) else {
                return 0;
            };
            // SAFETY: the caller supplies a synchronous sink; the bytes live through put.
            unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&after)) };
        }
        accepted
    })
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_native_wireless_energy_preserves_whole_stack_and_legacy_admission() {
        fn legacy_decode(root: Compound, config: Config) -> Option<(Compound, i64, i64)> {
            if root.get("count") != Some(&Value::Int(1)) {
                return None;
            }
            let Value::String(id) = root.get("id")? else {
                return None;
            };
            let capacity = config.capacity(id)?;
            let components = compound(root.get("components"))?;
            let custom = compound(components.and_then(|c| c.get("minecraft:custom_data")))?;
            let stored = match custom.and_then(|data| data.get(ENERGY)) {
                None => 0,
                Some(Value::Long(value)) => (*value).clamp(0, capacity),
                _ => return None,
            };
            Some((root, stored, capacity))
        }

        fn legacy_custom_mut(root: &mut Compound) -> Option<&mut Compound> {
            let Value::Compound(parts) = root
                .entry("components".into())
                .or_insert_with(|| Value::Compound(Compound::new()))
            else {
                return None;
            };
            let Value::Compound(data) = parts
                .entry("minecraft:custom_data".into())
                .or_insert_with(|| Value::Compound(Compound::new()))
            else {
                return None;
            };
            Some(data)
        }

        let Value::Compound(base) = fastnbt::nbt!({
            "id": "refinedstorage:wireless_grid", "count": 1i32, "future_root": 7i32,
            "components": {
                "minecraft:damage": 9i32, "!minecraft:custom_data": {},
                "minecraft:custom_data": {"refinedstorage:energy": 97i64, "owner": 5i32}
            }
        }) else {
            unreachable!()
        };
        let mut cases = vec![base.clone()];
        for value in [
            None,
            Some(Value::Long(-7)),
            Some(Value::Long(i64::MAX)),
            Some(Value::Int(97)),
        ] {
            let mut root = base.clone();
            let Some(Value::Compound(parts)) = root.get_mut("components") else {
                unreachable!()
            };
            let Some(Value::Compound(data)) = parts.get_mut("minecraft:custom_data") else {
                unreachable!()
            };
            if let Some(value) = value {
                data.insert(ENERGY.into(), value);
            } else {
                data.remove(ENERGY);
            }
            cases.push(root);
        }
        for value in [None, Some(Value::Byte(1))] {
            let mut root = base.clone();
            let Some(Value::Compound(parts)) = root.get_mut("components") else {
                unreachable!()
            };
            if let Some(value) = value {
                parts.insert("minecraft:custom_data".into(), value);
            } else {
                parts.remove("minecraft:custom_data");
            }
            cases.push(root);
        }
        for value in [None, Some(Value::Int(0))] {
            let mut root = base.clone();
            if let Some(value) = value {
                root.insert("components".into(), value);
            } else {
                root.remove("components");
            }
            cases.push(root);
        }
        for (key, value) in [
            ("count", Value::Int(2)),
            ("count", Value::Byte(1)),
            ("id", Value::String(MONITOR.into())),
            ("id", Value::String("minecraft:stick".into())),
            ("id", Value::Int(1)),
        ] {
            let mut root = base.clone();
            root.insert(key.into(), value);
            cases.push(root);
        }
        let large = Config::parse(
            "[wirelessGrid]\nenergyCapacity = 9223372036854775807\n\
             [wirelessAutocraftingMonitor]\nenergyCapacity = 17\n",
        )
        .unwrap();
        for root in cases {
            for config in [DEFAULT, large] {
                assert_eq!(
                    decode_wireless(root.clone(), config),
                    legacy_decode(root.clone(), config)
                );
            }
            for stored in [0, 4_500_000_000, i64::MAX] {
                let mut expected = root.clone();
                let old = legacy_custom_mut(&mut expected).map(|data| {
                    data.insert(ENERGY.into(), Value::Long(stored));
                });
                let mut actual = root.clone();
                assert_eq!(set_stored(&mut actual, stored), old);
                assert_eq!(actual, expected);
                // Rebind/begin also use the same returned compound, without changing
                // the retained removed-component marker or unrelated nested payload.
                let old = legacy_custom_mut(&mut expected)
                    .map(|data| data.insert(SESSION_KEY.into(), Value::Long(73)));
                let new = custom_mut(&mut actual)
                    .map(|data| data.insert(SESSION_KEY.into(), Value::Long(73)));
                assert_eq!(new, old);
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn wireless_gauges_use_only_the_two_ordinary_items_and_exact_long_capacities() {
        let config = Config::parse(
            "[wirelessGrid]\nenergyCapacity = 9000000000\n\
             [wirelessAutocraftingMonitor]\nenergyCapacity = 9223372036854775807\n",
        )
        .unwrap();
        let rows = |config: Config| {
            config
                .gauge_profiles(true)
                .unwrap()
                .map(|(id, gauge)| (id, gauge.data_key, gauge.capacity, gauge.tooltip_key))
        };
        assert_eq!(
            rows(DEFAULT),
            [
                (
                    "refinedstorage:wireless_grid",
                    "refinedstorage:energy",
                    1000,
                    ""
                ),
                (
                    "refinedstorage:wireless_autocrafting_monitor",
                    "refinedstorage:energy",
                    1000,
                    "",
                ),
            ]
        );
        assert_eq!(
            rows(config),
            [
                (
                    "refinedstorage:wireless_grid",
                    "refinedstorage:energy",
                    9_000_000_000,
                    "",
                ),
                (
                    "refinedstorage:wireless_autocrafting_monitor",
                    "refinedstorage:energy",
                    i64::MAX,
                    "",
                ),
            ]
        );
        // The caller's existing requireEnergy policy disables every profile.
        assert!(config.gauge_profiles(false).is_none());

        for ((id, gauge), amount) in config
            .gauge_profiles(true)
            .unwrap()
            .into_iter()
            .zip([4_500_000_000, i64::MAX])
        {
            let mut root = Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ]);
            // Read precisely the existing authoritative custom data, not an
            // i32/clamped service projection or a new presentation-only value.
            set_stored(&mut root, amount).unwrap();
            let (untouched, stored, capacity) = decode_wireless(root.clone(), config).unwrap();
            assert_eq!(untouched, root);
            assert_eq!(stored, amount);
            assert_eq!(capacity, gauge.capacity);
        }
    }

    #[test]
    fn a_colored_controller_accepts_its_last_fe_without_offering_its_stored_balance() {
        let color = fastnbt::nbt!({
            "id":"refinedstorage:red_controller","count":1i32,
            "components":{
                "minecraft:custom_data":{"owner":42i32},
                "minecraft:block_entity_data":{"id":"refinedstorage:controller","stored":997i64,"marker":59i32}
            }
        });
        let bytes = fastnbt::to_bytes(&color).unwrap();
        let item =
            ServiceItem::read(&bytes, DEFAULT).expect("release registers colored Controllers");
        assert_eq!(item.stored, 997);
        assert_eq!(item.accepted(40, true), 3);
        assert_eq!(item.accepted(5, false), 0);
        let after: Value = fastnbt::from_bytes(&item.updated(3, true).unwrap()).unwrap();
        let mut expected = color.clone();
        let Value::Compound(root) = &mut expected else {
            unreachable!()
        };
        let Some(Value::Compound(parts)) = root.get_mut("components") else {
            unreachable!()
        };
        let Some(Value::Compound(data)) = parts.get_mut("minecraft:block_entity_data") else {
            unreachable!()
        };
        data.insert("stored".into(), Value::Long(1000));
        assert_eq!(after, Value::Compound(root.clone()));
        root.insert(
            "id".into(),
            Value::String("refinedstorage:creative_controller".into()),
        );
        assert!(ServiceItem::read(&fastnbt::to_bytes(&expected).unwrap(), DEFAULT).is_none());
    }

    #[test]
    fn portable_charge_uses_its_own_capacity_and_preserves_the_disk_payload() {
        let config = Config::parse(
            "[wirelessGrid]\nenergyCapacity = 900\n[portableGrid]\nenergyCapacity = 79\n\
             openEnergyUsage = 3\ninsertEnergyUsage = 7\nextractEnergyUsage = 11\n",
        )
        .unwrap();
        assert_eq!(config.grid, 900);
        assert_eq!(
            config.portable,
            PortableEnergy {
                capacity: 79,
                open: 3,
                insert: 7,
                extract: 11
            }
        );

        let mut grid = Compound::from([
            (
                "id".into(),
                Value::String(crate::portable_grid::NORMAL.into()),
            ),
            ("count".into(), Value::Int(1)),
        ]);
        crate::energy::set_block_item_charge(&mut grid, crate::portable_grid::NORMAL, 73).unwrap();
        let Some(Value::Compound(components)) = grid.get_mut("components") else {
            panic!("missing portable components");
        };
        let Some(Value::Compound(data)) = components.get_mut("minecraft:block_entity_data") else {
            panic!("missing portable carrier");
        };
        let original_fields = [
            (
                "inv".to_owned(),
                Value::Compound(Compound::from([
                    (
                        "id".into(),
                        Value::String("refinedstorage:1k_storage_disk".into()),
                    ),
                    ("count".into(), Value::Int(1)),
                ])),
            ),
            ("rm".to_owned(), Value::Int(1)),
            ("futureComponent".to_owned(), Value::Byte(74)),
        ];
        data.extend(original_fields.iter().cloned());

        let before = fastnbt::to_bytes(&grid).unwrap();
        let item = ServiceItem::read(&before, config).unwrap();
        assert_eq!(item.accepted(50, true), 6);
        let updated = item.updated(6, true).unwrap();
        let item = ServiceItem::read(&updated, config).unwrap();
        assert_eq!(item.stored, 79);
        assert_eq!(item.accepted(1, true), 0);
        assert_eq!(item.accepted(100, false), 0);
        let Some(Value::Compound(components)) = item.root.get("components") else {
            panic!("missing charged components");
        };
        let Some(Value::Compound(data)) = components.get("minecraft:block_entity_data") else {
            panic!("missing charged carrier");
        };
        for (key, value) in &original_fields {
            assert_eq!(data.get(key), Some(value));
        }
        assert_eq!(item.accepted(79, false), 0);
        assert!(item.updated(79, false).is_none());

        grid.insert(
            "id".into(),
            Value::String("refinedstorage:creative_portable_grid".into()),
        );
        assert!(ServiceItem::read(&fastnbt::to_bytes(&grid).unwrap(), config).is_none());
    }
}

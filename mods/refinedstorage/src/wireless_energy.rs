//! Fabric's ordinary wireless item FE storage. Keep the energy in its own
//! saved custom-data field so rebinding never destroys the battery.
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    entities::Entity,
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
const ENERGY_KEY: &str = "refinedstorage:energy";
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
struct Config {
    grid: i64,
    monitor: i64,
    costs: [i64; 6],
}
const DEFAULT: Config = Config {
    grid: 1000,
    monitor: 1000,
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
            if let Some(value) = root.get(section).and_then(|section| section.get(key)) {
                costs[i] = value
                    .as_integer()
                    .filter(|v| *v >= 0)
                    .ok_or_else(|| format!("{section}.{key} must be a nonnegative long"))?;
            }
        }
        Ok(Self {
            grid: capacity("wirelessGrid")?,
            monitor: capacity("wirelessAutocraftingMonitor")?,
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
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    CONFIG.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("refinedstorage.toml");
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text).unwrap_or_else(|error| {
                moddedmc_api::warn(&format!(
                    "refinedstorage: invalid wireless capacity: {error}"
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
    let root: Compound = fastnbt::from_bytes(bytes).ok()?;
    if !matches!(root.get("count"), Some(Value::Int(1))) {
        return None;
    }
    let Value::String(id) = root.get("id")? else {
        return None;
    };
    let capacity = config.capacity(id)?;
    let components = compound(root.get("components"))?;
    let custom = compound(components.and_then(|c| c.get("minecraft:custom_data")))?;
    let stored = match custom.and_then(|c| c.get(ENERGY_KEY)) {
        None => 0,
        Some(Value::Long(value)) => (*value).clamp(0, capacity),
        _ => return None,
    };
    Some((root, stored, capacity))
}

fn custom_mut(root: &mut Compound) -> Option<&mut Compound> {
    let Value::Compound(components) = root
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    Some(custom)
}

fn set_stored(root: &mut Compound, stored: i64) -> Option<()> {
    custom_mut(root)?.insert(ENERGY_KEY.into(), Value::Long(stored));
    Some(())
}

fn config() -> Config {
    *CONFIG.get().unwrap_or(&DEFAULT)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Remote {
    pub slot: u32,
    pub nonce: i64,
}

impl Remote {
    pub fn new(slot: u32) -> Self {
        Self {
            slot,
            nonce: NONCE.fetch_add(1, Ordering::Relaxed) as i64,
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
pub fn begin(raw: &[u8], id: &str, remote: Remote, required: bool) -> Option<Vec<u8>> {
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
        // The release's Monitor opens even when discharged, displaying an inactive view.
        if root.get("id") != Some(&Value::String(id.into()))
            || (required && stored == 0 && id != MONITOR)
        {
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
    if bound_dimension != dimension || bound_site != site {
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

unsafe extern "C" fn inspect(raw: abi::Str, out: *mut Energy) -> bool {
    if raw.len > abi::MAX_STACK_BYTES || raw.len == 0 || out.is_null() {
        return false;
    }
    std::panic::catch_unwind(|| {
        let Some((_, stored, capacity)) = decode(unsafe { raw.bytes() }, config()) else {
            return false;
        };
        // The shared v1 API uses i32; never truncate a configured long capacity.
        let Ok(capacity) = i32::try_from(capacity) else {
            return false;
        };
        unsafe {
            out.write(Energy {
                stored: stored as i32,
                capacity,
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
    if !receive || amount <= 0 || raw.len == 0 || raw.len > abi::MAX_STACK_BYTES {
        return 0;
    }
    std::panic::catch_unwind(|| {
        let Some((mut root, stored, capacity)) = decode(unsafe { raw.bytes() }, config()) else {
            return 0;
        };
        if i32::try_from(capacity).is_err() {
            return 0;
        }
        let accepted = i64::from(amount).min(capacity - stored);
        if accepted > 0 && !simulate {
            if set_stored(&mut root, stored + accepted).is_none() {
                return 0;
            }
            let Ok(after) = fastnbt::to_bytes(&root) else {
                return 0;
            };
            if after.len() > abi::MAX_STACK_BYTES {
                return 0;
            }
            unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&after)) };
        }
        accepted as i32
    })
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_preserves_binding_and_unrelated_components_and_rejects_foreign_items() {
        let mut root = Compound::from([
            ("id".into(), Value::String(GRID.into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([
                    (
                        "minecraft:custom_name".into(),
                        Value::String("Remote".into()),
                    ),
                    (
                        "minecraft:custom_data".into(),
                        Value::Compound(Compound::from([(
                            "moddedmc:data".into(),
                            Value::ByteArray(ByteArray::new(vec![1, 2, 3])),
                        )])),
                    ),
                ])),
            ),
        ]);
        let before = root.clone();
        assert_eq!(
            decode(&fastnbt::to_bytes(&root).unwrap(), DEFAULT)
                .unwrap()
                .1,
            0
        );
        set_stored(&mut root, 995).unwrap();
        assert_eq!(
            decode(&fastnbt::to_bytes(&root).unwrap(), DEFAULT)
                .unwrap()
                .1,
            995
        );
        let Value::Compound(parts) = root.get_mut("components").unwrap() else {
            unreachable!()
        };
        let Value::Compound(custom) = parts.get_mut("minecraft:custom_data").unwrap() else {
            unreachable!()
        };
        custom.remove(ENERGY_KEY);
        assert_eq!(root, before);
        root.insert(
            "id".into(),
            Value::String("refinedstorage:creative_wireless_grid".into()),
        );
        assert!(decode(&fastnbt::to_bytes(&root).unwrap(), DEFAULT).is_none());
        root.insert("id".into(), Value::String(GRID.into()));
        root.insert("count".into(), Value::Int(2));
        assert!(decode(&fastnbt::to_bytes(&root).unwrap(), DEFAULT).is_none());
    }

    #[test]
    fn release_capacity_defaults_and_configured_longs() {
        assert_eq!(Config::parse("").unwrap(), DEFAULT);
        assert_eq!(Config::parse("[wirelessGrid]\nenergyCapacity = 0\n[wirelessAutocraftingMonitor]\nenergyCapacity = 8000000000").unwrap(), Config { grid: 1, monitor: 8000000000, costs: [5; 6] });
        assert!(Config::parse("[wirelessGrid]\nenergyCapacity = 'bad'").is_err());
    }

    #[test]
    fn opening_and_rebinding_invalidate_prior_slot_token_and_debit_only_once() {
        let site = Pos { x: 3, y: 64, z: -8 };
        let dimension = "minecraft:overworld";
        let binding = crate::wireless::bind(dimension, site).unwrap();
        let mut root = Compound::from([
            ("id".into(), Value::String(GRID.into())),
            ("count".into(), Value::Int(1)),
        ]);
        set_stored(&mut root, 12).unwrap();
        let initial = rebind(&fastnbt::to_bytes(&root).unwrap(), &binding).unwrap();
        let remote = Remote::new(40);
        let opened = begin(&initial, GRID, remote, true).unwrap();
        assert_eq!(decode(&opened, DEFAULT).unwrap().1, 7);
        let edit = charge_bytes(
            opened.clone(),
            remote,
            GRID,
            dimension,
            site,
            true,
            Some(Cost::Extract),
        )
        .unwrap();
        assert_eq!(decode(&edit.after, DEFAULT).unwrap().1, 2);
        assert_eq!(edit.before, opened);
        assert!(charge_bytes(initial.clone(), remote, GRID, dimension, site, true, None).is_none());
        let rebound = rebind(&edit.after, &binding).unwrap();
        assert_eq!(decode(&rebound, DEFAULT).unwrap().1, 2);
        assert!(charge_bytes(rebound, remote, GRID, dimension, site, true, None).is_none());
        let exhausted = begin(&edit.after, GRID, Remote::new(40), true).unwrap();
        assert_eq!(decode(&exhausted, DEFAULT).unwrap().1, 0);
        assert!(begin(&exhausted, GRID, Remote::new(40), true).is_none());
        assert!(begin(&exhausted, GRID, Remote::new(40), false).is_some());
    }

    #[test]
    fn discharged_monitor_opens_without_authorizing_actions() {
        let site = Pos { x: 3, y: 64, z: -8 };
        let dimension = "minecraft:overworld";
        let binding = crate::wireless::bind(dimension, site).unwrap();
        let mut root = Compound::from([
            ("id".into(), Value::String(MONITOR.into())),
            ("count".into(), Value::Int(1)),
        ]);
        set_stored(&mut root, 0).unwrap();
        let initial = rebind(&fastnbt::to_bytes(&root).unwrap(), &binding).unwrap();
        let remote = Remote::new(0);
        let opened = begin(&initial, MONITOR, remote, true).unwrap();
        assert!(!active(&opened, MONITOR, true));
        assert!(
            charge_bytes(
                opened.clone(),
                remote,
                MONITOR,
                dimension,
                site,
                false,
                None
            )
            .is_some()
        );
        assert!(
            charge_bytes(
                opened.clone(),
                remote,
                MONITOR,
                dimension,
                site,
                true,
                Some(Cost::CancelAll)
            )
            .is_none()
        );
        assert!(
            charge_bytes(
                opened,
                Remote::new(0),
                MONITOR,
                dimension,
                site,
                false,
                None
            )
            .is_none()
        );
        assert_eq!(
            remote.opening(false, || remote.opening_active()),
            Some(false)
        );
        assert_eq!(remote.opening_active(), None);
    }

    #[test]
    fn provider_is_receive_only_and_returns_a_complete_replacement() {
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, raw: abi::Str) {
            assert_eq!(key, 0);
            unsafe { (*ctx.cast::<Vec<u8>>()).extend_from_slice(raw.bytes()) };
        }
        fn sink(output: &mut Vec<u8>) -> abi::Sink {
            abi::Sink {
                ctx: (output as *mut Vec<u8>).cast(),
                put: collect,
            }
        }
        let mut root = Compound::from([
            ("id".into(), Value::String(MONITOR.into())),
            ("count".into(), Value::Int(1)),
        ]);
        set_stored(&mut root, 995).unwrap();
        let before = fastnbt::to_bytes(&root).unwrap();
        let mut result = Energy::default();
        let mut output = Vec::<u8>::new();
        assert!(unsafe { inspect(abi::Str::new(&before), &raw mut result) });
        assert_eq!(
            result,
            Energy {
                stored: 995,
                capacity: 1000,
                can_receive: true,
                can_extract: false
            }
        );
        assert_eq!(
            unsafe { transfer(abi::Str::new(&before), 20, true, true, sink(&mut output)) },
            5
        );
        assert!(output.is_empty());
        assert_eq!(
            unsafe { transfer(abi::Str::new(&before), 20, false, false, sink(&mut output)) },
            0
        );
        assert!(output.is_empty());
        assert_eq!(
            unsafe { transfer(abi::Str::new(&before), 20, true, false, sink(&mut output)) },
            5
        );
        assert_eq!(decode(&output, DEFAULT).unwrap().1, 1000);
        assert_eq!(decode(&before, DEFAULT).unwrap().1, 995);
    }
}

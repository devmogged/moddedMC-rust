//! Registered schedule wait conditions, independent of any particular add-on.
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{Content, World},
    services::{self, create_schedule_conditions::*},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex, PoisonError},
};

use super::{carriage::Train, schedule_cargo::Threshold, schedule_wait::Wait, targeting::state_at};
use crate::release_factories::{
    DELAY, FLUID_THRESHOLD, IDLE, ITEM_THRESHOLD, PLAYER_COUNT, POWERED, REDSTONE_LINK,
    TIME_OF_DAY, UNLOADED,
};

#[derive(Clone, Copy)]
enum Handler {
    Native,
    Addon {
        validate: Validate,
        evaluate: Evaluate,
    },
}

#[derive(Clone)]
pub(super) struct Definition {
    pub(super) label: String,
    pub(super) icon: String,
    pub(super) defaults: String,
    handler: Handler,
}

impl Definition {
    pub(super) fn accepts_text(&self) -> bool {
        matches!(self.handler, Handler::Addon { .. }) || !self.defaults.is_empty()
    }
}

static DEFINITIONS: LazyLock<Mutex<BTreeMap<String, Definition>>> = LazyLock::new(|| {
    Mutex::new(
        [
            (DELAY, "minecraft:repeater", "5s"),
            (IDLE, "minecraft:hopper", "5s"),
            (ITEM_THRESHOLD, "minecraft:chest", ">10"),
            (FLUID_THRESHOLD, "minecraft:bucket", ">10"),
            (TIME_OF_DAY, "minecraft:clock", "08:00 2h"),
            (PLAYER_COUNT, "create:yellow_seat", "=0"),
            (POWERED, "minecraft:redstone_torch", ""),
            (REDSTONE_LINK, crate::redstone_link::ID, "powered"),
            (UNLOADED, "minecraft:map", ""),
        ]
        .into_iter()
        .map(|((id, label), icon, defaults)| {
            (
                id.into(),
                Definition {
                    label: label.into(),
                    icon: icon.into(),
                    defaults: defaults.into(),
                    handler: Handler::Native,
                },
            )
        })
        .collect(),
    )
});
static TABLE: InstructionTable = InstructionTable {
    base: StationTable {
        base: Table {
            size: std::mem::size_of::<InstructionTable>(),
            register,
        },
        context_size: std::mem::size_of::<StationContext>(),
    },
    enable: enable_instruction,
};

unsafe extern "C" fn enable_instruction(id: abi::Str) -> bool {
    if id.len > 128 {
        return false;
    }
    // SAFETY: registration borrows a bounded UTF-8 ID for this call.
    std::str::from_utf8(unsafe { id.bytes() })
        .is_ok_and(super::schedule_instructions::enable)
}

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime table.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

fn bounded(value: &str, max: usize) -> bool {
    value.len() <= max && !value.chars().any(char::is_control)
}

pub(super) fn resource_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    !namespace.is_empty()
        && !path.is_empty()
        && id.len() <= 128
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
}

unsafe extern "C" fn register(
    id: abi::Str,
    label: abi::Str,
    icon: abi::Str,
    defaults: abi::Str,
    validate: Validate,
    evaluate: Evaluate,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if id.len > 128
            || label.len > MAX_STATUS_BYTES
            || icon.len > 128
            || defaults.len > MAX_SETTINGS_BYTES
        {
            return false;
        }
        // SAFETY: borrowed registration strings.
        let (Ok(id), Ok(label), Ok(icon), Ok(defaults)) = (unsafe {
            (
                std::str::from_utf8(id.bytes()),
                std::str::from_utf8(label.bytes()),
                std::str::from_utf8(icon.bytes()),
                std::str::from_utf8(defaults.bytes()),
            )
        }) else {
            return false;
        };
        if !resource_id(id) || !resource_id(icon) || label.is_empty()
            || !bounded(label, MAX_STATUS_BYTES) || !bounded(defaults, MAX_SETTINGS_BYTES)
            // SAFETY: the registered validator receives a synchronous string borrow.
            || !unsafe { validate(defaults.into()) }
        {
            return false;
        }
        let mut definitions = DEFINITIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if definitions.len() >= 128 {
            return false;
        }
        match definitions.entry(id.into()) {
            Entry::Vacant(entry) => {
                entry.insert(Definition {
                    label: label.into(),
                    icon: icon.into(),
                    defaults: defaults.into(),
                    handler: Handler::Addon { validate, evaluate },
                });
                true
            }
            Entry::Occupied(_) => false,
        }
    }))
    .unwrap_or(false)
}

pub(super) fn definitions() -> Vec<(String, Definition)> {
    DEFINITIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(id, def)| (id.clone(), def.clone()))
        .collect()
}

fn definition(id: &str) -> Option<Definition> {
    DEFINITIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(id)
        .cloned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Settings {
    pub(super) id: String,
    pub(super) value: String,
    /// A bounded native item-stack snapshot for the two release cargo waits only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sample: Option<Vec<i8>>,
}

impl Settings {
    pub(super) fn valid(&self) -> bool {
        resource_id(&self.id)
            && bounded(&self.value, MAX_SETTINGS_BYTES)
            && definition(&self.id).is_some_and(|def| match def.handler {
                Handler::Native => Wait::parse(self).is_some(),
                Handler::Addon { validate, .. } => {
                    if self.sample.is_some() {
                        return false;
                    }
                    // SAFETY: the validator receives the live settings borrow.
                    unsafe { validate(self.value.as_str().into()) }
                }
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Progress {
    pub(super) settings: Settings,
    #[serde(default)]
    pub(super) saved: String,
    #[serde(default)]
    pub(super) status: String,
    #[serde(default, deserialize_with = "read_ready")]
    pub(super) ready: bool,
}

// Untagged schedule variants buffer an NBT boolean as its original byte.
fn read_ready<'de, D: serde::Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    i8::deserialize(input).map(|value| value != 0)
}

impl Progress {
    pub(super) fn new(settings: Settings) -> Self {
        Self {
            settings,
            saved: String::new(),
            status: String::new(),
            ready: false,
        }
    }

    pub(super) fn reset(&mut self) {
        self.saved.clear();
        self.status.clear();
        self.ready = false;
    }

    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        content: Content,
        train: &Train,
        station: Option<Pos>,
    ) -> bool {
        if self.ready {
            return false;
        }
        let Some(def) = definition(&self.settings.id) else {
            return self.set_error("Schedule condition unavailable");
        };
        if !bounded(&self.settings.value, MAX_SETTINGS_BYTES)
            || !bounded(&self.saved, MAX_CONTEXT_BYTES)
        {
            return self.set_error("Invalid schedule condition");
        }
        let Handler::Addon { validate, evaluate } = def.handler else {
            if self.settings.sample.is_some()
                && Threshold::accepts_sample(&self.settings.id)
                && Threshold::defer_sample_poll(self)
            {
                return false;
            }
            return match Wait::parse(&self.settings) {
                Some(wait) => wait.tick(world, content, train, station, self),
                None => self.set_error("Invalid schedule condition"),
            };
        };
        // SAFETY: the registered validator receives a synchronous settings borrow.
        if self.settings.sample.is_some()
            || !unsafe { validate(self.settings.value.as_str().into()) }
        {
            return self.set_error("Invalid schedule condition");
        }
        // The same loaded-body criterion used by carriage presentation.
        // Each carriage owns exactly one Blocks, irrespective of visual entities.
        let energy = train
            .carriages
            .iter()
            .filter(|carriage| {
                let (frame, _) = carriage.transform();
                state_at(world, crate::offset(frame.anchor, [0, -1, 0])).is_some()
            })
            .map(|carriage| crate::addon_mounted_energy::available(&carriage.blocks, false))
            .collect::<Option<Vec<_>>>();
        let Some(energy) = energy else {
            return self.set_error("Mounted energy unavailable");
        };
        let ticking = station.and_then(|pos| world.entity_ticking(pos));
        self.evaluate(evaluate, &energy, ticking)
    }

    pub(super) fn counter(&self) -> Option<u32> {
        if self.saved.is_empty() {
            Some(0)
        } else {
            self.saved.parse().ok()
        }
    }

    pub(super) fn set_error(&mut self, text: &str) -> bool {
        if self.status == text {
            return false;
        }
        self.status = text.into();
        true
    }

    fn evaluate(&mut self, evaluate: Evaluate, energy: &[i64], ticking: Option<bool>) -> bool {
        let context = StationContext {
            base: Context {
                size: std::mem::size_of::<StationContext>(),
                settings: self.settings.value.as_str().into(),
                saved: self.saved.as_str().into(),
                energy: energy.as_ptr(),
                carriage_count: energy.len(),
            },
            ticking: ticking.map_or(-1, i8::from),
        };
        let mut result = Output::default();
        // SAFETY: context, energy slice and output receiver remain live until callback returns.
        let state = unsafe { evaluate((&raw const context).cast(), result.sink()) };
        if result.invalid || !matches!(state, WAITING | READY) {
            return self.set_error("Invalid schedule condition result");
        }
        let saved = result.saved.unwrap_or_else(|| self.saved.clone());
        let status = result.status.unwrap_or_else(|| self.status.clone());
        let changed = saved != self.saved || status != self.status || state == READY;
        self.saved = saved;
        self.status = status;
        self.ready = state == READY;
        changed
    }
}

#[derive(Default)]
struct Output {
    saved: Option<String>,
    status: Option<String>,
    invalid: bool,
}

impl Output {
    fn sink(&mut self) -> abi::Sink {
        abi::Sink {
            ctx: (self as *mut Self).cast(),
            put: receive,
        }
    }
}

unsafe extern "C" fn receive(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: synchronous callback with an exclusive output receiver.
    let output = unsafe { &mut *ctx.cast::<Output>() };
    let (slot, limit) = match key {
        0 => (&mut output.saved, MAX_CONTEXT_BYTES),
        1 => (&mut output.status, MAX_STATUS_BYTES),
        _ => {
            output.invalid = true;
            return;
        }
    };
    if slot.is_some() || value.len > limit {
        output.invalid = true;
        return;
    }
    // SAFETY: provider lends the bytes for this synchronous call.
    match std::str::from_utf8(unsafe { value.bytes() }) {
        Ok(text) if bounded(text, limit) => *slot = Some(text.into()),
        _ => output.invalid = true,
    }
}

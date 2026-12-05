//! Registered schedule wait conditions, independent of any particular add-on.
use moddedmc_api::{
    RegistrationError, Registry, abi,
    content::World,
    services::{self, create_schedule_conditions::*},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex, PoisonError},
};

use super::{carriage::Train, targeting::state_at};

#[derive(Clone)]
pub(super) struct Definition {
    pub(super) label: String,
    pub(super) icon: String,
    pub(super) defaults: String,
    validate: Validate,
    evaluate: Evaluate,
}

static DEFINITIONS: LazyLock<Mutex<BTreeMap<String, Definition>>> = LazyLock::new(Mutex::default);
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    register,
};

pub(crate) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable process-lifetime table.
    unsafe { host.publish(reg, NAME, VERSION, (&raw const TABLE).cast()) }
}

fn bounded(value: &str, max: usize) -> bool {
    value.len() <= max && !value.chars().any(char::is_control)
}

fn resource_id(id: &str) -> bool {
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
                    validate,
                    evaluate,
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
}

impl Settings {
    pub(super) fn valid(&self) -> bool {
        resource_id(&self.id)
            && bounded(&self.value, MAX_SETTINGS_BYTES)
            && definition(&self.id).is_some_and(|def| {
                // SAFETY: the validator receives the live settings borrow.
                unsafe { (def.validate)(self.value.as_str().into()) }
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Progress {
    pub(super) settings: Settings,
    #[serde(default)]
    saved: String,
    #[serde(default)]
    pub(super) status: String,
    #[serde(default)]
    pub(super) ready: bool,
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

    pub(super) fn tick(&mut self, world: World<'_>, train: &Train) -> bool {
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
        self.evaluate(&energy)
    }

    fn set_error(&mut self, text: &str) -> bool {
        if self.status == text {
            return false;
        }
        self.status = text.into();
        true
    }

    fn evaluate(&mut self, energy: &[i64]) -> bool {
        if self.ready {
            return false;
        }
        let Some(def) = definition(&self.settings.id) else {
            return self.set_error("Schedule condition unavailable");
        };
        if !self.settings.valid() || !bounded(&self.saved, MAX_CONTEXT_BYTES) {
            return self.set_error("Invalid schedule condition");
        }
        let context = Context {
            size: std::mem::size_of::<Context>(),
            settings: self.settings.value.as_str().into(),
            saved: self.saved.as_str().into(),
            energy: energy.as_ptr(),
            carriage_count: energy.len(),
        };
        let mut result = Output::default();
        // SAFETY: context, energy slice and output receiver remain live until callback returns.
        let state = unsafe { (def.evaluate)(&context, result.sink()) };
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

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn validate(settings: abi::Str) -> bool {
        // SAFETY: borrowed from the synchronous call.
        unsafe { settings.str() }
            .parse::<i64>()
            .is_ok_and(|n| n > 0)
    }

    unsafe extern "C" fn evaluate(context: *const Context, sink: abi::Sink) -> u8 {
        // SAFETY: test invocation lends the context and its energy slice.
        let context = unsafe { &*context };
        let threshold = unsafe { context.settings.str() }.parse::<i64>().unwrap();
        let energy = unsafe { std::slice::from_raw_parts(context.energy, context.carriage_count) };
        let stored = energy.iter().sum::<i64>();
        let old = unsafe { context.saved.str() };
        let snapshot = format!("{stored}");
        let status = format!("Previous {old}, current {stored}");
        // SAFETY: sink copies both strings during the call.
        unsafe {
            (sink.put)(sink.ctx, 0, snapshot.as_str().into());
            (sink.put)(sink.ctx, 1, status.as_str().into());
        }
        if stored >= threshold { READY } else { WAITING }
    }

    #[test]
    fn registered_wait_context_survives_serialization_and_latches_until_reset() {
        let id = "test:schedule_wait";
        // SAFETY: all registration borrows and callbacks have valid lifetimes.
        unsafe {
            assert!(register(
                id.into(),
                "Test".into(),
                "minecraft:redstone".into(),
                "3000".into(),
                validate,
                evaluate
            ));
            assert!(!register(
                id.into(),
                "Other".into(),
                "minecraft:redstone".into(),
                "3000".into(),
                validate,
                evaluate
            ));
            assert!(!register(
                "test:invalid".into(),
                "Test".into(),
                "minecraft:redstone".into(),
                "-1".into(),
                validate,
                evaluate
            ));
        }
        let settings = Settings {
            id: id.into(),
            value: "3000".into(),
        };
        assert!(settings.valid());
        let mut progress = Progress::new(settings);
        assert!(progress.evaluate(&[1234, 1000]));
        assert!(!progress.ready);
        assert_eq!(progress.saved, "2234");
        let mut progress: Progress =
            fastnbt::from_bytes(&fastnbt::to_bytes(&progress).unwrap()).unwrap();
        assert!(progress.evaluate(&[1234, 1766]));
        assert_eq!(progress.status, "Previous 2234, current 3000");
        assert!(progress.ready);
        assert!(!progress.evaluate(&[]));
        progress.reset();
        assert!(progress.evaluate(&[]));
        assert!(!progress.ready);
        assert_eq!(progress.status, "Previous , current 0");
    }

    #[test]
    fn missing_provider_and_invalid_sink_fail_closed() {
        let mut progress = Progress::new(Settings {
            id: "test:absent_schedule_provider".into(),
            value: "1".into(),
        });
        assert!(progress.evaluate(&[9000]));
        assert!(!progress.ready);
        assert_eq!(progress.status, "Schedule condition unavailable");
        let mut output = Output::default();
        let sink = output.sink();
        // SAFETY: output is live for each of these deliberate malformed writes.
        unsafe {
            (sink.put)(sink.ctx, 0, "once".into());
            (sink.put)(sink.ctx, 0, "twice".into());
        }
        assert!(output.invalid);
    }
}

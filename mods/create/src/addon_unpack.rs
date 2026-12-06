use std::{
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{EntitySnapshot, World},
    multi_entity_cas::{self, MultiEntityCas, Participant},
    services::{self, create_package_unpack as unpack},
};

#[derive(Clone, Copy)]
struct Provider {
    plan: unpack::Plan,
    applied: unpack::Applied,
}

static REGISTRATIONS: Mutex<Option<HashMap<String, Provider>>> = Mutex::new(None);
static PROVIDERS: OnceLock<HashMap<String, Provider>> = OnceLock::new();
static CAS: OnceLock<MultiEntityCas> = OnceLock::new();

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    static TABLE: unpack::Table = unpack::Table {
        size: size_of::<unpack::Table>(),
        declare,
    };
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the service table and callbacks live for the process lifetime.
    unsafe {
        services.publish(
            registry,
            unpack::NAME,
            unpack::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn declare(name: abi::Str, plan: unpack::Plan, applied: unpack::Applied) -> bool {
    if !(1..=256).contains(&name.len) {
        return false;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the declaration borrows the name for this synchronous call.
        let name = unsafe { name.str() };
        let valid = name.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && !path.is_empty()
                && name
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b":_./-".contains(&c))
                && !path.contains(':')
        });
        if !valid || PROVIDERS.get().is_some() {
            return false;
        }
        let Ok(cas) = multi_entity_cas::require() else {
            return false;
        };
        let _ = CAS.set(cas);
        let mut registrations = REGISTRATIONS.lock().unwrap_or_else(PoisonError::into_inner);
        match registrations
            .get_or_insert_with(HashMap::new)
            .entry(name.into())
        {
            Entry::Vacant(entry) => {
                entry.insert(Provider { plan, applied });
                true
            }
            Entry::Occupied(entry) => {
                std::ptr::fn_addr_eq(entry.get().plan, plan)
                    && std::ptr::fn_addr_eq(entry.get().applied, applied)
            }
        }
    }))
    .unwrap_or(false)
}

fn provider(state: u32) -> Option<Provider> {
    let providers = PROVIDERS.get_or_init(|| {
        REGISTRATIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_default()
    });
    if providers.is_empty() {
        return None;
    }
    let name = crate::CONTENT.get()?.describe_state(state)?;
    providers.get(name.split('[').next()?).copied()
}

#[derive(Default)]
struct Output {
    nbt: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn receive(ctx: *mut std::ffi::c_void, key: u64, nbt: abi::Str) {
    // SAFETY: Create supplies an Output and the provider lends NBT for this call.
    let output = unsafe { &mut *ctx.cast::<Output>() };
    if key != 0 || output.nbt.is_some() || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&nbt.len) {
        output.invalid = true;
        return;
    }
    // SAFETY: the bounded NBT is borrowed only for this copy.
    output.nbt = Some(unsafe { nbt.bytes() }.to_vec());
}

pub(crate) struct Credit {
    target: Pos,
    before: EntitySnapshot,
    after: Vec<u8>,
    provider: Provider,
}

/// None leaves the standard packager route in charge. A registered provider can reject a package.
pub(crate) fn plan(
    world: World<'_>,
    target: Pos,
    package: &Value,
    items: &[Value],
) -> Option<Result<Credit, ()>> {
    let state = crate::belt_tunnel::read(world, target);
    let provider = provider(state)?;
    Some((|| {
        let before = world.entity_snapshot(target).ok_or(())?;
        if before.state != state {
            return Err(());
        }
        let pattern = crate::logistics_order::package_pattern(package);
        let payload = fastnbt::to_bytes(&fastnbt::nbt!({
            "items": Value::List(items.to_vec()),
            "pattern": Value::List(pattern),
        }))
        .map_err(|_| ())?;
        let mut output = Output::default();
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: receive,
        };
        // SAFETY: the registered planner borrows a live world, complete inputs and a bounded sink.
        let ok = unsafe { unpack::plan(provider.plan, world, target, &before.nbt, &payload, sink) };
        if !ok || output.invalid {
            return Err(());
        }
        Ok(Credit {
            target,
            before,
            after: output.nbt.ok_or(())?,
            provider,
        })
    })())
}

impl Credit {
    pub(crate) fn settle(
        self,
        world: World<'_>,
        packager: Pos,
        source: &EntitySnapshot,
        replacement: &[u8],
    ) -> bool {
        let Some(cas) = CAS.get() else { return false };
        let cells = [
            Participant {
                position: packager,
                expected: source,
                replacement,
            },
            Participant {
                position: self.target,
                expected: &self.before,
                replacement: &self.after,
            },
        ];
        if !cas.compare(world, &cells) {
            return false;
        }
        // SAFETY: the world is still live and the item's durable settlement is complete.
        unsafe { unpack::applied(self.provider.applied, world, self.target) };
        true
    }
}

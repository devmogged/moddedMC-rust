use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, create_burner_hats as hats},
};

use crate::{CONTENT, TAGS, belt_tunnel::read};

#[derive(PartialEq)]
struct Hat {
    conductor: Option<String>,
    regular: String,
    small: String,
}

static DECLARED: Mutex<Option<HashMap<String, Hat>>> = Mutex::new(None);
static HATS: OnceLock<HashMap<String, Hat>> = OnceLock::new();

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    static TABLE: hats::Table = hats::Table {
        size: size_of::<hats::Table>(),
        declare,
    };
    let bus = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the service table is immutable and lives for the process.
    unsafe {
        bus.publish(
            registry,
            hats::NAME,
            hats::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn declare(
    block: abi::Str,
    conductor: abi::Str,
    regular: abi::Str,
    small: abi::Str,
) -> bool {
    if [block, regular, small]
        .iter()
        .any(|part| !(1..=256).contains(&part.len))
        || conductor.len > 256
    {
        return false;
    }

    // SAFETY: every nonempty descriptor borrows a bounded resource ID during registration.
    let block = unsafe { block.str() };
    let regular = unsafe { regular.str() };
    let small = unsafe { small.str() };
    let conductor = if conductor.len == 0 {
        None
    } else {
        // SAFETY: the nonempty optional ID is bounded and borrowed by the caller.
        Some(unsafe { conductor.str() })
    };
    let valid = |id: &str| {
        id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && namespace
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-.".contains(&c))
                && !path.is_empty()
                && path
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_./-".contains(&c))
        })
    };
    if ![block, regular, small].into_iter().all(valid) || !conductor.is_none_or(valid) {
        return false;
    }
    let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
    if HATS.get().is_some() {
        return false;
    }
    let hat = Hat {
        conductor: conductor.map(str::to_owned),
        regular: regular.to_owned(),
        small: small.to_owned(),
    };
    match declared
        .get_or_insert_with(HashMap::new)
        .entry(block.to_owned())
    {
        Entry::Vacant(entry) => {
            entry.insert(hat);
            true
        }
        Entry::Occupied(entry) => entry.get() == &hat,
    }
}

fn registered() -> &'static HashMap<String, Hat> {
    HATS.get_or_init(|| {
        DECLARED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_default()
    })
}

pub(super) fn active() -> bool {
    !registered().is_empty()
}

pub(super) fn model(world: World<'_>, pos: Pos, small: bool) -> Option<&'static str> {
    let hats = registered();
    if hats.is_empty() {
        return None;
    }
    let above = Pos {
        y: pos.y.checked_add(1)?,
        ..pos
    };
    let under_block = CONTENT.get()?.describe_state(read(world, above))?;
    let kind = |state: &str| state.find('[').unwrap_or(state.len());
    let direct = &under_block[..kind(&under_block)];
    let hat = if let Some(hat) = hats.get(direct) {
        hat
    } else {
        let top = Pos {
            y: pos.y.checked_add(2)?,
            ..pos
        };
        let top_block = CONTENT.get()?.describe_state(read(world, top))?;
        let hat = hats.get(&top_block[..kind(&top_block)])?;
        let conductor = hat.conductor.as_deref()?;
        if !TAGS.get()?.contains("block", conductor, direct) {
            return None;
        }
        hat
    };
    Some(if small { &hat.small } else { &hat.regular })
}

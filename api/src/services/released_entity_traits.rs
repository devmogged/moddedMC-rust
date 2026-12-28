//! Optional, immutable traits of logical entities in an upstream release.
//! Spawn categories, native carrier types and behavior inferred by a caller
//! are deliberately not answers to an inheritance query.

use crate::{InterfacePrefix, RegistrationError, Registry, abi, services};
use std::sync::OnceLock;

const NAME: &str = "released_entity_traits";
const VERSION: u32 = 1;
type Lookup = fn(&str, &str) -> Option<bool>;

static LOOKUP: OnceLock<Lookup> = OnceLock::new();

#[repr(C)]
struct Table {
    size: usize,
    lookup: unsafe extern "C" fn(abi::Str, abi::Str) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(Table, lookup) == size_of::<usize>());
    assert!(size_of::<Table>() == 2 * size_of::<usize>());
};

static TABLE: Table = Table {
    size: size_of::<Table>(),
    lookup,
};

/// The provider answers with the entity's local path rather than its namespace.
pub fn publish(
    registry: &mut Registry<'_>,
    namespace: &str,
    traits: Lookup,
) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    let name =
        super::item_service_name(namespace, NAME).ok_or(RegistrationError::InvalidDefinition)?;
    LOOKUP
        .set(traits)
        .map_err(|_| RegistrationError::DuplicateId)?;
    // SAFETY: this immutable table lives for the full process.
    unsafe { host.publish(registry, &name, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn lookup(entity: abi::Str, trait_id: abi::Str) -> i32 {
    crate::guard("released entity trait", -1, || {
        if !valid_query(entity) || !valid_query(trait_id) {
            return -1;
        }
        // SAFETY: the caller borrows both validated byte ranges for this call.
        let (Ok(entity), Ok(trait_id)) = (
            std::str::from_utf8(unsafe { entity.bytes() }),
            std::str::from_utf8(unsafe { trait_id.bytes() }),
        ) else {
            return -1;
        };
        LOOKUP
            .get()
            .and_then(|lookup| lookup(entity, trait_id))
            .map_or(-1, i32::from)
    })
}

fn valid_query(value: abi::Str) -> bool {
    !value.ptr.is_null() && (1..=256).contains(&value.len)
}

/// Read the logical entity owner's classification. No provider or unobserved
/// traits return None, which is not evidence of a negative trait.
pub fn contains(entity: &str, trait_id: &str) -> Option<bool> {
    let name = super::item_provider_name(entity, NAME)?;
    let (_, path) = entity.split_once(':')?;
    // SAFETY: the owner publishes this immutable, process-lifetime table.
    let table = unsafe { InterfacePrefix::<Table>::lookup(&name, VERSION, size_of::<Table>())? };
    // SAFETY: lookup validated the complete v1 layout; strings live for the call.
    match unsafe { ((*table.ptr).lookup)(abi::Str::from(path), abi::Str::from(trait_id)) } {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

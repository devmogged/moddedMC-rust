//! Resolve ownership on the server, with optional native provider extensions.
use std::{
    collections::BTreeMap,
    sync::{LazyLock, Mutex, OnceLock},
};

use moddedmc_api::{
    RegistrationError, Registry, abi,
    entities::Entity,
    mobs::Mobs,
    services::{self, lootr_team},
};

const VANILLA: &str = "minecraft:vanilla_default";
const VANILLA_PRIORITY: i32 = -1000;

#[derive(Clone, Copy)]
struct Provider {
    priority: i32,
    resolver: lootr_team::Resolver,
}

#[derive(Default)]
struct Providers {
    entries: BTreeMap<String, Provider>,
    sealed: bool,
}

static PROVIDERS: LazyLock<Mutex<Providers>> = LazyLock::new(Mutex::default);
static SELECTED: OnceLock<Option<lootr_team::Resolver>> = OnceLock::new();
static TABLE: lootr_team::Table = lootr_team::Table {
    size: size_of::<lootr_team::Table>(),
    register: register_provider,
};

pub(super) fn valid_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    !namespace.is_empty()
        && !path.is_empty()
        && id.len() <= 256
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
}

pub(super) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: TABLE is an immutable process-lifetime v1 table.
    unsafe {
        host.publish(
            registry,
            lootr_team::NAME,
            lootr_team::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn register_provider(
    id: abi::Str,
    priority: i32,
    resolver: lootr_team::Resolver,
) -> bool {
    if id.len == 0 || id.len > 256 || id.ptr.is_null() {
        return false;
    }
    // SAFETY: the provider lends the id bytes for this registration call.
    let id = unsafe { id.str() };
    if !valid_id(id) || matches!(id, VANILLA | "lootr:default") {
        return false;
    }
    let Ok(mut providers) = PROVIDERS.lock() else {
        return false;
    };
    if providers.sealed || providers.entries.contains_key(id) {
        return false;
    }
    providers
        .entries
        .insert(id.into(), Provider { priority, resolver });
    true
}

fn selected_id<'a>(providers: &'a BTreeMap<String, Provider>, pinned: Option<&str>) -> &'a str {
    if let Some(pinned) = pinned {
        if pinned == VANILLA {
            return VANILLA;
        }
        if let Some((id, _)) = providers.get_key_value(pinned) {
            return id;
        }
    }
    providers
        .iter()
        .filter(|(_, provider)| provider.priority > VANILLA_PRIORITY)
        .max_by(|(a, left), (b, right)| left.priority.cmp(&right.priority).then_with(|| b.cmp(a)))
        .map_or(VANILLA, |(id, _)| id.as_str())
}

pub(super) fn owner(mobs: Mobs, player: Entity<'_>, pinned: Option<&str>) -> Option<[u8; 16]> {
    let resolver = SELECTED.get_or_init(|| {
        let mut providers = PROVIDERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        providers.sealed = true;
        let id = selected_id(&providers.entries, pinned);
        if pinned.is_some_and(|pinned| pinned != id) {
            moddedmc_api::warn("Lootr pinned team resolver unavailable; using the highest priority registered resolver");
        }
        providers.entries.get(id).map(|provider| provider.resolver)
    });
    match resolver {
        Some(resolver) => resolver.resolve(player),
        None => Some(super::owner_for_team(
            mobs.uuid(player)?,
            mobs.team(player).as_deref(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn test_resolver(_: abi::EntityRef, _: *mut [u8; 16]) -> bool {
        false
    }

    #[test]
    fn pin_overrides_priority_and_missing_pin_falls_back() {
        // SAFETY: the static callback borrows nothing and always declines.
        let resolver = unsafe { lootr_team::Resolver::from_raw(test_resolver) };
        let providers = BTreeMap::from([
            (
                "test:low".into(),
                Provider {
                    priority: -2000,
                    resolver,
                },
            ),
            (
                "test:first".into(),
                Provider {
                    priority: 20,
                    resolver,
                },
            ),
            (
                "test:second".into(),
                Provider {
                    priority: 20,
                    resolver,
                },
            ),
        ]);
        assert_eq!(selected_id(&providers, None), "test:first");
        assert_eq!(selected_id(&providers, Some("test:low")), "test:low");
        assert_eq!(selected_id(&providers, Some(VANILLA)), VANILLA);
        assert_eq!(selected_id(&providers, Some("test:missing")), "test:first");
        assert_eq!(selected_id(&BTreeMap::new(), None), VANILLA);
    }
}

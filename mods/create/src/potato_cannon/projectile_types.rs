//! Projectile types follow the effective datapack, including add-on namespaces.

use std::sync::{Arc, Mutex, PoisonError};

use moddedmc_api::{resources::Resources, services::create_potato_cannon};

use crate::{RESOURCES, TAGS};

use super::projectile_type::ProjectileType;

const DIRECTORY: &str = "create/potato_projectile/type";
const FALLBACK: &str = "create:fallback";

type Registry = Vec<(String, Arc<ProjectileType>)>;
static TYPES: Mutex<Option<(u64, Registry)>> = Mutex::new(None);

fn with_registry<T>(visit: impl FnOnce(&Registry) -> Option<T>) -> Option<T> {
    let resources = *RESOURCES.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = TYPES.lock().unwrap_or_else(PoisonError::into_inner);
    if !cache
        .as_ref()
        .is_some_and(|(loaded, _)| *loaded == generation)
    {
        *cache = Some((generation, load(resources)?));
    }
    visit(&cache.as_ref()?.1)
}

pub(super) fn for_item(item: &str) -> Option<(String, Arc<ProjectileType>)> {
    let tags = *TAGS.get()?;
    with_registry(|registry| {
        registry
            .iter()
            .find(|(_, projectile)| {
                projectile
                    .items
                    .contains(item, |tag| tags.contains("item", tag, item))
            })
            .map(|(id, projectile)| (id.clone(), Arc::clone(projectile)))
    })
}

pub(super) fn by_id(id: &str) -> Option<Arc<ProjectileType>> {
    with_registry(|registry| {
        registry
            .iter()
            .find(|(key, _)| key == id)
            .or_else(|| registry.iter().find(|(key, _)| key == FALLBACK))
            .map(|(_, projectile)| Arc::clone(projectile))
    })
}

fn load(resources: Resources) -> Option<Registry> {
    let prefix = format!("{DIRECTORY}/");
    Some(
        resources
            .list(DIRECTORY)?
            .into_iter()
            .filter_map(|id| {
                let (namespace, path) = id.split_once(':')?;
                let name = path.strip_prefix(&prefix)?.strip_suffix(".json")?;
                let content = resources.read(&id)?;
                let projectile = serde_json::from_slice::<ProjectileType>(&content).ok()?;
                if let Some(id) = projectile.add_on_action() {
                    create_potato_cannon::for_action(id)?;
                }
                Some((format!("{namespace}:{name}"), Arc::new(projectile)))
            })
            .collect(),
    )
}

//! IvyChatterReloadListener: merge same-named pools across namespaces in resource-id order.
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

type Pools = BTreeMap<String, Vec<String>>;
static POOLS: Mutex<(u64, Pools)> = Mutex::new((0, BTreeMap::new()));

fn append(pools: &mut Pools, id: &str, bytes: &[u8]) {
    let Some(pool) = id
        .split_once(':')
        .and_then(|(_, path)| path.strip_prefix("ivy_chatter/")?.strip_suffix(".txt"))
    else {
        return;
    };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return;
    };
    pools.entry(pool.to_owned()).or_default().extend(
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned),
    );
}

pub fn choose(pool: &str) -> Option<String> {
    let resources = crate::RESOURCES.get()?;
    let mut cache = POOLS.lock().unwrap_or_else(PoisonError::into_inner);
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    if cache.0 != generation {
        let mut ids = resources.list("ivy_chatter")?;
        ids.sort_unstable();
        let mut pools = Pools::new();
        for id in ids.into_iter().filter(|id| id.ends_with(".txt")) {
            if let Some(bytes) = resources.read(&id) {
                append(&mut pools, &id, &bytes);
            }
        }
        *cache = (generation, pools);
    }
    let lines = cache.1.get(pool)?;
    (!lines.is_empty()).then(|| lines[crate::ai::random(lines.len() as u64) as usize].clone())
}

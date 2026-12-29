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
        text.split(['\r', '\n'])
            .map(|line| line.trim_matches(|ch| ch <= '\u{20}'))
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

#[cfg(test)]
mod tests {
    use super::{Pools, append};

    #[test]
    fn reads_cr_lf_and_crlf_and_trims_java_ascii_controls() {
        let mut pools = Pools::new();
        append(
            &mut pools,
            "a:ivy_chatter/idle.txt",
            b"\x00\tkey.first \r # comment\rkey.second\r\n\x1fkey.third\t\n\r ",
        );
        assert_eq!(pools["idle"], ["key.first", "key.second", "key.third"]);
    }

    #[test]
    fn retains_unicode_whitespace_and_merges_pools_in_supplied_order() {
        let mut pools = Pools::new();
        append(
            &mut pools,
            "a:ivy_chatter/idle.txt",
            " \u{a0}key.first\u{2003} \r\n\u{a0}#literal\n\t# skipped".as_bytes(),
        );
        append(&mut pools, "b:ivy_chatter/idle.txt", b"key.last");
        append(&mut pools, "c:ivy_chatter/idle.txt", b"\xff");
        assert_eq!(
            pools["idle"],
            ["\u{a0}key.first\u{2003}", "\u{a0}#literal", "key.last"]
        );
    }
}

//! Server storage admission settings from Backpacks Config.java.
use super::*;
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Input {
    disallowed_items: HashSet<String>,
    container_items_disallowed: bool,
    max_upgrades_per_storage: Vec<String>,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            disallowed_items: HashSet::new(),
            container_items_disallowed: false,
            max_upgrades_per_storage: vec![
                "stack_upgrades|3".into(),
                "furnace_upgrades|1".into(),
                "jukebox_upgrades|1".into(),
            ],
        }
    }
}

struct Config {
    disallowed_items: HashSet<String>,
    container_items_disallowed: bool,
    limits: HashMap<String, usize>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            disallowed_items: HashSet::new(),
            container_items_disallowed: false,
            limits: HashMap::from([
                ("stack_upgrades".into(), 3),
                ("furnace_upgrades".into(), 1),
                ("jukebox_upgrades".into(), 1),
            ]),
        }
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    !namespace.is_empty()
        && !path.is_empty()
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
}

impl Config {
    fn parse(input: Input) -> Option<Self> {
        if !input.disallowed_items.iter().all(|id| valid_id(id)) {
            return None;
        }
        let mut limits = HashMap::new();
        for entry in input.max_upgrades_per_storage {
            let (name, value) = entry.split_once('|')?;
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
            {
                return None;
            }
            let count = value
                .parse::<i32>()
                .ok()
                .and_then(|n| usize::try_from(n).ok())?;
            limits.insert(name.into(), count);
        }
        Some(Self {
            disallowed_items: input.disallowed_items,
            container_items_disallowed: input.container_items_disallowed,
            limits,
        })
    }

    fn allows(&self, id: &str, non_nestable: impl FnOnce() -> bool) -> bool {
        !self.disallowed_items.contains(id)
            && !(self.container_items_disallowed
                && tier(id).is_none()
                && (id
                    .strip_prefix("minecraft:")
                    .is_some_and(|id| id == "shulker_box" || id.ends_with("_shulker_box"))
                    || non_nestable()))
    }

    fn limit(&self, key: &str) -> usize {
        self.limits.get(key).copied().unwrap_or(usize::MAX)
    }

    fn permits_counts(&self, old: &[Stack], new: &[Stack]) -> bool {
        let counts = |slots: &[Stack]| {
            let mut counts = HashMap::<String, usize>::new();
            for raw in slots.iter().flatten() {
                if let Some(id) = item_id(raw)
                    && let Some(path) = id.strip_prefix(NS)
                    && UPGRADE_ITEMS.contains(&path)
                {
                    *counts.entry(path.into()).or_default() += 1;
                }
            }
            counts
        };
        let old = counts(old);
        counts(new).into_iter().all(|(path, count)| {
            count <= self.limit(&path).max(old.get(&path).copied().unwrap_or(0))
        })
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("storage.json")) {
            Ok(bytes) => serde_json::from_slice::<Input>(&bytes)
                .ok()
                .and_then(Config::parse)
                .unwrap_or_else(|| {
                    moddedmc_api::warn("Backpacks: invalid storage.json; using release defaults");
                    Config::default()
                }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read storage.json; using release defaults");
                Config::default()
            }
        },
    );
}

fn config() -> &'static Config {
    CONFIG.get_or_init(Config::default)
}

pub(super) fn allows(id: &str, raw: &[u8]) -> bool {
    // Native ports can declare the Java canFitInsideContainerItems=false
    // property through a live registry item tag. It is an item-type rule,
    // independent of whether this particular stack contains any items.
    config().allows(id, || {
        HOST.get().is_some_and(|host| {
            host.stacks
                .in_tag(raw, "moddedmc:non_nestable_container_items")
                == Some(true)
        })
    })
}

pub(super) fn group_limits() -> [usize; 9] {
    let config = config();
    [
        config.limit("stack_upgrades"),
        config.limit("furnace_upgrades"),
        config.limit("jukebox_upgrades"),
        1,
        1,
        1,
        1,
        2,
        1,
    ]
}

pub(super) fn permits_counts(old: &[Stack], new: &[Stack]) -> bool {
    config().permits_counts(old, new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_admits_release_defaults_and_blocks_only_new_excess() {
        assert!(Config::default().allows("minecraft:red_shulker_box", || false));
        let config = Config::parse(serde_json::from_str(
            r#"{"containerItemsDisallowed":true,"disallowedItems":["minecraft:diamond"],"maxUpgradesPerStorage":["magnet_upgrade|1","stack_upgrades|5"]}"#
        ).unwrap()).unwrap();
        assert!(!config.allows("minecraft:red_shulker_box", || false));
        assert!(!config.allows("minecraft:diamond", || false));
        assert!(config.allows("minecraft:iron_ingot", || false));
        assert!(!config.allows("othermod:sealed_container", || true));
        assert!(Config::default().allows("othermod:sealed_container", || true));
        assert!(config.allows("sophisticatedbackpacks:backpack", || true));
        assert_eq!(config.limit("stack_upgrades"), 5);
        assert_eq!(config.limit("furnace_upgrades"), usize::MAX);
        let magnet = marker("sophisticatedbackpacks:magnet_upgrade");
        let old = vec![magnet.clone(), magnet.clone()];
        assert!(config.permits_counts(&old, &old));
        assert!(config.permits_counts(&old, std::slice::from_ref(&magnet)));
        assert!(!config.permits_counts(&old, &[magnet.clone(), magnet.clone(), magnet]));
    }
}

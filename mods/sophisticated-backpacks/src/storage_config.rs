//! Server storage admission settings from Backpacks Config.java.
use super::*;
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Input {
    disallowed_items: HashSet<String>,
    no_interaction_blocks: HashSet<String>,
    container_items_disallowed: bool,
    can_be_placed_in_container_items: bool,
    allow_opening_other_player_backpacks: bool,
    max_upgrades_per_storage: Vec<String>,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            disallowed_items: crate::release_startup_id_lists::DISALLOWED_ITEMS
                .iter()
                .copied()
                .map(str::to_owned)
                .collect(),
            no_interaction_blocks: HashSet::new(),
            container_items_disallowed: release_settings::CONTAINER_ITEMS_DISALLOWED,
            can_be_placed_in_container_items: release_settings::CAN_BE_PLACED_IN_CONTAINER_ITEMS,
            allow_opening_other_player_backpacks: true,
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
    no_interaction_blocks: HashSet<String>,
    container_items_disallowed: bool,
    can_be_placed_in_container_items: bool,
    allow_opening_other_player_backpacks: bool,
    limits: HashMap<String, usize>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            disallowed_items: crate::release_startup_id_lists::DISALLOWED_ITEMS
                .iter()
                .copied()
                .map(str::to_owned)
                .collect(),
            no_interaction_blocks: HashSet::new(),
            container_items_disallowed: release_settings::CONTAINER_ITEMS_DISALLOWED,
            can_be_placed_in_container_items: release_settings::CAN_BE_PLACED_IN_CONTAINER_ITEMS,
            allow_opening_other_player_backpacks: true,
            limits: HashMap::from([
                ("stack_upgrades".into(), 3),
                ("furnace_upgrades".into(), 1),
                ("jukebox_upgrades".into(), 1),
            ]),
        }
    }
}

pub(super) fn allows_opening_other_player_backpacks() -> bool {
    config().allow_opening_other_player_backpacks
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
        let no_interaction_blocks = input
            .no_interaction_blocks
            .into_iter()
            .map(|id| {
                let id = if id.contains(':') {
                    id
                } else {
                    format!("minecraft:{id}")
                };
                valid_id(&id).then_some(id)
            })
            .collect::<Option<HashSet<_>>>()?;
        let mut limits = HashMap::new();
        for entry in input.max_upgrades_per_storage {
            let (name, value) = entry.split_once('|')?;
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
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
            no_interaction_blocks,
            container_items_disallowed: input.container_items_disallowed,
            can_be_placed_in_container_items: input.can_be_placed_in_container_items,
            allow_opening_other_player_backpacks: input.allow_opening_other_player_backpacks,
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
                    moddedmc_api::warn("Backpacks: invalid storage.json; sharing disabled");
                    Config {
                        allow_opening_other_player_backpacks: false,
                        ..Config::default()
                    }
                }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read storage.json; sharing disabled");
                Config {
                    allow_opening_other_player_backpacks: false,
                    ..Config::default()
                }
            }
        },
    );
}

fn config() -> &'static Config {
    CONFIG.get_or_init(Config::default)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if config().can_be_placed_in_container_items {
        moddedmc_api::resources::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .disable_pack_resource(reg, "moddedmc:tags/item/non_nestable_container_items.json")?;
    }
    Ok(())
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

/// Block identity, not its current facing/open/lit state, controls both the
/// Inventory Interaction binding and the held upgrade's container access.
pub(super) fn interaction_block(state: u32) -> Option<String> {
    let mut id = content::require().ok()?.describe_state(state)?;
    if let Some(properties) = id.find('[') {
        id.truncate(properties);
    }
    (!config().no_interaction_blocks.contains(&id)).then_some(id)
}

pub(super) fn group_limits() -> [usize; 10] {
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
        config.limit("sleeping").min(1),
    ]
}

pub(super) fn permits_counts(old: &[Stack], new: &[Stack]) -> bool {
    config().permits_counts(old, new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_nested_upgrade_paths_preserve_other_storage_settings() {
        let input: Input = serde_json::from_str(
            r#"{
                "maxUpgradesPerStorage": ["nested/foo_bar-2.1|0", "stack_upgrades|1"],
                "disallowedItems": ["minecraft:dirt"],
                "noInteractionBlocks": ["minecraft:chest"],
                "containerItemsDisallowed": true,
                "canBePlacedInContainerItems": true,
                "allowOpeningOtherPlayerBackpacks": true
            }"#,
        )
        .unwrap();
        let config = Config::parse(input).unwrap();
        assert_eq!(config.limit("nested/foo_bar-2.1"), 0);
        assert_eq!(config.limit("stack_upgrades"), 1);
        assert_eq!(config.limit("unconfigured"), usize::MAX);
        assert!(!config.allows("minecraft:dirt", || panic!("already disallowed")));
        assert!(!config.allows("minecraft:stone", || true));
        assert!(config.no_interaction_blocks.contains("minecraft:chest"));
        assert!(config.can_be_placed_in_container_items);
        assert!(config.allow_opening_other_player_backpacks);
    }

    #[test]
    fn invalid_upgrade_limit_names_and_values_still_refuse() {
        for entry in [
            "nested path|2",
            "Nested/path|2",
            "mod:nested/path|2",
            "nested/path|-1",
            "nested/path|2147483648",
            "nested/path|x",
        ] {
            let input = Input {
                max_upgrades_per_storage: vec![entry.into()],
                ..Default::default()
            };
            assert!(Config::parse(input).is_none(), "accepted {entry}");
        }
    }
}

use std::{collections::HashMap, fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable,
    content::{Content, WorldExtension},
    equipment::{self, HandWear},
    interaction::{self, PreUseRay, SecondaryBlockUse},
    resources::{self, Resources},
    stacks::{self, ItemStacks, StacksExtension},
    tags::{self, Tags},
};

use crate::CONTENT;

// SimpleHarvestModule's default rules. Cocoa retains its attachment face.
const RELEASE_CROPS: [&str; 9] = [
    "minecraft:wheat[age=7]",
    "minecraft:carrots[age=7]",
    "minecraft:potatoes[age=7]",
    "minecraft:beetroots[age=3]",
    "minecraft:nether_wart[age=3]",
    "minecraft:cocoa[age=2,facing=north],minecraft:cocoa[age=0,facing=north]",
    "minecraft:cocoa[age=2,facing=south],minecraft:cocoa[age=0,facing=south]",
    "minecraft:cocoa[age=2,facing=east],minecraft:cocoa[age=0,facing=east]",
    "minecraft:cocoa[age=2,facing=west],minecraft:cocoa[age=0,facing=west]",
];

struct Crop {
    block: String,
    replant: u32,
}

struct Config {
    enabled: bool,
    costs_durability: bool,
    search: bool,
    blocks: Option<Vec<String>>,
    clickable: Vec<String>,
    empty_hand_harvest: bool,
    regular_hoe_radius: i32,
    high_tier_hoe_radius: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            costs_durability: false,
            search: true,
            blocks: None,
            clickable: vec![
                "minecraft:sweet_berry_bush".into(),
                "minecraft:cave_vines".into(),
            ],
            empty_hand_harvest: true,
            regular_hoe_radius: 2,
            high_tier_hoe_radius: 3,
        }
    }
}

impl Config {
    fn parse(text: &str) -> Option<Self> {
        let config: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut result = Self::default();
        for (key, value) in config.as_object()? {
            let radius = || {
                let value = i32::try_from(value.as_i64()?).ok()?;
                (1..=5).contains(&value).then_some(value)
            };
            match key.as_str() {
                "enabled" => result.enabled = value.as_bool()?,
                "harvestingCostsDurability" => result.costs_durability = value.as_bool()?,
                "doHarvestingSearch" => result.search = value.as_bool()?,
                // This is a released config key for a still-deferred feature.
                // Accept its boolean so it cannot reset unrelated player settings.
                "villagersUseSimpleHarvest" => {
                    value.as_bool()?;
                }
                "harvestableBlocks" => {
                    result.blocks = Some(serde_json::from_value(value.clone()).ok()?);
                }
                "rightClickableBlocks" => {
                    let mut blocks: Vec<String> = serde_json::from_value(value.clone()).ok()?;
                    for block in &mut blocks {
                        if !block.contains(':') {
                            block.insert_str(0, "minecraft:");
                        }
                    }
                    blocks.retain(|block| block != "minecraft:air");
                    result.clickable = blocks;
                }
                "emptyHandHarvest" => result.empty_hand_harvest = value.as_bool()?,
                "regularHoeRadius" => result.regular_hoe_radius = radius()?,
                "highTierHoeRadius" => result.high_tier_hoe_radius = radius()?,
                _ => return None,
            }
        }
        Some(result)
    }

    fn load() -> Self {
        match fs::read_to_string(moddedmc_api::data_dir().join("simple-harvest.json")) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|| {
                moddedmc_api::error("quark: invalid simple-harvest.json; using release defaults");
                Self::default()
            }),
            Err(err) if err.kind() == ErrorKind::NotFound => Self::default(),
            Err(err) => {
                moddedmc_api::error(&format!(
                    "quark: cannot read simple-harvest.json: {err}; using release defaults"
                ));
                Self::default()
            }
        }
    }
}

struct Api {
    config: Config,
    stacks: ItemStacks,
    tags: Tags,
    wear: HandWear,
    secondary: SecondaryBlockUse,
    resources: Resources,
}

static API: OnceLock<Api> = OnceLock::new();
static CROPS: OnceLock<HashMap<u32, Crop>> = OnceLock::new();

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::HarvestReplant)?;
    content.require_extension(WorldExtension::DescribeState)?;
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::Match)?;
    let _ = API.set(Api {
        config: Config::load(),
        wear: equipment::require_hand_wear()?,
        secondary: interaction::require_secondary_block_use()?,
        resources: resources::require()?,
        stacks,
        tags: tags::require()?,
    });
    Ok(())
}

fn split_rule(rule: &str) -> (&str, Option<&str>) {
    let mut properties = false;
    for (index, byte) in rule.bytes().enumerate() {
        match byte {
            b'[' => properties = true,
            b']' => properties = false,
            b',' if !properties => return (&rule[..index], Some(&rule[index + 1..])),
            _ => {}
        }
    }
    (rule, None)
}

fn crop_rules(content: Content, api: &Api) -> HashMap<u32, Crop> {
    let mut crops = HashMap::<u32, Crop>::new();
    let mut register = |rule: &str| {
        let (mature, reset) = split_rule(rule);
        let block = mature.split('[').next().unwrap_or_default();
        let (Some(state), Some(replant)) =
            (content.state(mature), content.state(reset.unwrap_or(block)))
        else {
            return;
        };
        crops.insert(
            state,
            Crop {
                block: block.to_owned(),
                replant,
            },
        );
    };
    // Ported CropBlock subclasses declare their mature states. The general
    // crops tag includes bushes and budding tomatoes that Quark skips.
    if api.config.search {
        for id in api.resources.list("moddedmc/crops").unwrap_or_default() {
            let Some(bytes) = api.resources.read(&id) else {
                continue;
            };
            let Ok(entries) = serde_json::from_slice::<Vec<String>>(&bytes) else {
                moddedmc_api::error(&format!("quark: invalid crop definitions in {id}"));
                continue;
            };
            for rule in entries {
                register(&rule);
            }
        }
    }
    if let Some(rules) = &api.config.blocks {
        for rule in rules {
            register(rule);
        }
    } else {
        for rule in RELEASE_CROPS {
            register(rule);
        }
    }
    crops
}

pub fn click(ray: &PreUseRay<'_>) -> bool {
    let (Some((clicked, _)), Some(api), Some(content)) = (ray.block, API.get(), CONTENT.get())
    else {
        return false;
    };
    if !api.config.enabled {
        return false;
    }
    let crops = CROPS.get_or_init(|| crop_rules(*content, api));

    let is_hoe = api.stacks.in_tag(ray.stack_nbt, "minecraft:hoes") == Some(true);
    if !api.config.empty_hand_harvest && !is_hoe {
        return false;
    }
    let action_at = |pos, allow_click| {
        let state = ray.world.block_state(pos)?;
        let crop = crops.get(&state);
        let selector;
        let block = if let Some(crop) = crop {
            crop.block.as_str()
        } else if allow_click && !api.config.clickable.is_empty() {
            selector = content.describe_state(state)?;
            selector.split('[').next()?
        } else {
            return None;
        };
        let action = if allow_click && api.config.clickable.iter().any(|id| id == block) {
            Action::Click(state)
        } else {
            Action::Harvest(state, crop?.replant)
        };
        (!api
            .tags
            .contains("block", "quark:simple_harvest_blacklisted", block))
        .then_some(action)
    };
    let range = if is_hoe {
        if action_at(clicked, true).is_none() && action_at(clicked.offset(0, 1, 0), true).is_none()
        {
            return false;
        }
        if api
            .stacks
            .in_tag(ray.stack_nbt, "quark:big_harvesting_hoes")
            == Some(true)
        {
            api.config.high_tier_hoe_radius
        } else {
            api.config.regular_hoe_radius
        }
    } else {
        1
    };

    let harvest = |pos| match action_at(pos, range > 1) {
        Some(Action::Click(state)) => api.secondary.use_at(ray, pos, state),
        Some(Action::Harvest(state, reset)) => {
            ray.world
                .harvest_replant(ray.player, pos, state, reset, ray.main_hand)
        }
        None => false,
    };
    let mut harvested = false;
    for x in 1 - range..range {
        for z in 1 - range..range {
            let position = clicked.offset(x, 0, z);
            if harvest(position) || harvest(position.offset(0, 1, 0)) {
                harvested = true;
            }
        }
    }
    if harvested && is_hoe && api.config.costs_durability {
        api.wear.damage(ray.player, ray.main_hand, ray.stack_nbt, 1);
    }
    harvested
}

enum Action {
    Click(u32),
    Harvest(u32, u32),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_villager_flag_does_not_discard_player_harvest_settings() {
        for villagers in [false, true] {
            let raw = serde_json::json!({
                "villagersUseSimpleHarvest": villagers,
                "enabled": false,
                "emptyHandHarvest": false,
                "harvestingCostsDurability": true,
                "doHarvestingSearch": false,
                "regularHoeRadius": 4,
                "highTierHoeRadius": 5
            });
            let config = Config::parse(&raw.to_string()).unwrap();
            assert!(!config.enabled);
            assert!(!config.empty_hand_harvest);
            assert!(config.costs_durability);
            assert!(!config.search);
            assert_eq!(config.regular_hoe_radius, 4);
            assert_eq!(config.high_tier_hoe_radius, 5);
        }
    }

    #[test]
    fn villager_flag_requires_a_boolean_and_other_unknown_keys_stay_invalid() {
        assert!(Config::parse(r#"{"villagersUseSimpleHarvest":"false"}"#).is_none());
        assert!(Config::parse(r#"{"villagersUseSimpleHarvest":1}"#).is_none());
        assert!(Config::parse(r#"{"villagersUseSimpleHarvest":null}"#).is_none());
        assert!(Config::parse(r#"{"villagersUseSimpleHarvest":true,"unknown":false}"#).is_none());
    }
}

use std::{collections::HashMap, fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::UNLOADED_STATE,
    content::{Content, World, WorldExtension},
    equipment::{self, HandWear},
    interaction::PreUseRay,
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
                "harvestableBlocks" => {
                    result.blocks = Some(serde_json::from_value(value.clone()).ok()?);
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
    resources: Resources,
}

static API: OnceLock<Api> = OnceLock::new();
static CROPS: OnceLock<HashMap<u32, Crop>> = OnceLock::new();

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::HarvestReplant)?;
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::Match)?;
    let _ = API.set(Api {
        config: Config::load(),
        wear: equipment::require_hand_wear()?,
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
    let range = if is_hoe {
        if crop_at(ray.world, clicked, crops, api.tags).is_none()
            && crop_at(ray.world, offset(clicked, 0, 1, 0), crops, api.tags).is_none()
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

    let mut harvested = false;
    for x in 1 - range..range {
        for z in 1 - range..range {
            let position = offset(clicked, x, 0, z);
            if harvest(ray, api, crops, position)
                || harvest(ray, api, crops, offset(position, 0, 1, 0))
            {
                harvested = true;
            }
        }
    }
    if harvested && is_hoe && api.config.costs_durability {
        api.wear.damage(ray.player, ray.main_hand, ray.stack_nbt, 1);
    }
    harvested
}

fn offset(pos: Pos, x: i32, y: i32, z: i32) -> Pos {
    pos.offset(x, y, z)
}

fn crop_at<'a>(
    world: World<'_>,
    pos: Pos,
    crops: &'a HashMap<u32, Crop>,
    tags: Tags,
) -> Option<(u32, &'a Crop)> {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    let crop = crops.get(&state[0])?;
    (!tags.contains("block", "quark:simple_harvest_blacklisted", &crop.block))
        .then_some((state[0], crop))
}

fn harvest(ray: &PreUseRay<'_>, api: &Api, crops: &HashMap<u32, Crop>, pos: Pos) -> bool {
    let Some((mature, crop)) = crop_at(ray.world, pos, crops, api.tags) else {
        return false;
    };
    ray.world
        .harvest_replant(ray.player, pos, mature, crop.replant, ray.main_hand)
}

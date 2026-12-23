mod codex;
mod map_art;
mod map_raster;
mod map_search;
mod map_stack;
pub(crate) mod spelunkery;
mod tablets;
pub(crate) use tablets::{CABIN_PREFIX, disabled};

use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::Read,
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicI32, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{World, WorldExtension},
    crafting::{self, Finish, Finished},
    entities::{self, Entities, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseItem, UseResult},
    items::{self, Item, Items},
    player_transactions::{self, SlotEdit, Transactions},
    worldgen_lookup::{self, WorldgenLookup},
};

use crate::release_settings as release;

use map_raster::Raster;
use map_search::{Result as SearchResult, Search};
use map_stack::{CAVE_MAP, MapStack};

struct Config {
    root: toml::Table,
    only_one_research_needed: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            root: toml::Table::new(),
            only_one_research_needed: release::ONLY_ONE_RESEARCH_NEEDED.default,
        }
    }
}

impl Config {
    fn parse(text: &str) -> Result<Self, String> {
        let root = toml::from_str::<toml::Table>(text).map_err(|err| err.to_string())?;
        // As before, a malformed known section or research toggle rejects the file.
        release::LOOT_CHEST_IN_WITCH_HUTS.table(&root)?;
        let only_one_research_needed = release::ONLY_ONE_RESEARCH_NEEDED.read(&root)?;
        Ok(Self {
            root,
            only_one_research_needed,
        })
    }
}

static CONFIG: LazyLock<Config> = LazyLock::new(|| {
    let Ok(file) = File::open("config/alexscaves-general.toml") else {
        return Config::default();
    };
    let mut text = String::new();
    if file.take(64 * 1024).read_to_string(&mut text).is_err() {
        return Config::default();
    }
    match Config::parse(&text) {
        Ok(config) => config,
        Err(error) => {
            moddedmc_api::warn(&format!("Could not load alexscaves-general.toml: {error}"));
            Config::default()
        }
    }
});

pub(crate) fn integer_setting(setting: release::StartupScalar<i32>) -> i32 {
    startup_setting(setting)
}

pub(crate) fn startup_setting<T: moddedmc_startup_settings::TomlScalar>(
    setting: release::StartupScalar<T>,
) -> T {
    match setting.read(&CONFIG.root) {
        Ok(value) => value,
        Err(key) => {
            moddedmc_api::warn(&format!(
                "Invalid startup setting {key}; using its release default"
            ));
            setting.default
        }
    }
}

fn configure_enchantment_acquisition(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    // Filter only this mod's contribution; never replace shared tags or remove
    // the equipment's ordinary offers. Forge uses this setting for both Book
    // admission and the enchantment's librarian tradeability.
    let disabled_resource = if startup_setting(release::ENCHANTMENTS_IN_LOOT) {
        "moddedmc:tags/enchantment/enchanting/no_plain_book_acquisition.json"
    } else {
        "minecraft:tags/enchantment/tradeable.json"
    };
    moddedmc_api::resources::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .disable_pack_resource(registry, disabled_resource)
}

const CODEX: &str = "alexscaves:cave_codex";
const MAX_JOBS: usize = 64;
const JOBS_PER_TICK: usize = 2;

#[derive(Clone, Copy)]
struct Host {
    lookup: WorldgenLookup,
    entities: Entities,
    transactions: Transactions,
}

static HOST: OnceLock<Host> = OnceLock::new();
static HAS_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static JOBS: Mutex<Jobs> = Mutex::new(Jobs {
    pending: VecDeque::new(),
    running: Vec::new(),
});
static SEQUENCE: AtomicI32 = AtomicI32::new(1);

type Task = [i32; 4];

struct Jobs {
    pending: VecDeque<Job>,
    running: Vec<Task>,
}

struct Job {
    id: Task,
    player: i32,
    owner: String,
    dimension: &'static str,
    phase: Phase,
}

enum Phase {
    Search(Search),
    Raster(Pos, Raster),
    Complete(Vec<u8>),
}

pub(crate) fn require(content: moddedmc_api::content::Content) -> Result<(), InterfaceUnavailable> {
    moddedmc_api::resources::require()?.require_pack_resource_filter()?;
    codex::require(CONFIG.only_one_research_needed)?;
    spelunkery::require()?;
    moddedmc_api::container_loot::require()?;
    moddedmc_api::worldgen_piece_chests::require()?;
    content.require_extension(WorldExtension::Dimension)?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::ImmediateItemUse)?;
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Movement,
        EntitiesExtension::Player,
        EntitiesExtension::PlayerInventory,
    ] {
        entities.require_extension(extension)?;
    }
    let transactions = player_transactions::require()?;
    transactions.require_equipment()?;
    let _ = HOST.set(Host {
        lookup: worldgen_lookup::require()?,
        entities,
        transactions,
    });
    let _ = items::require_defaults()?;
    let _ = crafting::require()?;
    Ok(())
}

pub(crate) fn register(items: Items, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    configure_enchantment_acquisition(registry)?;
    codex::register(registry)?;
    spelunkery::register(registry)?;
    tablets::register(registry, &CONFIG)?;
    items.add_item(
        registry,
        &Item {
            id: CODEX,
            display_name: "Cave Codex",
            carrier: "minecraft:paper",
            model: "alexscaves:item/cave_codex",
        },
    )?;
    let defaults = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:paper".to_owned())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:max_stack_size".to_owned(),
                Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: CAVE_MAP,
                display_name: "Cave Map",
                carrier: "minecraft:paper",
                model: "alexscaves:item/cave_map_inventory",
            },
            &defaults,
        )?;
    crafting::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .finish_recipes(registry, &[CAVE_MAP], finish_map)
}

pub(crate) use codex::{book_click, use_research_item};

fn finish_map(recipe: &Finish<'_>) -> Option<Finished> {
    let codex = fastnbt::from_bytes::<HashMap<String, Value>>(recipe.grid.get(4)?).ok()?;
    let target = cave_biome(&codex)?;
    let result = MapStack::decode(recipe.result)?.retarget(target)?;
    Some(Finished {
        result,
        remainders: Vec::new(),
    })
}

fn cave_biome(codex: &HashMap<String, Value>) -> Option<&str> {
    let data = match codex.get("components")? {
        Value::Compound(components) => match components.get("minecraft:custom_data")? {
            Value::Compound(data) => data,
            _ => return None,
        },
        _ => return None,
    };
    let Value::String(target) = data.get("CaveBiome")? else {
        return None;
    };
    Some(target)
}

pub(crate) fn use_item(use_item: &mut UseItem<'_>) -> UseResult {
    if use_item.item != CAVE_MAP {
        return UseResult::Pass;
    }
    let (Some(entity), Some(dimension), Some(map)) = (
        use_item.player,
        use_item.world.dimension_id(),
        use_item.stack.read().as_deref().and_then(MapStack::decode),
    ) else {
        return UseResult::Pass;
    };
    let Some(player) = entity.as_player() else {
        return UseResult::Pass;
    };
    if map.filled() {
        return UseResult::Pass;
    }
    let id = new_task();
    {
        let mut jobs = JOBS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(job) = map.job()
            && (jobs.running.contains(&job) || jobs.pending.iter().any(|other| other.id == job))
        {
            return UseResult::Pass;
        }
        if jobs.pending.len() + jobs.running.len() >= MAX_JOBS {
            return UseResult::Pass;
        }
        jobs.running.push(id);
    }
    let wrote = map
        .begin(id)
        .is_some_and(|bytes| use_item.stack.write(&bytes));
    let mut jobs = JOBS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    jobs.running.retain(|task| *task != id);
    if !wrote {
        return UseResult::Fail;
    }
    let position = player.position();
    jobs.pending.push_back(Job {
        id,
        player: entity.id(),
        owner: player.name().to_owned(),
        dimension,
        phase: Phase::Search(Search::new(
            Pos {
                x: position.x.floor() as i32,
                y: position.y.floor() as i32,
                z: position.z.floor() as i32,
            },
            integer_setting(release::CAVE_MAP_SEARCH_ATTEMPTS) as usize,
            integer_setting(release::CAVE_MAP_SEARCH_WIDTH),
        )),
    });
    HAS_PENDING.store(true, Ordering::Relaxed);
    UseResult::Success
}

fn new_task() -> Task {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    [
        (time >> 64) as i32,
        (time >> 32) as i32,
        time as i32,
        SEQUENCE.fetch_add(1, Ordering::Relaxed),
    ]
}

pub(crate) fn tick(world: World<'_>) {
    if !HAS_PENDING.load(Ordering::Relaxed) {
        return;
    }
    let (Some(&host), Some(dimension)) = (HOST.get(), world.dimension_id()) else {
        return;
    };
    for _ in 0..JOBS_PER_TICK {
        let job = {
            let mut jobs = JOBS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(index) = jobs
                .pending
                .iter()
                .position(|job| job.dimension == dimension)
            else {
                HAS_PENDING.store(!jobs.pending.is_empty(), Ordering::Relaxed);
                return;
            };
            let Some(job) = jobs.pending.remove(index) else {
                return;
            };
            jobs.running.push(job.id);
            job
        };
        let player = job.player;
        let id = job.id;
        let next = host
            .entities
            .with_entity(world, player, |entity| advance(host, world, entity, job))
            .flatten();
        let mut jobs = JOBS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        jobs.running.retain(|task| *task != id);
        jobs.pending.extend(next);
        HAS_PENDING.store(!jobs.pending.is_empty(), Ordering::Relaxed);
        // Keep one job from repeating when the queue has one entry.
        if jobs.pending.len() <= 1 {
            return;
        }
    }
}

fn advance(host: Host, world: World<'_>, entity: Entity<'_>, mut job: Job) -> Option<Job> {
    let player = entity.as_player()?;
    if player.name() != job.owner || player.dimension() != job.dimension {
        return None;
    }
    let (slot, expected, map) = (0..36).chain([40]).find_map(|slot| {
        if entity.player_inventory_item(slot).as_deref() != Some(CAVE_MAP) {
            return None;
        }
        let expected = entity.player_inventory_stack(slot)?;
        let map = MapStack::decode(&expected)?;
        (map.job() == Some(job.id)).then_some((slot, expected, map))
    })?;
    let target = map.target();
    let replacement = match &mut job.phase {
        Phase::Search(search) => match search.advance(
            host.lookup,
            world,
            player.position().y.floor() as i32,
            target,
        ) {
            SearchResult::Pending => return Some(job),
            SearchResult::Found(position) => {
                let center = map_raster::center(host.lookup, world, position, target)?;
                let (bottom, _) = host.lookup.height_bounds(world)?;
                let raster = Raster::new(center, target, bottom, world.sea_level()?)?;
                job.phase = Phase::Raster(center, raster);
                return Some(job);
            }
            SearchResult::Exhausted(distance) => {
                player.send_message(&format!(
                    "Could not find the cave biome within {distance} blocks."
                ));
                map.clear_job()?
            }
            SearchResult::Unavailable => map.clear_job()?,
        },
        Phase::Raster(_, raster) => match raster.advance(host.lookup, world, target) {
            Some(true) => {
                let Phase::Raster(center, raster) = job.phase else {
                    return None;
                };
                map.fill(center, job.dimension, raster, i64::from(job.id[2]))?
            }
            Some(false) => return Some(job),
            None => map.clear_job()?,
        },
        Phase::Complete(replacement) => replacement.clone(),
    };
    if host.transactions.compare_equipped(
        world,
        entity,
        &[SlotEdit {
            slot,
            expected: &expected,
            replacement: &replacement,
        }],
        None,
    ) {
        return None;
    }
    job.phase = Phase::Complete(replacement);
    Some(job)
}

//! Steam 'n' Rails liquid-fuel definitions and fuel tank input filter.
use std::{
    collections::HashMap,
    panic::catch_unwind,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, abi,
    content::{ContentEvent, World},
    fluid_world,
    interaction::{BlockUseResult, UseBlock},
    resources,
    services::create_fluid_tanks,
    stacks, tags,
};
use serde::Deserialize;

use super::server_config::CONFIG;

pub(super) const TANK: &str = "railways:fuel_tank";
pub(super) const PORT: &str = crate::release_display_parts::portable_fuel_interface::BLOCK;
const DIRECTORY: &str = "railways_liquid_fuel";
const FURNACE_TICKS_PER_TRAIN_TICK: u32 = 40;
const FUEL_MEASURE: u32 = 100;

#[derive(Deserialize)]
struct Definition {
    fluids: Vec<String>,
    #[serde(default = "default_ticks")]
    fuel_ticks: u32,
    #[serde(default)]
    invalid: bool,
}

fn default_ticks() -> u32 {
    400
}

#[derive(Default)]
struct Fuels {
    generation: u64,
    fluids: HashMap<String, u32>,
    tags: HashMap<String, u32>,
}

static FUELS: Mutex<Option<Fuels>> = Mutex::new(None);

impl Fuels {
    fn load(resources: resources::Resources, generation: u64) -> Option<Self> {
        let mut book = Self {
            generation,
            ..Self::default()
        };
        for path in resources.list(DIRECTORY)? {
            if !path.ends_with(".json") {
                continue;
            }
            let Some(definition) = resources.read(&path).and_then(|data| {
                serde_json::from_slice::<Definition>(&data)
                    .inspect_err(|error| {
                        moddedmc_api::warn(&format!("Could not load {path}: {error}"))
                    })
                    .ok()
            }) else {
                continue;
            };
            let ticks = if definition.invalid {
                0
            } else {
                definition.fuel_ticks
            };
            for id in definition.fluids {
                if let Some(tag) = id.strip_prefix('#') {
                    book.tags.insert(tag.to_owned(), ticks);
                } else {
                    book.fluids.insert(id, ticks);
                }
            }
        }
        (resources.generation() == generation).then_some(book)
    }

    fn lookup(&self, fluid: &str) -> Option<u32> {
        let tags = tags::require().ok()?;
        self.tags
            .iter()
            .filter(|(tag, _)| tags.contains("fluid", tag, fluid))
            .min_by_key(|(tag, _)| *tag)
            .map(|(_, &ticks)| ticks)
            .or_else(|| self.fluids.get(fluid).copied())
    }
}

fn ticks(fluid: &str) -> Option<u32> {
    let resources = resources::require().ok()?;
    let generation = resources.generation();
    let mut cache = FUELS.lock().unwrap_or_else(PoisonError::into_inner);
    if generation != 0
        && cache
            .as_ref()
            .is_none_or(|book| book.generation != generation)
    {
        *cache = Fuels::load(resources, generation);
    }
    if let Some(ticks) = cache.as_ref().and_then(|book| book.lookup(fluid)) {
        return Some(ticks);
    }
    drop(cache);
    let bucket = match fluid {
        "minecraft:lava" | "minecraft:flowing_lava" => "minecraft:lava_bucket".to_owned(),
        _ => {
            fluid_world::require_registration()
                .ok()?
                .by_fluid(fluid)?
                .bucket
        }
    };
    let stack = fastnbt::to_bytes(&fastnbt::nbt!({"id": bucket, "count": 1})).ok()?;
    let (burn, _) = stacks::require().ok()?.fuel(&stack)?;
    (burn > 0).then_some(burn / FURNACE_TICKS_PER_TRAIN_TICK)
}

unsafe extern "C" fn accepts(fluid: abi::Str) -> bool {
    catch_unwind(|| {
        if fluid.ptr.is_null() || !(1..=256).contains(&fluid.len) {
            return false;
        }
        // SAFETY: Create borrows the live fluid ID until this callback returns.
        !CONFIG.realism.realistic_fuel_tanks || ticks(unsafe { fluid.str() }).is_some()
    })
    .unwrap_or(false)
}

pub(super) fn use_block(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    is_tank_state(context.state).then_some(())?;
    Some(create_fluid_tanks::require().ok()?.use_multiblock(context))
}

pub(super) fn events(world: World<'_>, time: u64, events: &[ContentEvent]) {
    if !events.is_empty()
        && let Ok(tanks) = create_fluid_tanks::require()
    {
        tanks.events(world, time, events);
    }
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    if is_tank_state(event.previous)
        && let Ok(tanks) = create_fluid_tanks::require()
    {
        tanks.replaced_multiblock(world, event);
    }
}

fn is_tank_state(state: u32) -> bool {
    moddedmc_api::content::require()
        .ok()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|selector| selector.split_once('[').is_some_and(|(id, _)| id == TANK))
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let tanks = create_fluid_tanks::require()?;
    tanks.require_multiblock_callbacks()?;
    fluid_world::require_registration()?;
    stacks::require()?.require_extension(stacks::StacksExtension::Fuel)
}

unsafe extern "C" fn train_fuel_ticks(fluid: abi::Str) -> u32 {
    catch_unwind(|| {
        if fluid.ptr.is_null() || !(1..=256).contains(&fluid.len) {
            return 0;
        }
        // SAFETY: Create borrows the fluid ID for this callback.
        ticks(unsafe { fluid.str() }).unwrap_or(0)
    })
    .unwrap_or(0)
}

pub(super) fn register() -> Result<(), RegistrationError> {
    let tanks = create_fluid_tanks::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let tracks = *super::TRACKS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: both callbacks borrow the fluid ID and the mod library remains loaded.
    if unsafe { tanks.declare_multiblock(TANK, accepts) }
        && tanks.declare_portable(PORT, TANK)
        && unsafe {
            tracks.declare_liquid_fuel(
                TANK,
                FUEL_MEASURE,
                CONFIG.realism.realistic_trains,
                train_fuel_ticks,
            )
        }
    {
        Ok(())
    } else {
        Err(RegistrationError::InvalidDefinition)
    }
}

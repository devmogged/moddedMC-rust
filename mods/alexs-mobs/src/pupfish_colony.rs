//! The release searches ungenerated overworld columns and saves the selected chunk.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    saved_data,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Deserialize, Serialize)]
enum Colony {
    Found([i32; 2]),
    Unavailable,
}

#[derive(Default)]
struct Search {
    selection: Option<Colony>,
    attempt: u64,
    start: Option<Instant>,
    next_tick: u64,
}

static KEY: OnceLock<saved_data::Key> = OnceLock::new();
static SEARCH: LazyLock<Mutex<HashMap<usize, Search>>> = LazyLock::new(Mutex::default);
static DONE_WORLD: AtomicUsize = AtomicUsize::new(0);

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    saved_data::require()?;
    let world = content::require()?;
    world.require_extension(WorldExtension::NoiseColumnTop)?;
    world.require_extension(WorldExtension::GenerationSeed)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = saved_data::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, "pupfish_colony")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)
}

fn load(world: World<'_>) -> Search {
    let selection = KEY.get().and_then(|&key| {
        serde_json::from_slice(&saved_data::require().ok()?.read(&world, key)?).ok()
    });
    Search {
        selection,
        ..Default::default()
    }
}

fn chunk_at(seed: u64, attempt: u64, distance: i32) -> [i32; 2] {
    // Java's Random masks the initial seed to 48 bits and rejects modulo bias.
    const SCALE: u64 = 0x5deece66d;
    const MASK: u64 = (1 << 48) - 1;
    let mut state = (seed.wrapping_add(attempt) ^ SCALE) & MASK;
    let bound = distance * 2;
    std::array::from_fn(|_| {
        loop {
            state = state.wrapping_mul(SCALE).wrapping_add(11) & MASK;
            let bits = (state >> 17) as i32;
            if (bound & (bound - 1)) == 0 {
                break (((i64::from(bits) * i64::from(bound)) >> 31) as i32 - distance) >> 4;
            }
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                break (value - distance) >> 4;
            }
        }
    })
}

pub(super) fn tick(world: World<'_>, now: u64) {
    let world_id = world.id();
    if world_id != 0 && DONE_WORLD.load(Ordering::Acquire) == world_id {
        return;
    }
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let (restrict, distance) = super::config::pupfish_colony();
    if !restrict {
        return;
    }
    let (expired, attempt) = {
        let mut searches = SEARCH.lock().unwrap_or_else(PoisonError::into_inner);
        let state = searches.entry(world_id).or_insert_with(|| load(world));
        if state.selection.is_some() {
            if world_id != 0 {
                DONE_WORLD.store(world_id, Ordering::Release);
            }
            return;
        }
        if now < state.next_tick {
            return;
        }
        state.next_tick = now.saturating_add(10);
        let attempt = state.attempt;
        state.attempt = attempt.saturating_add(1);
        (
            state.start.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(360),
            attempt,
        )
    };
    let selection = if expired {
        Colony::Unavailable
    } else {
        let Some(seed) = world.generation_seed() else {
            return;
        };
        let [x, z] = chunk_at(seed, attempt, distance);
        let [center_x, center_z] = [x, z].map(|axis| axis * 16 + 8);
        if !world
            .noise_column_top(center_x, center_z, "minecraft:water")
            .is_some_and(|height| (32..63).contains(&height))
        {
            return;
        }
        Colony::Found([x, z])
    };
    let (Ok(data), Some(&key), Ok(bytes)) = (
        saved_data::require(),
        KEY.get(),
        serde_json::to_vec(&selection),
    ) else {
        return;
    };
    if data.write(&world, key, &bytes) {
        if let Some(state) = SEARCH
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&world_id)
        {
            state.selection = Some(selection);
        }
        if world_id != 0 {
            DONE_WORLD.store(world_id, Ordering::Release);
        }
        if let Colony::Found([x, z]) = selection {
            moddedmc_api::info(&format!("Pupfish spawning chunk: {x}, {z}"));
        }
    }
}

pub(super) fn permits(world: World<'_>, mut pos: Pos) -> bool {
    let chunk = [pos.x >> 4, pos.z >> 4];
    let selected = SEARCH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(world.id())
        .or_insert_with(|| load(world))
        .selection;
    if !matches!(selected, Some(Colony::Found(at)) if at == chunk) {
        return false;
    }
    let Some(sea_level) = world.sea_level() else {
        return false;
    };
    let water = |pos| {
        world
            .fluid_id(pos)
            .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
    };
    if !water(pos) {
        return false;
    }
    while pos.y < sea_level && water(pos) {
        pos.y += 1;
    }
    pos.y < sea_level && !world.can_see_sky(pos)
}

pub(super) fn locator_target(world: World<'_>, player: Pos) -> Option<Pos> {
    let selection = SEARCH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&world.id())
        .and_then(|state| state.selection)
        .or_else(|| load(world).selection);
    let Some(Colony::Found([x, z])) = selection else {
        return None;
    };
    (player.x >> 4 != x || player.z >> 4 != z).then_some(Pos {
        x: x * 16 + 8,
        y: player.y,
        z: z * 16 + 8,
    })
}

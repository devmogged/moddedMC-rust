//! Redstone-driven Nuclear Siren output and natural cinder pedestals.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Content, ContentEvent, World, WorldExtension},
    stacks::{self, Displays, ItemDisplay},
    worldgen_configured_features::{Context, Region},
};

pub(crate) const ID: &str = "alexscaves:nuclear_siren";
const IDLE_MODEL: &str = "alexscaves:moddedmc/parts/nuclear_siren_idle";
const SOUND_MODEL: &str = "alexscaves:moddedmc/parts/nuclear_siren_loop";
const FADE_TICKS: u64 = 20;

struct Emitter {
    id: i32,
    powered: bool,
    full_volume_at: Option<u64>,
}

type DimensionEmitters = HashMap<&'static str, HashMap<Pos, Emitter>>;
static EMITTERS: LazyLock<Mutex<DimensionEmitters>> = LazyLock::new(Mutex::default);
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
struct Markers {
    idle: Vec<u8>,
    starting: Vec<u8>,
    active: Vec<u8>,
}
static MARKERS: OnceLock<Markers> = OnceLock::new();

static STATES: OnceLock<[[Option<u32>; 2]; 2]> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_comparator_output()?;
    content.require_extension(WorldExtension::ComparatorOutputUpdate)?;
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let marker = |model: &str, full_volume| {
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {
                "minecraft:item_model": model,
                "minecraft:custom_data": {"moddedmc:loop_full_volume": full_volume}
            }
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)
    };
    MARKERS
        .set(Markers {
            idle: marker(IDLE_MODEL, 0i8)?,
            starting: marker(SOUND_MODEL, 0i8)?,
            active: marker(SOUND_MODEL, 1i8)?,
        })
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    for powered in [false, true] {
        for wet in [false, true] {
            content.set_comparator_output(
                registry,
                &format!("{ID}[powered={powered},waterlogged={wet}]"),
                if powered { 15 } else { 0 },
            )?;
        }
    }
    Ok(())
}

fn power(state: u32) -> Option<bool> {
    let content = crate::CONTENT.get()?;
    let states = STATES.get_or_init(|| {
        [false, true].map(|powered| {
            [false, true]
                .map(|wet| content.state(&format!("{ID}[powered={powered},waterlogged={wet}]")))
        })
    });
    if states[1].contains(&Some(state)) {
        Some(true)
    } else {
        states[0].contains(&Some(state)).then_some(false)
    }
}

pub(crate) fn tick(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    let (Some(&displays), Some(markers), Some(dimension)) =
        (DISPLAYS.get(), MARKERS.get(), world.dimension_id())
    else {
        return;
    };
    let mut by_dimension = EMITTERS.lock().unwrap_or_else(PoisonError::into_inner);
    let emitters = by_dimension.entry(dimension).or_default();
    for event in events {
        let powered = power(event.state);
        let unloaded = event.reason == content::UNLOADED;
        let pos = event.position;
        if !unloaded && (power(event.previous) == Some(true)) != (powered == Some(true)) {
            world.update_comparator_output(pos);
        }
        let Some(powered) = powered.filter(|_| !unloaded) else {
            if let Some(emitter) = emitters.remove(&pos) {
                displays.remove(world, emitter.id);
            }
            continue;
        };
        // The client block entity ages while silent. Keep its clock through power changes.
        let starting = powered && event.reason != content::LOADED;
        let marker = if !powered {
            &markers.idle
        } else if starting {
            &markers.starting
        } else {
            &markers.active
        };
        let full_volume_at = starting.then(|| tick.saturating_add(FADE_TICKS));
        if let Some(emitter) = emitters.get_mut(&pos) {
            if emitter.powered == powered {
                continue;
            }
            if displays.set_item(world, emitter.id, marker) {
                emitter.powered = powered;
                emitter.full_volume_at = full_volume_at;
                continue;
            }
            emitters.remove(&pos);
        }
        if let Some(id) = displays.spawn_item(
            world,
            marker,
            &ItemDisplay {
                position: [pos.x, pos.y, pos.z].map(|value| f64::from(value) + 0.5),
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
                context: 0,
                interpolation: 0,
            },
        ) {
            emitters.insert(
                pos,
                Emitter {
                    id,
                    powered,
                    full_volume_at,
                },
            );
        }
    }
    emitters.retain(|_, emitter| {
        if emitter
            .full_volume_at
            .is_some_and(|deadline| tick >= deadline)
        {
            emitter.full_volume_at = None;
            return displays.set_item(world, emitter.id, &markers.active);
        }
        true
    });
}

pub(crate) fn generate(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let mut pos = context.origin;
    if !region.face_sturdy(
        Pos {
            y: pos.y - 1,
            ..pos
        },
        1,
    ) {
        return false;
    }
    let [Some(cinder), Some(wall), Some(fence), Some(siren)] = [
        "alexscaves:cinder_block",
        "alexscaves:cinder_block_wall[up=true,east=none,north=none,south=none,west=none,waterlogged=false]",
        "minecraft:dark_oak_fence",
        "alexscaves:nuclear_siren[powered=false,waterlogged=false]",
    ]
    .map(|id| content.state(id))
    else {
        return false;
    };
    let mut concrete = 0;
    while let Some(old) = region.read(pos) {
        if concrete > 0
            && !region.has_water(pos)
            && !crate::worldgen::block_id(old)
                .is_some_and(|id| matches!(id.as_str(), "alexscaves:acid" | "minecraft:lava"))
        {
            break;
        }
        region.replace(pos, old, cinder);
        pos.y += 1;
        concrete += 1;
    }
    if let Some(old) = region.read(pos) {
        region.replace(pos, old, wall);
    }
    pos.y += 1;
    let mut fences = 0;
    while fences < 1 + crate::worldgen::roll(region, 2) {
        if let Some(old) = region.read(pos) {
            region.replace(pos, old, fence);
        }
        pos.y += 1;
        fences += 1;
    }
    region
        .read(pos)
        .is_some_and(|old| region.replace(pos, old, siren))
}

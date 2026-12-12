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
const SOUND_MODEL: &str = "alexscaves:moddedmc/parts/nuclear_siren_loop";
const FADE_TICKS: u64 = 20;

struct Emitter {
    id: i32,
    full_volume_at: Option<u64>,
}

type DimensionEmitters = HashMap<&'static str, HashMap<Pos, Emitter>>;
static EMITTERS: LazyLock<Mutex<DimensionEmitters>> = LazyLock::new(Mutex::default);
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static MARKERS: OnceLock<[Vec<u8>; 2]> = OnceLock::new();

static POWERED_STATES: OnceLock<[Option<u32>; 2]> = OnceLock::new();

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
    let marker = |full_volume| {
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {
                "minecraft:item_model": SOUND_MODEL,
                "minecraft:custom_data": {"moddedmc:loop_full_volume": full_volume}
            }
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)
    };
    MARKERS
        .set([marker(0i8)?, marker(1i8)?])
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

fn is_powered(state: u32) -> bool {
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    POWERED_STATES
        .get_or_init(|| {
            [false, true].map(|wet| content.state(&format!("{ID}[powered=true,waterlogged={wet}]")))
        })
        .contains(&Some(state))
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
        let powered = is_powered(event.state);
        let was_powered = is_powered(event.previous);
        let unloaded = event.reason == content::UNLOADED;
        if !unloaded && was_powered != powered {
            world.update_comparator_output(event.position);
        }
        if unloaded || !powered {
            if let Some(emitter) = emitters.remove(&event.position) {
                displays.remove(world, emitter.id);
            }
        } else if let std::collections::hash_map::Entry::Vacant(entry) =
            emitters.entry(event.position)
        {
            let pos = event.position;
            let loaded_powered = event.reason == content::LOADED;
            if let Some(id) = displays.spawn_item(
                world,
                &markers[usize::from(loaded_powered)],
                &ItemDisplay {
                    position: [pos.x, pos.y, pos.z].map(|value| f64::from(value) + 0.5),
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                    context: 0,
                    interpolation: 0,
                },
            ) {
                entry.insert(Emitter {
                    id,
                    full_volume_at: (!loaded_powered).then(|| tick.saturating_add(FADE_TICKS)),
                });
            }
        }
    }
    emitters.retain(|_, emitter| {
        if emitter
            .full_volume_at
            .is_some_and(|deadline| tick >= deadline)
        {
            emitter.full_volume_at = None;
            return displays.set_item(world, emitter.id, &markers[1]);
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

//! Released Gobthumper cadence and its live Gum Worm attraction.
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{ENTITY_ALIVE, SOUND_BLOCKS},
    content::{Content, World, WorldExtension},
    effects,
    entities::{self, Entity},
    mobs, tags,
};

use crate::release_saved_fields::gobthumper::SavedFields;

pub(crate) const ID: &str = crate::release_machine_owners::GOBTHUMPER[0];
use crate::gum_worm::ID as WORM;
const IMPENETRABLE: &str = "alexscaves:gum_worm_blocks_digging";
const LURE: &str = "alexscaves:gobthumper_lure";
const SUMMON: &str = "alexscaves:gum_worm_summon";
const THUMP: &str = "alexscaves:gobthumper_thump";
type Nbt = BTreeMap<String, Value>;

#[derive(Clone, Copy, Default)]
struct Clock {
    incarnation: u64,
    latest: i64,
    elapsed: i32,
    down: bool,
}

type Clocks = BTreeMap<(&'static str, i32, i32, i32), Clock>;
static CLOCKS: Mutex<Clocks> = Mutex::new(BTreeMap::new());

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::BlockSolid)?;
    content.require_extension(WorldExtension::ContentEntityReplacement)?;
    content.require_extension(WorldExtension::FluidId)?;
    content.require_extension(WorldExtension::Random)?;
    content.require_active_entity_tick_end()?;
    tags::require()?;
    effects::require()?;
    Ok(())
}

pub(crate) fn is_thumper(state: u32) -> bool {
    crate::worldgen::block_id(state).is_some_and(|id| id == ID)
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Lure {
    #[serde(rename = "GobthumperX")]
    x: i32,
    #[serde(rename = "GobthumperY")]
    y: i32,
    #[serde(rename = "GobthumperZ")]
    z: i32,
}

pub(crate) fn lure(worm: Entity<'_>) -> Option<Pos> {
    let Lure { x, y, z } = fastnbt::from_bytes(&worm.data(LURE)?).ok()?;
    Some(Pos { x, y, z })
}

pub(crate) fn clear_lure(worm: Entity<'_>) {
    worm.set_data(LURE, &[]);
}

pub(crate) fn consume(world: World<'_>, at: Pos, state: u32) -> bool {
    // Original goal destroys its own exact lure even with mobGriefing false.
    // Compare the complete custom block entity, not a same-type replacement.
    let Some(before) = world.entity_snapshot(at) else {
        return false;
    };
    if before.state != state || !is_thumper(state) {
        return false;
    }
    let fluid = world.fluid_id(at);
    let remains = if fluid.as_deref() == Some("minecraft:water") {
        "minecraft:water"
    } else {
        "minecraft:air"
    };
    crate::CONTENT
        .get()
        .and_then(|content| content.state(remains))
        .is_some_and(|next| world.compare_replace_entity(at, &before, next, None))
}

fn pulsed(world: World<'_>, now: i64, at: Pos, incarnation: u64) -> bool {
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let mut clocks = CLOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    if now.rem_euclid(256) == 0 {
        clocks.retain(|(owner, _, _, _), clock| {
            *owner != dimension || now.saturating_sub(clock.latest) <= 256
        });
    }
    let clock = clocks.entry((dimension, at.x, at.y, at.z)).or_default();
    if clock.incarnation != incarnation
        || now < clock.latest
        || now.saturating_sub(clock.latest) > 256
    {
        *clock = Clock {
            incarnation,
            latest: now,
            ..Clock::default()
        };
    } else if now == clock.latest {
        return false;
    }
    clock.latest = now;
    clock.elapsed = clock.elapsed.wrapping_add(1);
    // Original 2.0.2: float multiply, Java double sin, and the float 0.1 threshold.
    let down = f64::from(clock.elapsed as f32 * 0.7_f32).sin() <= f64::from(0.1_f32);
    let pulse = down && !clock.down;
    clock.down = down;
    pulse
}

fn choose_site(world: World<'_>, at: Pos) -> Option<Pos> {
    let bottom = world.min_y()?.checked_add(2)?;
    let tags = tags::require().ok()?;
    for _ in 0..15 {
        let dx = world.random_int(200)? - 100;
        let dz = world.random_int(200)? - 100;
        let mut candidate = at.offset(dx, -30, dz);
        candidate.y = candidate.y.max(bottom);
        if world.block_solid(candidate) == Some(true)
            && world
                .block_state(candidate)
                .and_then(crate::worldgen::block_id)
                .is_some_and(|id| !tags.contains("block", IMPENETRABLE, &id))
        {
            return Some(candidate);
        }
    }
    None
}

fn point_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn nearest(world: World<'_>, at: Pos) -> Option<i32> {
    let api = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let min = [at.x, at.y, at.z].map(|x| f64::from(x) - 200.);
    let max = [at.x, at.y, at.z].map(|x| f64::from(x) + 201.);
    api.entities_matching(world, min, max, -1, 0)
        .into_iter()
        .filter_map(|id| {
            api.with_entity(world, id, |entity| {
                if mobs.kind(entity) != Some(WORM) || entity.flags() & ENTITY_ALIVE == 0 {
                    return None;
                }
                Some((id, point_distance(at.center(), entity.view()?.position)))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn resolved(world: World<'_>, id: i32, at: Pos) -> Option<bool> {
    let api = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let lure = fastnbt::to_bytes(&Lure {
        x: at.x,
        y: at.y,
        z: at.z,
    })
    .ok()?;
    api.with_entity(world, id, |entity| {
        if mobs.kind(entity) != Some(WORM) || entity.flags() & ENTITY_ALIVE == 0 {
            return false;
        }
        entity.set_data(LURE, &lure)
    })
}

fn summon(world: World<'_>, at: Pos) -> Option<i32> {
    let api = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let site = choose_site(world, at)?;
    let mut spawn = site.center();
    spawn[1] = f64::from(site.y);
    let id = mobs.spawn(world, WORM, spawn)?;
    api.with_entity(world, id, |entity| {
        let written = fastnbt::to_bytes(&fastnbt::nbt!({"TempSummon": true}))
            .is_ok_and(|data| entity.set_data(SUMMON, &data));
        if !written {
            entity.discard();
        }
        written.then_some(id)
    })?
}

pub(crate) fn tick(world: World<'_>, now: i64, at: Pos, state: u32, incarnation: u64) {
    if !pulsed(world, now, at, incarnation) {
        return;
    }
    let Some(before) = world.entity_snapshot(at) else {
        return;
    };
    if before.incarnation != incarnation || before.state != state {
        return;
    }
    let Ok(mut nbt) = fastnbt::from_bytes::<Nbt>(&before.nbt) else {
        return;
    };
    if let Ok(api) = effects::require() {
        api.play_sound(world, at.center(), THUMP, SOUND_BLOCKS, 1., 1.);
    }
    let old = SavedFields::read(&nbt).summoned;
    if old > 0 && resolved(world, old, at) == Some(true) {
        return;
    }
    // The release first binds its nearest loaded living worm. It draws 15
    // underground candidates only when none exists, never forcing more chunks.
    let Some(summoned) = nearest(world, at).or_else(|| summon(world, at)) else {
        return;
    };
    SavedFields { summoned }.write_to(&mut nbt);
    if let Ok(after) = fastnbt::to_bytes(&nbt) {
        world.compare_entity(at, &before, &after);
    }
}

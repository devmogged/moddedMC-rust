//! Released Fissure Primal Magma closes only after the loaded boss loses its viewers.
use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    abi::{BlockUpdate, SOUND_BLOCKS, UPDATE_ALL},
    block_ticks::{self, ScheduledBlock},
    content::{self, Content, World},
    effects, mobs, tags,
};

pub const ID: &str = "alexscaves:fissure_primal_magma";
pub const REGENERATES: &str = "alexscaves:regenerates_after_primordial_boss_fight";
const CLOSE: &str = "alexscaves:primal_magma_fissure_close";

struct States {
    fissures: [u32; 5],
    air: [u32; 3],
    grass: u32,
    moss: u32,
    dirt: u32,
    basalt: u32,
}

static STATES: OnceLock<States> = OnceLock::new();

fn states() -> Option<&'static States> {
    if let Some(states) = STATES.get() {
        return Some(states);
    }
    let content = content::require().ok()?;
    let states = States {
        fissures: [
            content.state("alexscaves:fissure_primal_magma[regen_height=0]")?,
            content.state("alexscaves:fissure_primal_magma[regen_height=1]")?,
            content.state("alexscaves:fissure_primal_magma[regen_height=2]")?,
            content.state("alexscaves:fissure_primal_magma[regen_height=3]")?,
            content.state("alexscaves:fissure_primal_magma[regen_height=4]")?,
        ],
        air: [
            content.state("minecraft:air")?,
            content.state("minecraft:cave_air")?,
            content.state("minecraft:void_air")?,
        ],
        grass: content.state("minecraft:grass_block")?,
        moss: content.state("minecraft:moss_block")?,
        dirt: content.state("minecraft:dirt")?,
        basalt: content.state("alexscaves:flood_basalt")?,
    };
    let _ = STATES.set(states);
    STATES.get()
}

pub fn initial_state() -> Option<u32> {
    Some(states()?.fissures[0])
}

pub struct Fissure;

impl ScheduledBlock for Fissure {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(schedule_neighbor);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        random_tick(world, pos, state);
    }
}

fn schedule_neighbor(world: World<'_>, pos: Pos, state: u32) {
    if super::enabled()
        && states().is_some_and(|states| states.fissures.contains(&state))
        && let Ok(ticks) = block_ticks::require()
    {
        ticks.schedule(world, pos, 2);
    }
}

pub fn random_tick(world: World<'_>, pos: Pos, state: u32) -> bool {
    if !super::enabled() {
        return false;
    }
    let Some(states) = states() else {
        return false;
    };
    let Some(height) = states.fissures.iter().position(|&id| id == state) else {
        return false;
    };
    if mobs::require()
        .ok()
        .and_then(|api| api.has_tracked_living_kind(world, crate::luxtructosaurus::ID))
        == Some(false)
    {
        regenerate(world, pos, state, height, states);
    }
    true
}

fn block_id(content: Content, state: u32) -> Option<String> {
    let selector = content.describe_state(state)?;
    Some(selector.split('[').next()?.to_owned())
}

fn offset(pos: Pos, delta: [i32; 3]) -> Option<Pos> {
    Some(Pos {
        x: pos.x.checked_add(delta[0])?,
        y: pos.y.checked_add(delta[1])?,
        z: pos.z.checked_add(delta[2])?,
    })
}

fn lowest_beneath(world: World<'_>, mut pos: Pos, states: &States) -> Option<u32> {
    let minimum = world.min_y()?;
    loop {
        let state = world.block_state(pos)?;
        if pos.y <= minimum || !states.fissures.contains(&state) {
            return Some(state);
        }
        pos = offset(pos, [0, -1, 0])?;
    }
}

fn regeneration_state(
    world: World<'_>,
    base: Pos,
    pos: Pos,
    states: &States,
    content: Content,
    tags: tags::Tags,
) -> Option<u32> {
    let mut neighbors = Vec::with_capacity(6);
    let (mut grass, mut moss, mut dirt) = (false, false, false);
    for delta in [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ] {
        let state = world.block_state(offset(pos, delta)?)?;
        let id = block_id(content, state)?;
        if id != ID && tags.contains("block", REGENERATES, &id) {
            grass |= id == "minecraft:grass_block";
            moss |= id == "minecraft:moss_block";
            dirt |= id == "minecraft:dirt";
            neighbors.push(state);
        }
    }
    if grass {
        return Some(states.grass);
    }
    if moss {
        return Some(states.moss);
    }
    if dirt {
        return Some(states.dirt);
    }
    if !neighbors.is_empty() {
        let count = i32::try_from(neighbors.len()).ok()?;
        let index = usize::try_from(world.random_int(count)?).ok()?;
        return neighbors.get(index).copied();
    }
    let below = lowest_beneath(world, base, states)?;
    let id = block_id(content, below)?;
    Some(if tags.contains("block", REGENERATES, &id) {
        below
    } else {
        states.basalt
    })
}

fn regenerate(world: World<'_>, base: Pos, expected: u32, height: usize, states: &States) {
    let (Ok(content), Ok(tags)) = (content::require(), tags::require()) else {
        return;
    };
    let mut changed = false;
    for layer in 0..=height {
        let Ok(layer) = i32::try_from(layer) else {
            break;
        };
        let Some(pos) = offset(base, [0, layer, 0]) else {
            break;
        };
        let Some(current) = world.block_state(pos) else {
            break;
        };
        if layer == 0 && current != expected {
            return;
        }
        if layer != 0 && !states.air.contains(&current) {
            continue;
        }
        let Some(next) = regeneration_state(world, base, pos, states, content, tags) else {
            // Do not load an unknown neighboring column or guess a replacement.
            break;
        };
        let applied = world.compare_transition(
            BlockUpdate {
                position: pos,
                state: next,
                flags: UPDATE_ALL,
            },
            current,
            None,
        );
        if layer == 0 && !applied {
            return;
        }
        changed |= applied;
    }
    if changed && world.random_int(2) == Some(0) && let Ok(fx) = effects::require() {
        fx.play_sound(
            world,
            [base.x, base.y, base.z].map(|axis| f64::from(axis) + 0.5),
            CLOSE,
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
}

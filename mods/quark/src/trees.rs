//! Live saplings and naturally generated trees use the same trunk and canopy plan.
use std::{cell::Cell, collections::HashSet, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{BlockUpdate, Content, UPDATE_CLIENTS, World, WorldExtension},
    effects::{self, Effects},
    tags::{self, Tags},
    worldgen_features::{self, Features},
    worldgen_lookup::{self, WorldgenLookup},
    worldgen_sampling::{self, Sampling},
};

use rand::Rng;

use crate::{CONTENT, foliage, world_generation::JavaRandom};

mod generation;
mod plan;
pub(crate) use generation::{generate, handles, source};

struct Host {
    lookup: WorldgenLookup,
    effects: Effects,
    features: Features,
    sampling: Sampling,
    tags: Tags,
    trees: Vec<Family>,
    natural: Vec<generation::Blossom>,
}

static HOST: OnceLock<Host> = OnceLock::new();
static TERRAIN: OnceLock<Terrain> = OnceLock::new();

struct Family {
    path: &'static str,
    states: OnceLock<States>,
}

struct States {
    sapling: [u32; 2],
    log: [u32; 3],
    leaves: [[u32; 2]; 7],
}

impl Family {
    fn ancient(&self) -> bool {
        self.path == "ancient"
    }

    fn base_height(&self) -> i32 {
        if self.ancient() { 17 } else { 8 }
    }

    fn states(&self) -> Option<&States> {
        if let Some(states) = self.states.get() {
            return Some(states);
        }
        let content = CONTENT.get()?;
        let root = if self.ancient() { "ancient" } else { "blossom" };
        let path = self.path;
        let mut log = [0; 3];
        for (slot, axis) in log.iter_mut().zip(["x", "y", "z"]) {
            *slot = content.state(&format!("quark:{root}_log[axis={axis}]"))?;
        }
        let mut leaves = [[0; 2]; 7];
        for (index, pair) in leaves.iter_mut().enumerate() {
            let distance = index + 1;
            for (slot, wet) in pair.iter_mut().zip([false, true]) {
                *slot = content.state(&format!(
                    "quark:{path}_leaves[distance={distance},persistent=false,waterlogged={wet}]"
                ))?;
            }
        }
        let sapling = [
            content.state(&format!("quark:{path}_sapling[stage=0]"))?,
            content.state(&format!("quark:{path}_sapling[stage=1]"))?,
        ];
        Some(self.states.get_or_init(|| States {
            sapling,
            log,
            leaves,
        }))
    }
}

struct Terrain {
    sampling: Sampling,
    dirt: u32,
    farmland: u32,
    grass: u32,
    mycelium: u32,
    soils: HashSet<u32>,
    replaceable: HashSet<u32>,
    logs: HashSet<u32>,
    leaves: HashSet<u32>,
}

impl Terrain {
    fn get(host: &Host) -> Option<&'static Self> {
        if let Some(t) = TERRAIN.get() {
            return Some(t);
        }
        let content = CONTENT.get()?;
        let tag = |name| -> Option<HashSet<u32>> {
            Some(
                host.tags
                    .values("block", name)?
                    .iter()
                    .filter_map(|name| content.state(name))
                    .collect(),
            )
        };
        let terrain = Self {
            sampling: host.sampling,
            dirt: content.state("minecraft:dirt")?,
            farmland: content.state("minecraft:farmland")?,
            grass: content.state("minecraft:grass_block")?,
            mycelium: content.state("minecraft:mycelium")?,
            // In 26.3, #dirt no longer includes grass blocks, podzol or moss.
            soils: tag("minecraft:supports_vegetation")?,
            replaceable: tag("minecraft:replaceable_by_trees")?,
            logs: tag("minecraft:logs")?,
            leaves: tag("minecraft:leaves")?,
        };
        Some(TERRAIN.get_or_init(|| terrain))
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let trees: Vec<_> = foliage::enabled()
        .map(|tree| Family {
            path: tree.path,
            states: OnceLock::new(),
        })
        .collect();
    if trees.is_empty() {
        return Ok(());
    }
    content.require_random_tick()?;
    for extension in [
        WorldExtension::Random,
        WorldExtension::RandomDistributions,
        WorldExtension::RawBrightness,
        WorldExtension::SkyLight,
        WorldExtension::CompareTransition,
        WorldExtension::DescribeState,
    ] {
        content.require_extension(extension)?;
    }
    let features = worldgen_features::require()?;
    features.require_generator_biomes()?;
    features.require_terrain()?;
    let natural = generation::load(&trees);
    let _ = HOST.set(Host {
        lookup: worldgen_lookup::require()?,
        effects: effects::require()?,
        features,
        sampling: worldgen_sampling::require()?,
        tags: tags::require()?,
        trees,
        natural,
    });
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    ticks: &mut Vec<String>,
) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return Ok(());
    };
    ticks.extend(
        host.trees
            .iter()
            .map(|t| format!("quark:{}_sapling", t.path)),
    );
    generation::register(host, reg)
}

fn sapling(state: u32) -> Option<(&'static Host, &'static Family, &'static States)> {
    let host = HOST.get()?;
    host.trees.iter().find_map(|tree| {
        let states = tree.states()?;
        states
            .sapling
            .contains(&state)
            .then_some((host, tree, states))
    })
}

pub(crate) fn random_tick(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some((host, tree, states)) = sapling(state) else {
        return false;
    };
    if let Some(darken) = world.sky_darken()
        && world
            .raw_brightness(pos.offset(0, 1, 0), darken)
            .is_some_and(|v| v >= 9)
        && world.random_int(7) == Some(0)
    {
        advance(world, pos, state, host, tree, states);
    }
    true
}

pub(crate) fn bonemeal(world: World<'_>, pos: Pos, state: u32) -> bool {
    let Some((host, tree, states)) = sapling(state) else {
        return false;
    };
    if !host
        .lookup
        .height_bounds(world)
        .is_some_and(|(_, top)| pos.y + tree.base_height() < top)
    {
        return false;
    }
    // SaplingBlock still consumes the application when its growth roll fails.
    if world.random_float().is_some_and(|roll| roll < 0.45) {
        advance(world, pos, state, host, tree, states);
    }
    // Event 1505 provides sound, but the client does not recognize native
    // saplings as BonemealableBlock. A grown trunk no longer gets particles.
    if world
        .block_state(pos)
        .is_some_and(|id| states.sapling.contains(&id))
    {
        let mut rng = rand::rng();
        for _ in 0..15 {
            let at = [
                f64::from(pos.x) + rng.random::<f64>(),
                f64::from(pos.y) + rng.random::<f64>() * 0.75,
                f64::from(pos.z) + rng.random::<f64>(),
            ];
            host.effects
                .particles(world, "minecraft:happy_villager", at, [0.0; 3], 0.02, 1);
        }
    }
    true
}

fn advance(world: World<'_>, pos: Pos, state: u32, host: &Host, tree: &Family, states: &States) {
    if state == states.sapling[0] {
        world.compare_transition(
            BlockUpdate {
                position: pos,
                state: states.sapling[1],
                flags: UPDATE_CLIENTS,
            },
            state,
            None,
        );
        return;
    }
    let Some(bounds) = host.lookup.height_bounds(world) else {
        return;
    };
    let Some(terrain) = Terrain::get(host) else {
        return;
    };
    if world.block_state(pos) != Some(state) {
        return;
    }
    // TreeGrower restores the original sapling on failure. Plan first so a
    // blocked tree never leaves a hole or sends a spurious removal packet.
    let unloaded = Cell::new(false);
    let Some(changes) = plan::tree(
        tree,
        terrain,
        pos,
        bounds,
        |p| {
            let state = world.block_state(p);
            if state.is_none() && (bounds.0..bounds.1).contains(&p.y) {
                unloaded.set(true);
            }
            state
        },
        &mut Random::Live(world),
    ) else {
        return;
    };
    if !unloaded.get() && world.block_state(pos) == Some(state) {
        world.write(&changes);
    }
}

enum Random<'a> {
    Live(World<'a>),
    Decoration(JavaRandom),
}

impl Random<'_> {
    fn int(&mut self, bound: i32) -> Option<i32> {
        match self {
            Self::Live(world) => world.random_int(bound),
            Self::Decoration(random) => Some(random.next_int(bound)),
        }
    }
    fn float(&mut self) -> Option<f32> {
        match self {
            Self::Live(world) => world.random_float(),
            Self::Decoration(random) => Some(random.next_float()),
        }
    }
}

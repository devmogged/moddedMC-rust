//! Server ticks, water avoidance and bonemeal for the released chorus plants.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_ticks::{self, BlockTicks, ScheduledBlock},
    content::{BlockUpdate, Content, UPDATE_ALL, World, WorldExtension},
    effects::{self, Effects, SOUND_BLOCKS},
    entities::{self, ENTITY_LIVING, ENTITY_PLAYER, Entities, EntitiesExtension, Entity},
    mobs::{self, Mobs},
};

use crate::{CONTENT, module_enabled};

const CONFIG: &str = "chorus-vegetation.json";
const WEEDS: &str = "quark:chorus_weeds";
const TWIST: &str = "quark:chorus_twist";
const NEIGHBORS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

struct Host {
    ticks: BlockTicks,
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
    passive_teleport_chance: f64,
    endermite_spawn_chance: f64,
    teleport_duplication_chance: f64,
}

static HOST: OnceLock<Host> = OnceLock::new();
static STATES: OnceLock<States> = OnceLock::new();

struct States {
    weeds: u32,
    twist: u32,
    end_stone: u32,
    air: u32,
    other_air: [Option<u32>; 2],
}

impl States {
    fn get() -> Option<&'static Self> {
        if let Some(states) = STATES.get() {
            return Some(states);
        }
        let content = CONTENT.get()?;
        let states = Self {
            weeds: content.state(WEEDS)?,
            twist: content.state(TWIST)?,
            end_stone: content.state("minecraft:end_stone")?,
            air: content.state("minecraft:air")?,
            other_air: ["minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id)),
        };
        Some(STATES.get_or_init(|| states))
    }

    fn is_air(&self, state: u32) -> bool {
        state == self.air || self.other_air.contains(&Some(state))
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if module_enabled(CONFIG) {
        content.require_random_tick()?;
        for extension in [
            WorldExtension::Random,
            WorldExtension::RandomDistributions,
            WorldExtension::CompareTransition,
        ] {
            content.require_extension(extension)?;
        }
        let ticks = block_ticks::require()?;
        ticks.require_neighbor()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Movement)?;
        let value = std::fs::read_to_string(moddedmc_api::data_dir().join(CONFIG))
            .ok()
            .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok());
        let chance = |key, default| {
            value
                .as_ref()
                .and_then(|config| config.get(key)?.as_f64())
                .unwrap_or(default)
        };
        let _ = HOST.set(Host {
            ticks,
            entities,
            mobs: mobs::require()?,
            effects: effects::require()?,
            passive_teleport_chance: chance("passiveTeleportChance", 0.2),
            endermite_spawn_chance: chance("endermiteSpawnChance", 0.01),
            teleport_duplication_chance: chance("teleportDuplicationChance", 0.01),
        });
    }
    Ok(())
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let Some(host) = HOST.get() else {
        return Ok(());
    };
    for id in [WEEDS, TWIST] {
        host.ticks.register::<ChorusBlock>(registry, id)?;
    }
    content.on_random_tick(registry, &[WEEDS, TWIST], random_tick)?;
    host.entities.on_entity_inside(registry, entity_inside)
}

fn offset(pos: Pos, [x, y, z]: [i32; 3]) -> Pos {
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ]
}

fn read(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [0];
    world.read(&[pos], &mut state).then_some(state[0])
}

fn write(world: World<'_>, pos: Pos, old: u32, next: u32) -> bool {
    world.compare_transition(
        BlockUpdate {
            position: pos,
            state: next,
            flags: UPDATE_ALL,
        },
        old,
        None,
    )
}

fn teleport(world: World<'_>, pos: Pos, state: u32, range: i32, growth_chance: f64) -> Option<Pos> {
    let (host, states) = HOST.get().zip(States::get())?;
    if read(world, pos) != Some(state) {
        return None;
    }
    let (x, z) = loop {
        let x = world.random_int(range + 1)? - range / 2;
        let z = world.random_int(range + 1)? - range / 2;
        if x != 0 || z != 0 {
            break (x, z);
        }
    };
    let mut ground = offset(pos, [x, 10, z]);
    for _ in 0..20 {
        if read(world, ground) == Some(states.end_stone) {
            break;
        }
        ground.y -= 1;
    }
    if read(world, ground) != Some(states.end_stone) {
        return None;
    }
    let dest = offset(ground, [0, 1, 0]);
    let old = read(world, dest).filter(|state| states.is_air(*state))?;
    if !write(world, dest, old, state) {
        return None;
    }
    if world
        .random_double()
        .is_some_and(|roll| roll < growth_chance)
    {
        if !write(world, pos, state, states.air) {
            write(world, dest, state, old);
            return None;
        }
        host.effects.particles(
            world,
            "minecraft:portal",
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) - 0.25,
                f64::from(pos.z),
            ],
            [0.25; 3],
            1.0,
            50,
        );
        host.effects.play_sound(
            world,
            center(pos),
            "minecraft:entity.enderman.teleport",
            SOUND_BLOCKS,
            0.1,
            5.0 + world.random_float().unwrap_or_default(),
        );
    }
    host.effects.particles(
        world,
        "minecraft:reverse_portal",
        [
            f64::from(dest.x) + 0.5,
            f64::from(dest.y) - 0.25,
            f64::from(dest.z),
        ],
        [0.25; 3],
        0.05,
        50,
    );
    Some(dest)
}

struct ChorusBlock;

impl ScheduledBlock for ChorusBlock {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(avoid_water);

    fn tick(_: World<'_>, _: Pos, _: u32) {}
}

fn avoid_water(world: World<'_>, pos: Pos, state: u32) {
    if NEIGHBORS.into_iter().any(|direction| {
        matches!(
            world.fluid_id(offset(pos, direction)).as_deref(),
            Some("minecraft:water" | "minecraft:flowing_water")
        )
    }) {
        teleport(world, pos, state, 8, 1.0);
    }
}

fn random_tick(world: World<'_>, pos: Pos, state: u32) {
    if let Some(host) = HOST.get()
        && world
            .random_double()
            .is_some_and(|roll| roll < host.passive_teleport_chance)
    {
        teleport(world, pos, state, 4, 1.0 - host.teleport_duplication_chance);
    }
}

fn entity_inside(world: World<'_>, pos: Pos, state: u32, actor: Entity<'_>) {
    if let Some((host, states)) = HOST.get().zip(States::get())
        && state == states.weeds
        && !matches!(
            actor.type_id().rsplit(':').next(),
            Some("enderman" | "endermite")
        )
        && actor
            .view()
            .is_some_and(|actor| actor.kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0)
        && let Some(dest) = teleport(world, pos, state, 4, 1.0 - host.teleport_duplication_chance)
        && world
            .random_double()
            .is_some_and(|roll| roll < host.endermite_spawn_chance)
    {
        host.mobs.spawn(
            world,
            "minecraft:endermite",
            [dest.x, dest.y, dest.z].map(f64::from),
        );
    }
}

pub(crate) fn bonemeal(world: World<'_>, pos: Pos, observed: u32) -> bool {
    if HOST.get().is_none()
        || !States::get().is_some_and(|states| observed == states.weeds || observed == states.twist)
    {
        return false;
    }
    let mut attempt = 0;
    // The Java loop draws a fresh attempt bound at each condition check.
    while world.random_int(3).is_some_and(|roll| attempt < 3 + roll) {
        teleport(world, pos, observed, 10, 0.0);
        attempt += 1;
    }
    teleport(world, pos, observed, 4, 1.0);
    true
}

//! The exact 2.0.2 Forlorn pool. Native energy uses the biome's named spawn_costs.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_YAW, vanilla_spawn_reason},
    content::{Content, World, WorldExtension},
    entities::{self, Entity},
    equipment::SpawnRandom,
    mobs::{self, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

use crate::{
    CONTENT,
    underzealot::{GLOOMOTH, ID as UNDERZEALOT, VESPER},
};

const BIOME: &str = "alexscaves:forlorn_hollows";
const CORRODENT: &str = "alexscaves:corrodent";
const POOL: [Spawn<'_>; 4] = [
    ground(UNDERZEALOT, SpawnCategory::Monster, 100, 1, 1),
    ground(CORRODENT, SpawnCategory::Monster, 90, 3, 4),
    ground(VESPER, SpawnCategory::Monster, 60, 2, 3),
    ground(GLOOMOTH, SpawnCategory::Ambient, 20, 4, 4),
];

const fn ground(
    kind: &'static str,
    category: SpawnCategory,
    weight: i32,
    min_count: i32,
    max_count: i32,
) -> Spawn<'static> {
    Spawn {
        kind,
        biomes: BIOME,
        category,
        weight,
        min_count,
        max_count,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::MonsterSpawnDark,
        WorldExtension::Random,
        WorldExtension::RawBrightness,
        WorldExtension::SkyLight,
        WorldExtension::WeatherState,
    ] {
        content.require_extension(extension)?;
    }
    let native = mobs::require()?;
    native.require_extension(MobsExtension::NaturalSpawns)?;
    native.require_extension(MobsExtension::SpawnContext)
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    rule: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    let native = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for entry in &POOL {
        native.add_spawn(reg, entry, rule)?;
    }
    native.on_spawn_context(reg, UNDERZEALOT, natural_birth)
}

pub(crate) fn owns(kind: &str) -> bool {
    matches!(kind, UNDERZEALOT | CORRODENT | GLOOMOTH | VESPER)
}

pub(crate) fn allows(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    match check.kind {
        UNDERZEALOT | CORRODENT => world.monster_spawn_dark(check.position) == Some(true),
        VESPER => {
            world.monster_spawn_dark(check.position) == Some(true)
                && clear_column::<6>(world, check.position)
        }
        GLOOMOTH => moth_light(world, check.position) && clear_column::<5>(world, check.position),
        _ => false,
    }
}

fn clear_column<const N: usize>(world: World<'_>, position: Pos) -> bool {
    static AIR: OnceLock<[Option<u32>; 3]> = OnceLock::new();
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let air = AIR.get_or_init(|| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id))
    });
    let cells: [Pos; N] = std::array::from_fn(|i| Pos {
        y: position.y + i as i32,
        ..position
    });
    let mut states = [u32::MAX; N];
    world.read(&cells, &mut states) && states.into_iter().all(|state| air.contains(&Some(state)))
}

fn moth_light(world: World<'_>, position: Pos) -> bool {
    let Some(sky) = world.sky_light(position) else {
        return false;
    };
    if world
        .random_int(32)
        .is_none_or(|sample| i32::from(sky) > sample)
    {
        return false;
    }
    let sky_darken = match world.weather_state() {
        Some(weather) if weather.thundering => Some(10),
        Some(_) => world.sky_darken(),
        None => None,
    };
    let light = sky_darken.and_then(|darken| world.raw_brightness(position, darken));
    light.is_some_and(|light| {
        world
            .random_int(8)
            .is_some_and(|sample| i32::from(light) <= sample)
    })
}

fn natural_birth(world: World<'_>, parent: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    if reason != vanilla_spawn_reason::NATURAL {
        return;
    }
    let (Ok(native), Ok(entities), Some(pose)) =
        (mobs::require(), entities::require(), parent.view())
    else {
        return;
    };
    // The source finalizer creates three recruits, possibly four. These are
    // direct births at the parent (not independent density candidates).
    let mut added = 0;
    while random.below(2).is_some_and(|extra| added < 3 + extra) {
        if let Some(id) = native.spawn(world, UNDERZEALOT, pose.position) {
            entities.with_entity(world, id, |recruit| {
                recruit.change(&EntityChange {
                    mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                    yaw: pose.yaw,
                    body_yaw: pose.body_yaw,
                    head_yaw: pose.head_yaw,
                    ..Default::default()
                });
            });
        }
        added += 1;
    }
}

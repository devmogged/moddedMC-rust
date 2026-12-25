//! Released Abyssal Chasm Deep One and distinct deep-sea creature populations.
//! Hullbreaker and Lanternfish keep their existing vanilla-category entries.

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::vanilla_spawn_reason,
    content::{Content, Difficulty, World, WorldExtension},
    entities::Entity,
    equipment::SpawnRandom,
    mobs::{
        self, MobsExtension, NamedSpawnCategory, NamedSpawnPackLimits, Spawn, SpawnCategory,
        SpawnCheck, SpawnLocation,
    },
    tags,
};

const BIOME: &str = "alexscaves:abyssal_chasm";
const DEEP_ONE: &str = "alexscaves:deep_one";
const KNIGHT: &str = "alexscaves:deep_one_knight";
const MAGE: &str = "alexscaves:deep_one_mage";
const DEPTH: i32 = 80;
const CHANCE: i32 = 110;
const TRIPODFISH: &str = "alexscaves:tripodfish";
const SEA_PIG: &str = crate::sea_pig::ID;
const GOSSAMER: &str = "alexscaves:gossamer_worm";
// ACEntityRegistry.DEEP_SEA_CREATURE, shared by these three original biome rows only.
const DEEP_SEA: NamedSpawnCategory<'static> = NamedSpawnCategory {
    id: "alexscaves:deep_sea_creature",
    cap: 20,
    despawn_distance: 128,
    friendly: true,
    persistent: false,
};
const MARINE_POOL: [Spawn<'static, NamedSpawnCategory<'static>>; 3] = [
    marine(TRIPODFISH, 40, 1, 2),
    marine(SEA_PIG, 50, 3, 4),
    marine(GOSSAMER, 20, 1, 1),
];
const POOL: [Spawn<'static>; 3] = [entry(DEEP_ONE, 8), entry(KNIGHT, 4), entry(MAGE, 2)];

const fn entry(kind: &'static str, weight: i32) -> Spawn<'static> {
    Spawn {
        kind,
        biomes: BIOME,
        category: SpawnCategory::Monster,
        weight,
        min_count: 1,
        max_count: 1,
        location: SpawnLocation::InWater,
        carrier_rules: false,
    }
}

const fn marine(
    kind: &'static str,
    weight: i32,
    min_count: i32,
    max_count: i32,
) -> Spawn<'static, NamedSpawnCategory<'static>> {
    Spawn {
        kind,
        biomes: BIOME,
        category: DEEP_SEA,
        weight,
        min_count,
        max_count,
        location: SpawnLocation::InWater,
        carrier_rules: false,
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::NaturalSpawns)?;
    mobs.require_extension(MobsExtension::SpawnContext)?;
    mobs::require_named_natural_spawns()?;
    tags::require()?;
    for capability in [
        WorldExtension::FluidId,
        WorldExtension::MonsterSpawnDark,
        WorldExtension::MobWorldQueries,
        WorldExtension::DimensionMinimumY,
        WorldExtension::Surface,
        WorldExtension::Random,
    ] {
        content.require_extension(capability)?;
    }
    Ok(())
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    rule: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for entry in &POOL {
        mobs.add_spawn(reg, entry, rule)?;
    }
    let pool =
        mobs::require_named_natural_spawns().map_err(|_| RegistrationError::InvalidDefinition)?;
    for entry in &MARINE_POOL {
        // The release classes independently declare 2/4/1 as the cluster cap
        // and never stop a selected group using the carrier's school heuristic.
        let limits = NamedSpawnPackLimits {
            max_cluster_size: entry.max_count,
            use_carrier_group_stop: false,
        };
        pool.add(reg, entry, limits, rule)?;
    }
    mobs.on_spawn_context(reg, TRIPODFISH, seafloor_birth)?;
    mobs.on_spawn_context(reg, SEA_PIG, seafloor_birth)?;
    mobs.on_spawn_context(reg, GOSSAMER, gossamer_birth)
}

pub(crate) fn owns(kind: &str) -> bool {
    matches!(
        kind,
        DEEP_ONE | KNIGHT | MAGE | TRIPODFISH | SEA_PIG | GOSSAMER
    )
}

pub(crate) fn allows(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let Ok(tags) = tags::require() else {
        return false;
    };
    let pos = check.position;
    let water = |pos| {
        world.with_fluid_id(pos, |id| tags.contains("fluid", "minecraft:water", id)) == Some(true)
    };
    if let Some((depth, odds)) = marine_spawn_bounds(check.kind) {
        return water(pos)
            && world
                .sea_level()
                .is_some_and(|sea| pos.y < sea.saturating_sub(depth))
            && (odds == 1 || world.random_int(odds) == Some(0));
    }

    // The released inherited natural rule exits before drawing if the block
    // below lacks tagged water. Its spawner-only exemption is not a natural spawn.
    if !water(Pos {
        y: pos.y.saturating_sub(1),
        ..pos
    }) {
        return false;
    }
    let habitat = world
        .difficulty()
        .is_some_and(|d| d != Difficulty::Peaceful)
        && world.monster_spawn_dark(pos) == Some(true)
        && water(pos);
    // Keep the random roll after the light check, even on a rejected habitat,
    // in the same order as the shared released DeepOneBaseEntity predicate.
    world.random_int(CHANCE) == Some(0)
        && world
            .sea_level()
            .is_some_and(|sea| pos.y < sea.saturating_sub(DEPTH))
        && habitat
}

fn marine_spawn_bounds(kind: &str) -> Option<(i32, i32)> {
    Some(match kind {
        TRIPODFISH => (30, 2),
        SEA_PIG => (25, 1),
        GOSSAMER => (25, 3),
        _ => return None,
    })
}

fn descend_to_dry(
    mut pos: Pos,
    min_y: i32,
    mut dry: impl FnMut(Pos) -> Option<bool>,
) -> Option<Pos> {
    while !dry(pos)? && pos.y > min_y {
        pos.y = pos.y.checked_sub(1)?;
    }
    Some(pos)
}

fn birth_column(world: World<'_>, mob: Entity<'_>, reason: u32) -> Option<(Pos, Pos)> {
    // Ordinary eggs, commands, cold entity loads and real buckets never re-pose.
    if reason != vanilla_spawn_reason::NATURAL {
        return None;
    }
    let initial = Pos::from_coords(mob.view()?.position);
    let bottom = descend_to_dry(initial, world.min_y()?, |pos| {
        world.with_fluid_id(pos, |id| id == "minecraft:empty")
    })?;
    Some((initial, bottom))
}

fn centered(bottom: Pos, y: f64) -> [f64; 3] {
    [
        f64::from(bottom.x as f32 + 0.5),
        y,
        f64::from(bottom.z as f32 + 0.5),
    ]
}

fn seafloor_birth(world: World<'_>, mob: Entity<'_>, reason: u32, _: SpawnRandom<'_>) {
    if let Some((_, bottom)) = birth_column(world, mob, reason) {
        mob.set_position(centered(bottom, f64::from(bottom.y + 1)));
    }
}

fn gossamer_birth(world: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    if let Some((initial, bottom)) = birth_column(world, mob, reason) {
        let height = gossamer_height(initial.y, bottom.y, random.next_f32());
        mob.set_position(centered(bottom, height));
    }
}

fn gossamer_height(original_y: i32, bottom_y: i32, roll: f32) -> f64 {
    f64::from(bottom_y as f32 + (original_y - bottom_y) as f32 * (roll * 0.33 + 0.33))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_depth_odds_and_species_birth_columns() {
        assert_eq!(marine_spawn_bounds(TRIPODFISH), Some((30, 2)));
        assert_eq!(marine_spawn_bounds(SEA_PIG), Some((25, 1)));
        assert_eq!(marine_spawn_bounds(GOSSAMER), Some((25, 3)));
        assert_eq!(marine_spawn_bounds(DEEP_ONE), None);
        let start = Pos {
            x: -8,
            y: -28,
            z: 7,
        };
        let bottom = descend_to_dry(start, -64, |p| Some(p.y <= -58)).unwrap();
        assert_eq!(bottom.y, -58);
        assert_eq!(
            centered(bottom, f64::from(bottom.y + 1)),
            [-7.5, -57.0, 7.5]
        );
        let near = gossamer_height(start.y, bottom.y, 0.0);
        let far = gossamer_height(start.y, bottom.y, 0.999);
        assert!(near > -49.0 && near < -48.0 && far > -39.0 && far < -38.0);
        assert_eq!(descend_to_dry(start, -64, |_| Some(false)).unwrap().y, -64);
        assert!(descend_to_dry(start, -64, |_| None).is_none());
    }
}

//! The 0.9.88 custom spawners that replace the biome pools for three species, with their config
//! defaults: `RaevyxStormSpawner` (open sky during thunder), `StegonautLushCaveSpawner` (under
//! cover in lush caves) and `VolitansUnderwaterSpawner` (on the floor of a water column). Each
//! picks a player standing in its biomes, searches around them and spawns a small pack.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{CollisionBox, heightmap, vanilla_spawn_reason},
    content::World,
    entities::{ENTITY_ALIVE, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_YAW},
    worldgen_lookup::{self, WorldgenLookup},
};

use crate::{
    ENTITIES, MOBS,
    ai::random,
    spawns::{density, dragons_near, raevyx_spawn_space, stegonaut_spawn_space},
};

const SPECTATOR: i32 = 3;
static WORLDGEN: OnceLock<WorldgenLookup> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = WORLDGEN.set(worldgen_lookup::require()?);
    Ok(())
}

fn bounds(world: World<'_>) -> Option<(i32, i32)> {
    let (min, max) = WORLDGEN.get()?.height_bounds(world)?;
    (min < max - 2).then_some((min + 1, max - 2))
}

struct Spawner {
    kind: &'static str,
    biomes: &'static str,
    interval: u32,
    /// `SPAWN_WEIGHT` turned into a percent chance per check.
    chance: u64,
    min_group: u64,
    max_group: u64,
    cluster: i32,
    nearby_radius: f64,
    /// Bounding box width and height, for `noCollision`.
    size: (f64, f64),
}

const RAEVYX: Spawner = Spawner {
    kind: "saintsdragons:raevyx",
    biomes: "#saintsdragons:has_raevyx",
    interval: 120,
    chance: 12,
    min_group: 1,
    max_group: 2,
    cluster: 160,
    nearby_radius: 128.0,
    size: (4.0, 2.75),
};
const STEGONAUT: Spawner = Spawner {
    kind: "saintsdragons:stegonaut",
    biomes: "#saintsdragons:has_stegonaut_caves",
    interval: 200,
    chance: 7,
    min_group: 1,
    max_group: 4,
    cluster: 128,
    nearby_radius: 96.0,
    size: (2.75, 2.0),
};
const VOLITANS: Spawner = Spawner {
    kind: "saintsdragons:volitans",
    biomes: "#saintsdragons:has_volitans",
    interval: 300,
    chance: 6,
    min_group: 1,
    max_group: 1,
    cluster: 128,
    nearby_radius: 96.0,
    size: (5.0, 4.0),
};
const SPAWNERS: [&Spawner; 3] = [&RAEVYX, &STEGONAUT, &VOLITANS];

/// Per world: each spawner's tick counter and the clusters it filled.
#[derive(Default)]
struct State {
    counters: [u32; 3],
    clusters: [HashSet<(i32, i32)>; 3],
}

impl State {
    // CommonServerLifecycleEvents invokes only enabled custom spawners.
    fn advance(&mut self, index: usize, enabled: bool) -> bool {
        if !enabled {
            return false;
        }
        self.counters[index] += 1;
        if self.counters[index] < SPAWNERS[index].interval {
            return false;
        }
        self.counters[index] = 0;
        true
    }
}

static STATE: Mutex<Option<HashMap<usize, State>>> = Mutex::new(None);

struct Player {
    position: [f64; 3],
    alive: bool,
}

pub fn tick(world: World<'_>) {
    let enabled = SPAWNERS.map(|spawner| crate::config::custom_spawner_active(spawner.kind));
    let due = {
        let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        let state = state.get_or_insert_default().entry(world.id()).or_default();
        std::array::from_fn::<bool, { SPAWNERS.len() }, _>(|index| {
            state.advance(index, enabled[index])
        })
    };
    for (index, is_due) in due.into_iter().enumerate() {
        if is_due {
            run(world, index);
        }
    }
}

fn run(world: World<'_>, index: usize) {
    let spawner = SPAWNERS[index];
    if !crate::config::custom_spawning(spawner.kind) {
        return;
    }
    let raevyx = index == 0;
    let Some((weight, _, _)) = crate::config::spawn_settings(
        spawner.kind,
        (spawner.chance / if raevyx { 2 } else { 1 }) as i32,
        spawner.min_group as i32,
        spawner.max_group as i32,
    ) else {
        return;
    };
    let chance = (weight * if raevyx { 2 } else { 1 }).min(100) as u64;
    let players = players(world);
    if players.is_empty()
        || (raevyx && !crate::raevyx_weather::allows_wild_spawns(world))
        || random(100) >= chance
    {
        return;
    }
    let eligible: Vec<Pos> = players
        .iter()
        .filter(|player| player.alive)
        .map(|player| block(player.position))
        .filter(|&pos| {
            world.in_biome(pos, spawner.biomes) == Some(true)
                && match index {
                    0 => world.can_see_sky(pos),
                    1 => !world.can_see_sky(pos),
                    _ => true,
                }
                && !wild_near(world, spawner, pos)
        })
        .collect();
    let Some(&center) = eligible.get(random(eligible.len() as u64) as usize) else {
        return;
    };
    let cluster = (
        center.x.div_euclid(spawner.cluster),
        center.z.div_euclid(spawner.cluster),
    );
    {
        let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        let clusters = &mut state
            .get_or_insert_default()
            .entry(world.id())
            .or_default()
            .clusters[index];
        if clusters.contains(&cluster) {
            if wild_near(world, spawner, center) {
                return;
            }
            clusters.remove(&cluster);
        }
    }
    let Some(origin) = find(world, index, center, &players) else {
        return;
    };
    if !density(world, spawner.kind, origin) {
        return;
    }
    if spawn_pack(world, index, origin, &players) {
        let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .get_or_insert_default()
            .entry(world.id())
            .or_default()
            .clusters[index]
            .insert(cluster);
    }
}

fn players(world: World<'_>) -> Vec<Player> {
    let (Some(entities), Some(mobs)) = (ENTITIES.get(), MOBS.get()) else {
        return Vec::new();
    };
    entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |player| {
                let view = player.view()?;
                (mobs.game_mode(player) != Some(SPECTATOR)).then(|| Player {
                    position: view.position,
                    alive: player.flags() & ENTITY_ALIVE != 0,
                })
            })?
        })
        .collect()
}

fn block(position: [f64; 3]) -> Pos {
    let [x, y, z] = position.map(|c| c.floor() as i32);
    Pos { x, y, z }
}

fn offset(spread: i32) -> i32 {
    random(u64::from(spread.unsigned_abs()) * 2 + 1) as i32 - spread
}

/// A wild one of this species in the cube around `pos`.
fn wild_near(world: World<'_>, spawner: &Spawner, pos: Pos) -> bool {
    dragons_near(world, pos, spawner.nearby_radius + 0.5)
        .iter()
        .any(|(kind, tamed)| *kind == spawner.kind && !tamed)
}

/// `Level.hasNearbyAlivePlayer(x + 0.5, y, z + 0.5, 24)`.
fn player_clear(pos: Pos, players: &[Player]) -> bool {
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    players.iter().filter(|player| player.alive).all(|player| {
        (0..3)
            .map(|i| (player.position[i] - center[i]).powi(2))
            .sum::<f64>()
            >= 24.0 * 24.0
    })
}

fn overlaps(min: [f64; 3], max: [f64; 3], other_min: [f64; 3], other_max: [f64; 3]) -> bool {
    (0..3).all(|i| min[i] < other_max[i] && max[i] > other_min[i])
}

fn block_space_clear(
    min: [f64; 3],
    max: [f64; 3],
    mut shape_at: impl FnMut(Pos) -> Option<Vec<CollisionBox>>,
) -> bool {
    let first = min.map(|v| v.floor() as i32);
    let last = max.map(|v| (v - 1e-7).floor() as i32);
    // Fence and wall shapes may extend outside their owning block.
    for x in first[0] - 1..=last[0] + 1 {
        for y in first[1] - 1..=last[1] + 1 {
            for z in first[2] - 1..=last[2] + 1 {
                let cell = [x, y, z];
                let Some(shape) = shape_at(Pos { x, y, z }) else {
                    if (0..3).all(|i| (first[i]..=last[i]).contains(&cell[i])) {
                        return false;
                    }
                    continue;
                };
                let base = cell.map(f64::from);
                if shape.iter().any(|b| {
                    overlaps(
                        min,
                        max,
                        std::array::from_fn(|i| base[i] + b.min[i]),
                        std::array::from_fn(|i| base[i] + b.max[i]),
                    )
                }) {
                    return false;
                }
            }
        }
    }
    true
}

/// `Level.noCollision` for the registered species' box at the block's center.
fn fits(world: World<'_>, spawner: &Spawner, pos: Pos) -> bool {
    let (width, height) = spawner.size;
    let half = width / 2.0;
    let [cx, cz] = [f64::from(pos.x) + 0.5, f64::from(pos.z) + 0.5];
    let y = f64::from(pos.y);
    let min = [cx - half, y, cz - half];
    let max = [cx + half, y + height, cz + half];
    block_space_clear(min, max, |pos| world.collision_shape(pos))
        && ENTITIES
            .get()
            .is_some_and(|entities| entities.mob_spawn_clear(world, spawner.kind, [cx, y, cz]))
}

fn find(world: World<'_>, index: usize, center: Pos, players: &[Player]) -> Option<Pos> {
    match index {
        0 => (0..24).find_map(|_| {
            let (x, z) = (center.x + offset(96), center.z + offset(96));
            let y = world.surface_height(x, z, heightmap::MOTION_BLOCKING_NO_LEAVES)?;
            let pos = Pos { x, y, z };
            // `Raevyx.canSpawnHere` for a natural spawn: the thunder check passed already.
            (world.in_biome(pos, RAEVYX.biomes) == Some(true)
                && world.can_see_sky(pos)
                && raevyx_spawn_space(world, pos, true)
                && density(world, RAEVYX.kind, pos)
                && fits(world, &RAEVYX, pos))
            .then_some(pos)
        }),
        1 => {
            let (min_y, max_y) = bounds(world)?;
            let top = (center.y + 24).clamp(min_y, max_y);
            let bottom = (center.y - 32).clamp(min_y, max_y);
            (0..24).find_map(|_| {
                let (x, z) = (center.x + offset(48), center.z + offset(48));
                (bottom..=top).rev().map(|y| Pos { x, y, z }).find(|&pos| {
                    world.in_biome(pos, STEGONAUT.biomes) == Some(true)
                        && !world.can_see_sky(pos)
                        && player_clear(pos, players)
                        && stegonaut_spawn_space(world, pos)
                        && fits(world, &STEGONAUT, pos)
                        && density(world, STEGONAUT.kind, pos)
                })
            })
        }
        _ => {
            let (min_y, max_y) = bounds(world)?;
            (0..64).find_map(|_| {
                let (x, z) = (center.x + offset(96), center.z + offset(96));
                underwater(world, x, z, min_y, max_y).filter(|&pos| fits(world, &VOLITANS, pos))
            })
        }
    }
}

/// `VolitansUnderwaterSpawner.findUnderwaterSpawnPos`: the floor of the highest fluid column
/// at least three blocks deep between `min_y` and `max_y`.
fn underwater(world: World<'_>, x: i32, z: i32, min_y: i32, max_y: i32) -> Option<Pos> {
    let wet = |y: i32| {
        world
            .fluid_id(Pos { x, y, z })
            .map(|fluid| fluid != "minecraft:empty")
    };
    // Nothing above the world surface heightmap holds fluid, so start there.
    let surface = world.surface_height(x, z, heightmap::WORLD_SURFACE)?;
    let (min, max) = bounds(world)?;
    let start = max_y.clamp(min, max).min(surface - 1);
    let end = min_y.clamp(min, max);
    let bottom = highest_fluid_column(end, start, wet)?;
    let pos = Pos { x, y: bottom, z };
    (world.in_biome(pos, VOLITANS.biomes) == Some(true)
        && (0..3).all(|dy| {
            let above = Pos {
                y: bottom + dy,
                ..pos
            };
            wet(above.y) == Some(true)
                && world
                    .collision_shape(above)
                    .is_some_and(|shape| shape.is_empty())
        }))
    .then_some(pos)
}

// Java stops after the first contiguous nonempty fluid column, even if it
// is too shallow. Unlike an empty fluid state, an unavailable host cell
// cannot establish a column boundary or prove the space above is dry.
fn highest_fluid_column(
    min: i32,
    max: i32,
    mut wet: impl FnMut(i32) -> Option<bool>,
) -> Option<i32> {
    let mut top = None;
    let mut bottom = None;
    for y in (min..=max).rev() {
        if wet(y)? {
            top.get_or_insert(y);
            bottom = Some(y);
        } else if top.is_some() {
            break;
        }
    }
    let (top, bottom) = (top?, bottom?);
    (top - bottom + 1 >= 3).then_some(bottom)
}

/// A pack member's spot near the first: an `EVENT` spawn, so no thunder or density check.
fn near(world: World<'_>, index: usize, origin: Pos, players: &[Player]) -> Option<Pos> {
    match index {
        0 => (0..10).find_map(|_| {
            let (x, z) = (origin.x + offset(8), origin.z + offset(8));
            let y = world.surface_height(x, z, heightmap::MOTION_BLOCKING_NO_LEAVES)?;
            let pos = Pos { x, y, z };
            (world.can_see_sky(pos)
                && raevyx_spawn_space(world, pos, false)
                && fits(world, &RAEVYX, pos))
            .then_some(pos)
        }),
        1 => (0..12).find_map(|_| {
            let (x, z) = (origin.x + offset(6), origin.z + offset(6));
            ((origin.y - 3)..=(origin.y + 3))
                .rev()
                .map(|y| Pos { x, y, z })
                .find(|&pos| {
                    world.in_biome(pos, STEGONAUT.biomes) == Some(true)
                        && player_clear(pos, players)
                        && stegonaut_spawn_space(world, pos)
                        && fits(world, &STEGONAUT, pos)
                })
        }),
        _ => (0..12).find_map(|_| {
            let (x, z) = (origin.x + offset(8), origin.z + offset(8));
            underwater(world, x, z, origin.y - 8, origin.y + 8)
                .filter(|&pos| fits(world, &VOLITANS, pos))
        }),
    }
}

fn spawn_pack(world: World<'_>, index: usize, origin: Pos, players: &[Player]) -> bool {
    let spawner = SPAWNERS[index];
    let Some((_, min, max)) = crate::config::spawn_settings(
        spawner.kind,
        (spawner.chance / if index == 0 { 2 } else { 1 }) as i32,
        spawner.min_group as i32,
        spawner.max_group as i32,
    ) else {
        return false;
    };
    let count = min as u64 + random((max - min + 1) as u64);
    if !spawn_one(world, index, origin, players, vanilla_spawn_reason::NATURAL) {
        return false;
    }
    for _ in 1..count {
        if let Some(pos) = near(world, index, origin, players) {
            spawn_one(world, index, pos, players, vanilla_spawn_reason::EVENT);
        }
    }
    true
}

fn spawn_one(world: World<'_>, index: usize, pos: Pos, players: &[Player], reason: u32) -> bool {
    let spawner = SPAWNERS[index];
    if (index == 1 && !player_clear(pos, players)) || !fits(world, spawner, pos) {
        return false;
    }
    let Some(mobs) = MOBS.get() else {
        return false;
    };
    // The wild appearance roll is `finalizeSpawn`, on its first AI tick (`roster::finalize_spawn`).
    let Some(id) = mobs.spawn_with_reason(
        world,
        spawner.kind,
        [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ],
        reason,
    ) else {
        return false;
    };
    if let Some(entities) = ENTITIES.get() {
        entities.with_entity(world, id, |dragon| {
            if index == 0 {
                dragon.set_air_supply(crate::roster::RAEVYX_MAX_AIR);
            }
            dragon.change(&spawn_rotation(random(1 << 24)));
        });
    }
    true
}

fn spawn_rotation(roll: u64) -> EntityChange {
    let yaw = roll as f32 / (1 << 24) as f32 * 360.0;
    EntityChange {
        mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
        yaw,
        body_yaw: yaw,
        head_yaw: yaw,
        ..EntityChange::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_custom_spawner_pauses_its_own_interval() {
        let mut state = State::default();
        for _ in 0..299 {
            assert!(!state.advance(2, true));
        }
        for _ in 0..600 {
            assert!(!state.advance(2, false));
        }
        assert_eq!(state.counters, [0, 0, 299]);
        assert!(state.advance(2, true));
        assert_eq!(state.counters, [0; 3]);
        assert!(!state.advance(2, true));
    }

    #[test]
    fn highest_fluid_column_requires_a_known_contiguous_boundary() {
        let scan = |cells: &[Option<bool>]| {
            highest_fluid_column(0, cells.len() as i32 - 1, |y| cells[y as usize])
        };
        let (wet, dry) = (Some(true), Some(false));
        assert_eq!(scan(&[dry, wet, wet, wet, dry]), Some(1));
        assert_eq!(scan(&[wet, wet, wet, dry, wet, dry]), None);
        assert_eq!(scan(&[None, wet, wet, wet, dry]), None);
        assert_eq!(scan(&[dry, wet, wet, wet, None]), None);
        assert_eq!(scan(&[wet, wet, wet, dry]), Some(0));
    }

    #[test]
    fn custom_spawns_randomize_all_yaw_angles_like_java_next_float() {
        let rotation = spawn_rotation(1 << 22);
        assert_eq!(rotation.yaw, 90.0);
        assert_eq!(rotation.body_yaw, rotation.yaw);
        assert_eq!(rotation.head_yaw, rotation.yaw);
        assert_eq!(rotation.mask, SET_YAW | SET_BODY_YAW | SET_HEAD_YAW);
        assert_eq!(spawn_rotation(0).yaw, 0.0);
        assert!(spawn_rotation((1 << 24) - 1).yaw < 360.0);
    }

    #[test]
    fn partial_shapes_only_collide_when_they_overlap() {
        assert!(!overlaps(
            [0.5, 0.0, 0.0],
            [1.5, 2.0, 1.0],
            [0.0; 3],
            [0.5, 1.0, 1.0]
        ));
        assert!(overlaps(
            [0.49, 0.0, 0.0],
            [1.5, 2.0, 1.0],
            [0.0; 3],
            [0.5, 1.0, 1.0]
        ));
    }

    #[test]
    fn spawn_clearance_checks_fence_protruding_from_below() {
        let min = [0.0, 1.0, 0.0];
        let max = [1.0, 2.0, 1.0];
        let below = Pos { x: 0, y: 0, z: 0 };
        let check = |height| {
            block_space_clear(min, max, |pos| {
                Some(if pos == below {
                    vec![CollisionBox {
                        min: [0.375, 0.0, 0.375],
                        max: [0.625, height, 0.625],
                    }]
                } else {
                    vec![]
                })
            })
        };
        assert!(check(1.0));
        assert!(!check(1.5));
    }

    #[test]
    fn offsets_stay_in_the_search_square() {
        for _ in 0..1000 {
            assert!((-96..=96).contains(&offset(96)));
        }
    }

    #[test]
    fn cave_spawn_clearance_excludes_only_alive_players_strictly_within_24_blocks() {
        let pos = Pos {
            x: 5,
            y: -20,
            z: -3,
        };
        let at = [5.5, -20.0, -2.5];
        let player = |position, alive| Player { position, alive };
        assert!(!player_clear(pos, &[player(at, true)]));
        assert!(player_clear(pos, &[player(at, false)]));
        assert!(player_clear(pos, &[player([29.5, -20.0, -2.5], true)]));
        assert!(!player_clear(pos, &[player([29.499, -20.0, -2.5], true)]));
        assert!(player_clear(pos, &[player([5.5, 4.0, -2.5], true)]));
        assert!(!player_clear(pos, &[player([5.5, 3.999, -2.5], true)]));
    }
}

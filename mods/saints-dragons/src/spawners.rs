//! 1.0.0c WildDragonSpawner. Each due species competes once per player.
mod climate;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{CollisionBox, heightmap, vanilla_spawn_reason},
    content::{
        World,
        loaded_worlds::{self, LoadedWorlds},
    },
    entities::{
        self, DimensionDestinations, ENTITY_ALIVE, Entity, EntityChange, SET_BODY_YAW,
        SET_HEAD_YAW, SET_YAW,
    },
    worldgen_lookup::{self, WorldgenLookup},
};

use crate::{ENTITIES, MOBS, ai::random, spawns::dry_ground};

const SPECTATOR: i32 = 3;
static WORLDGEN: OnceLock<WorldgenLookup> = OnceLock::new();
static HOMES: OnceLock<(LoadedWorlds, DimensionDestinations)> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    climate::require()?;
    let _ = WORLDGEN.set(worldgen_lookup::require()?);
    let _ = HOMES.set((
        loaded_worlds::require()?,
        entities::require_dimension_destinations()?,
    ));
    Ok(())
}

fn bounds(world: World<'_>) -> Option<(i32, i32)> {
    let (min, max) = WORLDGEN.get()?.height_bounds(world)?;
    (min < max - 2).then_some((min + 1, max - 2))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Habitat {
    Ground,
    Storm,
    Cave,
    Ocean,
}

struct Spawner {
    kind: &'static str,
    biomes: &'static str,
}

// DragonSpawnRegistry order is significant for weighted selection.
const RAEVYX: Spawner = Spawner {
    kind: "saintsdragons:raevyx",
    biomes: "#saintsdragons:has_raevyx",
};
const STEGONAUT: Spawner = Spawner {
    kind: "saintsdragons:stegonaut",
    biomes: "#saintsdragons:has_stegonaut",
};
const CINDERVANE: Spawner = Spawner {
    kind: "saintsdragons:cindervane",
    biomes: "#saintsdragons:has_cindervane&!#saintsdragons:cindervane_cold_biomes",
};
const HAKUGUMA: Spawner = Spawner {
    kind: "saintsdragons:hakuguma",
    biomes: "#saintsdragons:has_hakuguma",
};
const ATROXIIA: Spawner = Spawner {
    kind: "saintsdragons:atroxiia",
    biomes: "#saintsdragons:has_atroxiia&!#saintsdragons:atroxiia_excluded_biomes",
};
const VOLITANS: Spawner = Spawner {
    kind: "saintsdragons:volitans",
    biomes: "#saintsdragons:has_volitans_fallback",
};
const SYLVESTRIA: Spawner = Spawner {
    kind: "saintsdragons:sylvestria",
    biomes: "#saintsdragons:has_sylvestria&#minecraft:is_overworld&!#saintsdragons:sylvestria_cold_biomes",
};
const SPAWNERS: [&Spawner; 7] = [
    &RAEVYX,
    &STEGONAUT,
    &CINDERVANE,
    &HAKUGUMA,
    &ATROXIIA,
    &VOLITANS,
    &SYLVESTRIA,
];

#[derive(Clone, Copy, Debug)]
struct Encounter {
    index: usize,
    habitat: Habitat,
    enabled: bool,
    night: bool,
    chance: i32,
    weight: i32,
    min: i32,
    max: i32,
    cap: i32,
    interval: i64,
    attempts: i32,
    home_radius: i32,
}

impl Encounter {
    fn read(index: usize, root: Option<&toml::Value>) -> Self {
        let integer = |key: &str, default: i32, lo: i32, hi: i32| {
            root.and_then(|v| v.get(key))
                .and_then(toml::Value::as_integer)
                .map(|v| v.clamp(i64::from(lo), i64::from(hi)) as i32)
                .unwrap_or(default)
        };
        let flag = |key: &str, default: bool| {
            root.and_then(|v| v.get(key))
                .and_then(toml::Value::as_bool)
                .unwrap_or(default)
        };
        let kind = SPAWNERS[index].kind;
        let habitat = match kind {
            "saintsdragons:raevyx" if flag("stormsOnly", true) => Habitat::Storm,
            "saintsdragons:stegonaut" if flag("cavesOnly", true) => Habitat::Cave,
            "saintsdragons:volitans" if flag("underwaterOnly", true) => Habitat::Ocean,
            _ => Habitat::Ground,
        };
        let (chance, weight, min, max, cap) = match kind {
            "saintsdragons:raevyx" => (10, 6, 1, 1, 1),
            "saintsdragons:stegonaut" => (25, 7, 1, 4, 4),
            "saintsdragons:cindervane" => (25, 8, 2, 3, 4),
            _ => (25, 6, 1, 1, 2),
        };
        let min = integer("minGroupSize", min, 1, 10);
        Self {
            index,
            habitat,
            enabled: flag("spawningEnabled", true),
            night: flag("allowNightSpawning", kind != CINDERVANE.kind),
            chance: integer("spawnChance", chance, 0, 100),
            weight: integer("selectionWeight", weight, 0, 5000),
            min,
            max: integer("maxGroupSize", max, 1, 10).max(min),
            cap: integer("populationCap", cap, 0, 32),
            interval: i64::from(integer("spawnIntervalSeconds", 60, 5, 600)) * 20,
            attempts: integer("attemptsPerPlayer", 16, 1, 64),
            home_radius: integer("homeProtectionRadius", 128, 0, 512),
        }
    }

    fn biomes(self) -> &'static str {
        match self.habitat {
            Habitat::Cave => "#saintsdragons:has_stegonaut_caves",
            Habitat::Ocean => "#saintsdragons:has_volitans",
            _ => SPAWNERS[self.index].biomes,
        }
    }

    fn due(self, time: i64, day: i64) -> bool {
        self.enabled
            && self.weight > 0
            && self.chance > 0
            && time % self.interval == 0
            && (self.night || day.rem_euclid(24000) < 12000)
    }

    fn group(self, room: i32, draw: impl FnOnce(i32) -> i32) -> i32 {
        let extra = if self.max == self.min {
            0
        } else {
            draw(self.max - self.min + 1)
        };
        room.min(self.min + extra)
    }
}

#[derive(Default)]
struct Population {
    total: i32,
    species: [i32; SPAWNERS.len()],
}

impl Population {
    fn observe(&mut self, kind: &str, female: bool, dx: f64, dz: f64) {
        let d2 = dx * dx + dz * dz;
        if d2 <= 192.0 * 192.0 {
            self.total += 1;
            // A Hakuguma pair occupies two wild slots but only the male counts
            // against the species limit (WildDragonSpawner.countSpecies).
            if !(kind == HAKUGUMA.kind && female)
                && d2 <= 128.0 * 128.0
                && let Some(i) = SPAWNERS.iter().position(|s| s.kind == kind)
            {
                self.species[i] += 1;
            }
        }
    }

    fn room(&self, entry: Encounter) -> i32 {
        (10 - self.total)
            .min(entry.cap - self.species[entry.index])
            .max(0)
    }
}

fn population(world: World<'_>, center: [f64; 3]) -> Option<Population> {
    let entities = ENTITIES.get()?;
    let mobs = MOBS.get()?;
    let (bottom, top) = WORLDGEN.get()?.height_bounds(world)?;
    let [x, _, z] = center;
    let mut result = Population::default();
    for id in entities.entities_matching(
        world,
        [x - 192.0, f64::from(bottom), z - 192.0],
        [x + 192.0, f64::from(top), z + 192.0],
        -1,
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    ) {
        entities.with_entity(world, id, |e| {
            let Some(kind) = mobs.kind(e) else { return };
            if e.flags() & ENTITY_ALIVE == 0
                || !crate::spawns::DRAGONS.contains(&kind)
                || crate::taming::is_tamed(e)
            {
                return;
            }
            if let Some(view) = e.view() {
                let female = kind == HAKUGUMA.kind && crate::appearance::Appearance::is_female(e);
                result.observe(kind, female, view.position[0] - x, view.position[2] - z);
            }
        });
    }
    Some(result)
}

struct Player {
    position: [f64; 3],
    alive: bool,
}

pub fn tick(world: World<'_>) {
    let Some(time) = world.game_time() else {
        return;
    };
    if time % 20 != 0 {
        return;
    }
    let Some(day) = world.day_time() else { return };
    let due: Vec<_> = SPAWNERS
        .iter()
        .enumerate()
        .filter_map(|(index, spawner)| {
            let entry =
                crate::config::with_wild_species(spawner.kind, |root| Encounter::read(index, root));
            (entry.due(time, day.ticks)
                && (entry.habitat != Habitat::Storm
                    || crate::raevyx_weather::allows_wild_spawns(world)))
            .then_some(entry)
        })
        .collect();
    if due.is_empty()
        || MOBS
            .get()
            .and_then(|m| m.boolean_gamerule(world, "minecraft:spawn_mobs"))
            != Some(true)
    {
        return;
    }
    let players: Vec<_> = players(world).collect();
    if !players.iter().any(|p| p.alive) {
        return;
    }
    let homes = if due.iter().any(|e| e.home_radius > 0) {
        respawn_points(world)
    } else {
        Some(Vec::new())
    };
    for player in players.iter().filter(|p| p.alive) {
        let Some(mut pop) = population(world, player.position) else {
            continue;
        };
        if pop.total >= 10 {
            continue;
        }
        let mut pool = due.clone();
        let mut order = Vec::with_capacity(pool.len());
        while !pool.is_empty() {
            let total = pool.iter().map(|e| e.weight).sum::<i32>();
            let Some(mut roll) = world.random_int(total) else {
                return;
            };
            let mut i = 0;
            while roll >= pool[i].weight {
                roll -= pool[i].weight;
                i += 1;
            }
            order.push(pool.remove(i));
        }
        for entry in order {
            let room = pop.room(entry);
            if room == 0 {
                continue;
            }
            let (min, max) = crate::config::spawn_range(SPAWNERS[entry.index].kind);
            let homes = match &homes {
                Some(homes) => homes.as_slice(),
                None if entry.home_radius == 0 => &[],
                None => continue,
            };
            let search = Search {
                homes,
                home_radius: entry.home_radius,
                position: player.position,
                players: &players,
                min,
                max,
            };
            let spawned = find(world, entry, block(player.position), &search, |origin| {
                if entry.chance < 100 && world.random_int(100)? >= entry.chance {
                    return None;
                }
                spawn_pack(world, entry, origin, &search, room)
            })
            .unwrap_or(0);
            pop.total += spawned;
            if pop.total >= 10 {
                break;
            }
        }
    }
}

fn players(world: World<'_>) -> impl Iterator<Item = Player> {
    let ids = ENTITIES.get().map(|e| e.players(world)).unwrap_or_default();
    ids.into_iter().filter_map(move |id| {
        let mobs = MOBS.get()?;
        ENTITIES.get()?.with_entity(world, id, |player| {
            let view = player.view()?;
            (mobs.game_mode(player) != Some(SPECTATOR)).then(|| Player {
                position: view.position,
                alive: player.flags() & ENTITY_ALIVE != 0,
            })
        })?
    })
}

/// A player can be in another dimension or spectating and still have a home here.
fn respawn_points(world: World<'_>) -> Option<Vec<Pos>> {
    let (worlds, destinations) = *HOMES.get()?;
    let entities = ENTITIES.get()?;
    let dimension = world.dimension_id()?;
    let mut homes = Vec::new();
    let mut collect = |level: World<'_>| -> Option<()> {
        for id in entities.players(level) {
            entities.with_entity(level, id, |player| {
                if let Some(home) = destinations.personal_respawn(player.as_player()?)
                    && home.dimension == dimension
                {
                    homes.push(home.position);
                }
                Some(())
            })??;
        }
        Some(())
    };
    collect(world)?;
    for other in moddedmc_api::dimensions().filter(|&id| id != dimension) {
        worlds.with_world(other, &mut collect)??;
    }
    Some(homes)
}

fn outside_homes(pos: Pos, homes: &[Pos], radius: i32) -> bool {
    radius == 0
        || homes.iter().all(|home| {
            let dx = f64::from(home.x) - f64::from(pos.x);
            let dz = f64::from(home.z) - f64::from(pos.z);
            dx * dx + dz * dz >= f64::from(radius).powi(2)
        })
}

fn block(position: [f64; 3]) -> Pos {
    let [x, y, z] = position.map(|c| c.floor() as i32);
    Pos { x, y, z }
}

struct Search<'a> {
    position: [f64; 3],
    players: &'a [Player],
    homes: &'a [Pos],
    home_radius: i32,
    min: f64,
    max: f64,
}

impl Search<'_> {
    fn column(&self, world: World<'_>) -> Option<(i32, i32)> {
        Some(self.sample(world.random_double()?, world.random_double()?))
    }

    fn sample(&self, angle_roll: f64, distance_roll: f64) -> (i32, i32) {
        let angle = angle_roll * std::f64::consts::TAU;
        let distance = self.min + distance_roll * (self.max - self.min);
        (
            (self.position[0] + angle.cos() * distance).floor() as i32,
            (self.position[2] + angle.sin() * distance).floor() as i32,
        )
    }

    fn clear(&self, pos: Pos) -> bool {
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ];
        outside_homes(pos, self.homes, self.home_radius)
            && self.players.iter().filter(|p| p.alive).all(|p| {
                (0..3)
                    .map(|i| (p.position[i] - center[i]).powi(2))
                    .sum::<f64>()
                    >= self.min * self.min
            })
    }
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
    let Some((width, height)) = crate::hitboxes::adult_size(spawner.kind) else {
        return false;
    };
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

fn find(
    world: World<'_>,
    entry: Encounter,
    center: Pos,
    search: &Search<'_>,
    accept: impl Fn(Pos) -> Option<i32>,
) -> Option<i32> {
    (0..entry.attempts).find_map(|_| {
        let (x, z) = search.column(world)?;
        site(world, entry, Pos { x, z, ..center }, search, None).and_then(&accept)
    })
}

fn near(world: World<'_>, entry: Encounter, origin: Pos, search: &Search<'_>) -> Option<Pos> {
    (0..8).find_map(|_| {
        let x = origin.x + world.random_int(13)? - 6;
        let z = origin.z + world.random_int(13)? - 6;
        site(world, entry, Pos { x, z, ..origin }, search, Some(origin.y))
    })
}

fn site(
    world: World<'_>,
    entry: Encounter,
    anchor: Pos,
    search: &Search<'_>,
    leader_y: Option<i32>,
) -> Option<Pos> {
    if world.entity_ticking(anchor) != Some(true) {
        return None;
    }
    let spawner = SPAWNERS[entry.index];
    let (x, z) = (anchor.x, anchor.z);
    let biome = |pos| world.in_seeded_biome_or_raw(pos, entry.biomes()) == Some(true);
    let pos = match entry.habitat {
        Habitat::Cave => {
            let (min, max) = bounds(world)?;
            let (up, down) = if leader_y.is_some() { (4, 4) } else { (24, 32) };
            // Choose the highest valid cave floor before checking proximity.
            ((anchor.y - down).max(min)..=(anchor.y + up).min(max))
                .rev()
                .map(|y| Pos { x, y, z })
                .find(|&pos| {
                    dry_ground(world, pos)
                        && !world.can_see_sky(pos)
                        && biome(pos)
                        && fits(world, spawner, pos)
                })?
        }
        Habitat::Ocean => {
            let (min, max) = bounds(world)?;
            let top = world
                .surface_height(x, z, heightmap::WORLD_SURFACE)?
                .min(max + 1);
            let y = ocean_floor(min, top, |y| world.block_solid(Pos { x, y, z }))?;
            let pos = Pos { x, y, z };
            if !biome(pos) || !underwater(world, pos) {
                return None;
            }
            pos
        }
        Habitat::Ground | Habitat::Storm => {
            let map = if spawner.kind == SYLVESTRIA.kind {
                heightmap::MOTION_BLOCKING
            } else {
                heightmap::MOTION_BLOCKING_NO_LEAVES
            };
            let y = world.surface_height(x, z, map)?;
            let pos = Pos { x, y, z };
            if !biome(pos) || !ground_space(world, spawner, pos) {
                return None;
            }
            pos
        }
    };
    (leader_y.is_none_or(|y| pos.y.abs_diff(y) <= 4)
        && search.clear(pos)
        && (entry.habitat == Habitat::Cave || fits(world, spawner, pos)))
    .then_some(pos)
}

/// The loaded heightmap exposes the surface. Walk down to the first solid
/// floor, ignoring surface vegetation. An unknown cell ends the attempt.
fn ocean_floor(min: i32, top: i32, mut solid: impl FnMut(i32) -> Option<bool>) -> Option<i32> {
    for y in (min - 1..top).rev() {
        if solid(y)? {
            return Some(y + 1);
        }
    }
    None
}

// The host reports the legacy flowing ID, but 26.4 tags the water family.
fn water_tag_id(id: &str) -> &str {
    match id {
        "minecraft:flowing_water" => "minecraft:water",
        _ => id,
    }
}

fn underwater(world: World<'_>, pos: Pos) -> bool {
    let Some(tags) = crate::TAGS.get() else {
        return false;
    };
    (0..3).all(|dy| {
        let at = Pos {
            y: pos.y + dy,
            ..pos
        };
        world.with_fluid_id(at, |id| {
            tags.contains("fluid", "minecraft:water", water_tag_id(id))
        }) == Some(true)
            && world
                .collision_shape(at)
                .is_some_and(|boxes| boxes.is_empty())
    })
}

/// DragonSpawnRules.blocksColdRoostResident checks the anchor itself and, for
/// Varasuchus on stony shores, the surrounding 5 x 5 biome samples as well.
pub(crate) fn roost_habitat(world: World<'_>, pos: Pos, avoid_cold_shore: bool) -> bool {
    let warm = |at| {
        world.in_seeded_biome_or_raw(at, "#saintsdragons:cold_dragon_spawn_biomes") == Some(false)
            && climate::temperate(world, at)
    };
    if !warm(pos) {
        return false;
    }
    if !avoid_cold_shore || world.in_seeded_biome_or_raw(pos, "minecraft:stony_shore") != Some(true)
    {
        return true;
    }
    (-2..=2).all(|x| {
        (-2..=2).all(|z| {
            (x == 0 && z == 0)
                || warm(Pos {
                    x: pos.x + 16 * x,
                    z: pos.z + 16 * z,
                    ..pos
                })
        })
    })
}

fn ground_space(world: World<'_>, spawner: &Spawner, pos: Pos) -> bool {
    let sky = || {
        world
            .surface_height(pos.x, pos.z, heightmap::MOTION_BLOCKING)
            .is_some_and(|top| pos.y >= top)
    };
    if spawner.kind == SYLVESTRIA.kind {
        return world.dimension_id() == Some("minecraft:overworld")
            && climate::temperate(world, pos)
            && sylvestria_space(world, pos);
    }
    if !dry_ground(world, pos) {
        return false;
    }
    // These species use a non-fire-immune ground carrier for vanilla floor admission.
    if spawner.kind != STEGONAUT.kind && !ground_placement(world, pos) {
        return false;
    }
    match spawner.kind {
        "saintsdragons:raevyx" => sky(),
        "saintsdragons:cindervane" => sky() && climate::temperate(world, pos),
        "saintsdragons:stegonaut" | "saintsdragons:volitans" => {
            world.in_seeded_biome_or_raw(
                pos,
                "minecraft:meadow|#saintsdragons:cold_dragon_spawn_biomes",
            ) == Some(false)
                && climate::temperate(world, pos)
        }
        "saintsdragons:atroxiia" | "saintsdragons:hakuguma" => true,
        _ => false,
    }
}

fn ground_placement(world: World<'_>, pos: Pos) -> bool {
    ENTITIES
        .get()
        .is_some_and(|e| e.on_ground_spawn_position(world, "minecraft:ravager", pos))
}

fn sylvestria_space(world: World<'_>, pos: Pos) -> bool {
    let below = Pos {
        y: pos.y - 1,
        ..pos
    };
    let dry = |p| world.with_fluid_id(p, |id| id == "minecraft:empty") == Some(true);
    if !dry(below) {
        return false;
    }
    let Some(state) = world
        .block_state(below)
        .and_then(|b| crate::CONTENT.get()?.describe_state(b))
    else {
        return false;
    };
    let id = state.split('[').next().unwrap_or(&state);
    let leaves = crate::TAGS
        .get()
        .is_some_and(|t| t.contains("block", "minecraft:leaves", id));
    if !leaves && !(world.face_sturdy(below, 1) && ground_placement(world, pos)) {
        return false;
    }
    // The release deflates the 3 x 3.5 x 3 box just inside each boundary.
    (pos.x - 1..=pos.x + 1)
        .all(|x| (pos.y..=pos.y + 3).all(|y| (pos.z - 1..=pos.z + 1).all(|z| dry(Pos { x, y, z }))))
}

fn spawn_pack(
    world: World<'_>,
    entry: Encounter,
    origin: Pos,
    search: &Search<'_>,
    room: i32,
) -> Option<i32> {
    let index = entry.index;
    if room <= 0 || !spawn_one(world, index, origin, search, vanilla_spawn_reason::NATURAL) {
        return None;
    }
    let count = entry.group(room, |bound| world.random_int(bound).unwrap_or(0));
    let mut spawned = 1;
    for _ in 1..count {
        if let Some(pos) = near(world, entry, origin, search)
            && spawn_one(world, index, pos, search, vanilla_spawn_reason::NATURAL)
        {
            spawned += 1;
        }
    }
    Some(spawned)
}

fn spawn_one(world: World<'_>, index: usize, pos: Pos, search: &Search<'_>, reason: u32) -> bool {
    let spawner = SPAWNERS[index];
    if !search.clear(pos) || !fits(world, spawner, pos) {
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
            mark_wild_spawn(world, dragon);
            if spawner.kind == RAEVYX.kind {
                dragon.set_air_supply(crate::roster::RAEVYX_MAX_AIR);
            }
            dragon.change(&spawn_rotation(random(1 << 24)));
        });
    }
    true
}

const WILD_SPAWN: &str = "saintsdragons:wild_spawn";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WildSpawn {
    wild_despawns: bool,
    last_player_near_time: i64,
}

impl WildSpawn {
    fn load(mob: Entity<'_>) -> Option<Self> {
        Self::decode(&mob.data(WILD_SPAWN)?)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        fastnbt::from_bytes::<Self>(bytes)
            .ok()
            .filter(|s| s.wild_despawns)
    }

    fn marked(now: i64) -> Self {
        Self {
            wild_despawns: true,
            last_player_near_time: now,
        }
    }

    fn save(&self, mob: Entity<'_>) {
        if let Ok(bytes) = fastnbt::to_bytes(self) {
            mob.set_data(WILD_SPAWN, &bytes);
        }
    }

    fn check(&self, now: i64, protected: bool, nearby: impl FnOnce() -> bool) -> Despawn {
        if protected {
            Despawn::Keep
        } else if nearby() {
            Despawn::Refresh
        } else if now.saturating_sub(self.last_player_near_time) >= 6000 {
            Despawn::Discard
        } else {
            Despawn::Wait
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Despawn {
    Keep,
    Refresh,
    Wait,
    Discard,
}

fn mark_wild_spawn(world: World<'_>, mob: Entity<'_>) {
    if let Some(now) = world.game_time() {
        WildSpawn::marked(now).save(mob);
    }
}

pub(crate) fn mark_family_baby(world: World<'_>, mother: Entity<'_>, baby: Entity<'_>) {
    if WildSpawn::load(mother).is_some() {
        mark_wild_spawn(world, baby);
    }
}

pub(crate) fn keep_from_despawning(mob: Entity<'_>) {
    mob.set_data(WILD_SPAWN, &[]);
}

fn nearby_alive_player(position: [f64; 3], mut players: impl Iterator<Item = Player>) -> bool {
    players.any(|p| {
        p.alive
            && crate::flight::length_squared(crate::flight::offset(p.position, position))
                < 64.0 * 64.0
    })
}

// The carrier's PersistenceRequired is always set to suppress vanilla monster despawns.
// Check for a native name of any component type before discarding, without serializing
// the whole dragon every tick. An unavailable snapshot must never authorize removal.
#[derive(serde::Deserialize)]
struct NameCheck {
    #[serde(rename = "CustomName")]
    custom_name: Option<serde::de::IgnoredAny>,
}

/// DragonEntity.checkDespawn runs independently of the AI and the spawning gamerule.
pub(crate) fn check_despawn(world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(state) = WildSpawn::load(mob) else {
        return false;
    };
    let (Some(now), Some(mobs), Some(view)) = (world.game_time(), MOBS.get(), mob.view()) else {
        return false;
    };
    let protected = crate::taming::is_tamed(mob)
        || mobs.leash_holder(mob).is_some()
        || mob.vehicle().is_some()
        || !mobs.passengers(mob).is_empty()
        || crate::stun::taming_stunned(mob)
        || crate::eggs::is_stunted(mob);
    match state.check(now, protected, || {
        nearby_alive_player(view.position, players(world))
    }) {
        Despawn::Keep => keep_from_despawning(mob),
        Despawn::Refresh => WildSpawn::marked(now).save(mob),
        Despawn::Wait => {}
        Despawn::Discard => {
            let Some(check) = moddedmc_api::mobs::require_storage()
                .ok()
                .and_then(|storage| storage.save(mob))
                .and_then(|bytes| fastnbt::from_bytes::<NameCheck>(&bytes).ok())
            else {
                return false;
            };
            if check.custom_name.is_none() {
                return mob.discard();
            }
            keep_from_despawning(mob);
        }
    }
    false
}

pub(crate) fn spawn_rotation(roll: u64) -> EntityChange {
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
mod encounter_tests {
    use super::*;

    #[test]
    fn wild_expiry_uses_saved_game_time_and_refresh_wins_at_the_deadline() {
        let start = i64::from(i32::MAX) + 123;
        let bytes = fastnbt::to_bytes(&WildSpawn::marked(start)).unwrap();
        let saved = fastnbt::from_bytes::<fastnbt::Value>(&bytes).unwrap();
        let fastnbt::Value::Compound(fields) = saved else {
            panic!("expected wild spawn compound");
        };
        assert_eq!(fields["WildDespawns"], fastnbt::Value::Byte(1));
        assert_eq!(fields["LastPlayerNearTime"], fastnbt::Value::Long(start));
        let state = WildSpawn::decode(&bytes).unwrap();
        assert_eq!(state.check(start - 1, false, || false), Despawn::Wait);
        assert_eq!(state.check(start + 5999, false, || false), Despawn::Wait);
        assert_eq!(state.check(start + 6000, false, || false), Despawn::Discard);
        assert_eq!(state.check(start + 6000, false, || true), Despawn::Refresh);
        assert_eq!(state.check(start + 7000, true, || panic!()), Despawn::Keep);
    }

    #[test]
    fn unmarked_and_incomplete_data_never_arm_a_wild_timer() {
        let mut state = WildSpawn::marked(0);
        state.wild_despawns = false;
        assert!(WildSpawn::decode(&fastnbt::to_bytes(&state).unwrap()).is_none());
        let incomplete = std::collections::HashMap::from([("WildDespawns", true)]);
        assert!(WildSpawn::decode(&fastnbt::to_bytes(&incomplete).unwrap()).is_none());
        assert!(WildSpawn::decode(&[]).is_none());
    }

    #[test]
    fn wild_player_range_is_strict_three_dimensional_and_requires_life() {
        let at = [10.0, 20.0, 30.0];
        let player = |position, alive| Player { position, alive };
        let outside = [
            player(at, false),
            player([10.0, 84.0, 30.0], true),
            player([58.0, 20.0, 78.0], true),
        ];
        assert!(!nearby_alive_player(at, outside.into_iter()));
        assert!(nearby_alive_player(
            at,
            [player(at, false), player([10.0, 83.999, 30.0], true)].into_iter()
        ));
    }

    #[test]
    fn native_custom_name_protects_even_nonliteral_components() {
        let name = std::collections::HashMap::from([("translate", "example.dragon")]);
        let named = std::collections::HashMap::from([("CustomName", name)]);
        let carrier = std::collections::HashMap::from([("PersistenceRequired", true)]);
        let has_name = |bytes: &[u8]| {
            fastnbt::from_bytes::<NameCheck>(bytes)
                .unwrap()
                .custom_name
                .is_some()
        };
        assert!(has_name(&fastnbt::to_bytes(&named).unwrap()));
        assert!(!has_name(&fastnbt::to_bytes(&carrier).unwrap()));
    }

    #[test]
    fn release_defaults_and_absolute_passes() {
        for (i, chance, weight, min, max, cap) in [
            (0, 10, 6, 1, 1, 1),
            (1, 25, 7, 1, 4, 4),
            (2, 25, 8, 2, 3, 4),
            (3, 25, 6, 1, 1, 2),
            (4, 25, 6, 1, 1, 2),
            (5, 25, 6, 1, 1, 2),
            (6, 25, 6, 1, 1, 2),
        ] {
            let e = Encounter::read(i, None);
            assert_eq!(
                (e.chance, e.weight, e.min, e.max, e.cap),
                (chance, weight, min, max, cap)
            );
            assert_eq!((e.interval, e.attempts), (1200, 16));
            assert_eq!(e.due(0, 18000), i != 2);
            assert!(!e.due(1199, 0));
            assert_eq!(e.due(1200, 18000), i != 2);
            assert!(e.due(2400, 0));
        }
    }

    #[test]
    fn roll_before_room_and_raise_inverted_maximum() {
        let e = Encounter::read(1, None);
        assert_eq!(
            [0, 1, 2, 3].map(|roll| e.group(2, |bound| {
                assert_eq!(bound, 4);
                roll
            })),
            [1, 2, 2, 2]
        );
        let root: toml::Value = toml::from_str(
            "[stegonaut]\nminGroupSize=7\nmaxGroupSize=2\npopulationCap=99\n\
             spawnIntervalSeconds=1\nattemptsPerPlayer=99\nallowNightSpawning=false",
        )
        .unwrap();
        let e = Encounter::read(1, root.get("stegonaut"));
        assert_eq!(
            (e.min, e.max, e.cap, e.interval, e.attempts),
            (7, 7, 32, 100, 64)
        );
        assert_eq!(e.group(3, |_| unreachable!()), 3);
        assert!(e.due(100, 11999));
        assert!(!e.due(100, 12000));
    }

    #[test]
    fn horizontal_inclusive_caps_and_shared_room() {
        let mut p = Population::default();
        let e = Encounter::read(1, None);
        p.observe(STEGONAUT.kind, false, 128.0, 0.0);
        p.observe(STEGONAUT.kind, false, 128.01, 0.0);
        p.observe(RAEVYX.kind, false, 0.0, -192.0);
        p.observe(VOLITANS.kind, false, 192.01, 0.0);
        p.observe(STEGONAUT.kind, false, 140.0, 140.0);
        assert_eq!((p.total, p.species), (3, [0, 1, 0, 0, 0, 0, 0]));
        assert_eq!(p.room(e), 3);
        p.total = 9;
        assert_eq!(p.room(e), 1);
        p.total = 10;
        assert_eq!(p.room(e), 0);
        p.total = 4;
        p.species[1] = 4;
        assert_eq!(p.room(e), 0);
    }

    #[test]
    fn female_hakuguma_count_toward_the_total_only() {
        let mut pop = Population::default();
        pop.observe(HAKUGUMA.kind, true, 1.0, 0.0);
        pop.observe(HAKUGUMA.kind, false, 12.0, 0.0);
        pop.observe(ATROXIIA.kind, true, 35.0, 0.0);
        assert_eq!((pop.total, pop.species), (3, [0, 0, 0, 1, 1, 0, 0]));
        assert_eq!(pop.room(Encounter::read(3, None)), 1);
        for _ in 0..7 {
            pop.observe(HAKUGUMA.kind, true, 0.0, 0.0);
        }
        assert_eq!(pop.room(Encounter::read(3, None)), 0);
    }

    #[test]
    fn release_habitat_toggles_switch_site_selection() {
        for (i, key, habitat, fallback) in [
            (0, "stormsOnly", Habitat::Storm, "#saintsdragons:has_raevyx"),
            (
                1,
                "cavesOnly",
                Habitat::Cave,
                "#saintsdragons:has_stegonaut",
            ),
            (
                5,
                "underwaterOnly",
                Habitat::Ocean,
                "#saintsdragons:has_volitans_fallback",
            ),
        ] {
            assert_eq!(Encounter::read(i, None).habitat, habitat);
            let table = toml::from_str(&format!("{key} = false")).unwrap();
            let e = Encounter::read(i, Some(&table));
            assert_eq!(e.habitat, Habitat::Ground);
            assert_eq!(e.biomes(), fallback);
        }
    }

    #[test]
    fn raevyx_uses_the_full_registered_height_for_spawn_clearance() {
        let (width, height) = crate::hitboxes::adult_size(RAEVYX.kind).unwrap();
        assert_eq!((width, height), (4.0, 4.75));
        let clear = |roof| {
            block_space_clear(
                [-width / 2.0, 0.0, -width / 2.0],
                [width / 2.0, height, width / 2.0],
                |pos| {
                    Some(if pos.y == roof && pos.x == 0 && pos.z == 0 {
                        vec![CollisionBox {
                            min: [0.; 3],
                            max: [1.; 3],
                        }]
                    } else {
                        Vec::new()
                    })
                },
            )
        };
        assert!(!clear(4));
        assert!(clear(5));
    }

    #[test]
    fn ocean_water_uses_the_merged_fluid_family_tag() {
        let tagged = |id: &str| matches!(id, "minecraft:water" | "test:brine");
        let column = ["minecraft:water", "minecraft:flowing_water", "test:brine"];
        assert!(column.into_iter().all(|id| tagged(water_tag_id(id))));
        assert!(!tagged(water_tag_id("minecraft:flowing_lava")));
        assert!(!tagged(water_tag_id("minecraft:empty")));
        assert_eq!(water_tag_id("test:flowing_water"), "test:flowing_water");
    }

    #[test]
    fn ocean_floor_requires_a_known_bottom() {
        assert_eq!(ocean_floor(-63, 64, |y| Some(y < 40)), Some(40));
        assert_eq!(ocean_floor(-63, 64, |y| (y != 45).then_some(y < 40)), None);
        assert_eq!(ocean_floor(-63, 64, |_| Some(false)), None);
        assert_eq!(ocean_floor(-63, 64, |y| Some(y == -64)), Some(-63));
    }

    #[test]
    fn disabled_entries_never_pass() {
        for setting in [
            "spawningEnabled=false",
            "selectionWeight=0",
            "spawnChance=0",
        ] {
            let root: toml::Value = toml::from_str(setting).unwrap();
            assert!(!Encounter::read(0, Some(&root)).due(1200, 0));
        }
        let root: toml::Value = toml::from_str("populationCap=0").unwrap();
        assert_eq!(
            Population::default().room(Encounter::read(0, Some(&root))),
            0
        );
    }
}

#[cfg(test)]
mod spawn_distance_tests {
    use super::*;

    #[test]
    fn home_protection_is_horizontal_strict_and_optional() {
        let pos = Pos {
            x: -5,
            y: 240,
            z: 7,
        };
        let home = Pos {
            x: -8,
            y: -32,
            z: 11,
        };
        assert!(outside_homes(pos, &[home], 5));
        assert!(!outside_homes(pos, &[home], 6));
        assert!(outside_homes(pos, &[pos], 0));
        assert!(outside_homes(pos, &[], 512));
        assert!(!outside_homes(pos, &[home, pos], 1));
        assert_eq!(Encounter::read(0, None).home_radius, 128);
        for (raw, expected) in [(-3, 0), (0, 0), (220, 220), (640, 512)] {
            let table = toml::from_str(&format!("homeProtectionRadius={raw}")).unwrap();
            assert_eq!(Encounter::read(2, Some(&table)).home_radius, expected);
        }
    }

    #[test]
    fn release_spawn_distance_boundaries() {
        let players = [
            Player {
                position: [0.5, 64.0, 0.5],
                alive: true,
            },
            Player {
                position: [80.5, 64.0, 0.5],
                alive: true,
            },
            Player {
                position: [40.5, 64.0, 0.5],
                alive: false,
            },
        ];
        let search = Search {
            homes: &[],
            home_radius: 128,
            position: players[0].position,
            players: &players,
            min: 40.0,
            max: 96.0,
        };
        let at = |x| Pos { x, y: 64, z: 0 };
        assert!(!search.clear(at(39)));
        assert!(search.clear(at(40)));
        assert!(!search.clear(at(41)));
        assert!(search.clear(Pos { x: 0, y: 104, z: 0 }));
        assert_eq!(search.sample(0.0, 0.0), (40, 0));
        assert_eq!(search.sample(0.5, 0.5), (-68, 0));
        let cave = Search {
            min: 24.0,
            max: 48.0,
            ..search
        };
        assert!(!cave.clear(at(23)));
        assert!(cave.clear(at(24)));
    }
}

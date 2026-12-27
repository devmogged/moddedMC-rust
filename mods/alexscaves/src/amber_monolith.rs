//! Amber Monolith's released Primordial cohort and first-defeat migration (2.0.2).
use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_YAW, SOUND_BLOCKS,
        vanilla_spawn_reason,
    },
    content::{Content, World, WorldExtension, state_properties},
    effects,
    entities::{self, EntitiesExtension, Entity},
    lifecycle,
    mobs::{self, BiomeSpawnEntry},
    saved_data::{self, Key},
    tags,
};

use crate::{CONTENT, abyssal_altar::Nbt};

pub(crate) const ID: &str = "alexscaves:amber_monolith";
const CAVE: &str = "alexscaves:primordial_caves";
const ATL: &str = "alexscaves:atlatitan";
const SUB: &str = "alexscaves:subterranodon";
const FROG: &str = "minecraft:frog";
const CAVE_CATEGORY: &str = "alexscaves:cave_creature";
const PENDING: &str = "EntityType";
const COUNT: &str = crate::release_saved_fields::amber_monolith::COUNT_KEY;
const TIMER: &str = crate::release_saved_fields::amber_monolith::TIMER_KEY;
const MIGRATED: &str = "PostBossSpawn";
static MEAN: OnceLock<i32> = OnceLock::new();
const MIGRATION_TICKS: i64 = 24_000;
static DEFEAT: OnceLock<Key> = OnceLock::new();

#[derive(Clone, Copy)]
struct Species<'a> {
    id: &'a str,
    weight: i32,
    count: [i32; 2],
    size: [f64; 2],
    pool: Option<&'static str>,
}

const PRIMORDIAL_POOL: &[Species<'static>] = &[
    species(SUB, 6, [3, 5], [1.75, 1.2]),
    species("alexscaves:vallumraptor", 6, [6, 7], [0.8, 1.5]),
    species("alexscaves:grottoceratops", 27, [2, 4], [2.3, 2.5]),
    species("alexscaves:tremorsaurus", 5, [1, 1], [2.5, 3.85]),
    species("alexscaves:relicheirus", 13, [1, 1], [2.65, 5.9]),
    species(FROG, 7, [1, 2], [0.5, 0.5]),
    species(ATL, 10, [2, 3], [5.0, 8.0]),
];

const fn species(
    id: &'static str,
    weight: i32,
    count: [i32; 2],
    size: [f64; 2],
) -> Species<'static> {
    Species {
        id,
        weight,
        count,
        size,
        pool: None,
    }
}

enum Candidates {
    Primordial,
    Live(&'static str, Vec<BiomeSpawnEntry>),
}

impl Candidates {
    fn current(world: World<'_>, at: Pos) -> Option<Self> {
        let api = mobs::require().ok()?;
        let cave = api.biome_spawn_entries(world, at, CAVE_CATEGORY)?;
        if !cave.is_empty() {
            return Some(Self::Live(CAVE_CATEGORY, cave));
        }
        // Preserve the authored migration cohort without making its dinosaurs
        // part of ordinary wild spawning simply because the block reads it.
        if world.in_biome(at, CAVE) == Some(true) {
            return Some(Self::Primordial);
        }
        let ordinary = "creature";
        Some(Self::Live(
            ordinary,
            api.biome_spawn_entries(world, at, ordinary)?,
        ))
    }

    fn rows(&self) -> Vec<Species<'_>> {
        match self {
            Self::Primordial => PRIMORDIAL_POOL.to_vec(),
            Self::Live(category, rows) => rows
                .iter()
                .map(|row| Species {
                    id: &row.kind,
                    weight: row.weight,
                    count: [row.minimum, row.maximum],
                    size: row.dimensions.map(f64::from),
                    pool: Some(*category),
                })
                .collect(),
        }
    }
}

impl Species<'_> {
    fn cave_bound(self) -> bool {
        match self.pool {
            None => self.id != FROG,
            Some(category) => category == CAVE_CATEGORY && !self.id.starts_with("minecraft:"),
        }
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for feature in [
        WorldExtension::ContentEntityTransaction,
        WorldExtension::FaceSturdy,
        WorldExtension::GameTime,
        WorldExtension::FluidId,
        WorldExtension::DescribeState,
        WorldExtension::Random,
        WorldExtension::Surface,
        WorldExtension::RawBrightness,
    ] {
        content.require_extension(feature)?;
    }
    for feature in [
        EntitiesExtension::Players,
        EntitiesExtension::Carriers,
        EntitiesExtension::CollisionBox,
    ] {
        entities::require()?.require_extension(feature)?;
    }
    content.require_active_entity_tick_end()?;
    state_properties::require()?;
    lifecycle::require()?.require_components()?;
    // The TravelRelationships tail includes the earlier native kill_credit field.
    for extension in [
        mobs::MobsExtension::SpawnContext,
        mobs::MobsExtension::TravelRelationships,
        mobs::MobsExtension::BiomeSpawner,
    ] {
        mobs::require()?.require_extension(extension)?;
    }
    MEAN.get_or_init(|| {
        crate::discovery::startup_setting(crate::release_settings::AMBER_MONOLITH_MEAN_TIME)
    });
    saved_data::require()?;
    tags::require()?;
    effects::require()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = saved_data::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, "first_primordial_defeat")?;
    DEFEAT
        .set(key)
        .map_err(|_| RegistrationError::DuplicateId)?;
    Ok(())
}

fn first_defeat(world: World<'_>) -> Option<i64> {
    let bytes: [u8; 8] = saved_data::require()
        .ok()?
        .read(&world, *DEFEAT.get()?)?
        .try_into()
        .ok()?;
    Some(i64::from_le_bytes(bytes))
}

fn migration_active(now: i64, first: Option<i64>) -> bool {
    // The release arms the Monoliths immediately, until the end of the first
    // 24,000 game ticks. It does not wait a day to arm.
    first.is_some_and(|first| first.saturating_add(MIGRATION_TICKS) > now)
}

pub(crate) fn boss_defeated(world: World<'_>, boss: Entity<'_>) {
    let (Ok(data), Some(key), Ok(mobs), Some(now)) = (
        saved_data::require(),
        DEFEAT.get(),
        mobs::require(),
        world.game_time(),
    ) else {
        return;
    };
    // Forge's createWitherRose override needs a living vanilla kill credit,
    // not merely a zero-health carrier or an environmental /kill. The key is
    // save-global, like ACWorldData backed by the original Overworld.
    if mobs.kill_credit(boss).is_none()
        || data.read(&world, *key).is_some()
        || !data.write(&world, *key, &now.to_le_bytes())
    {
        return;
    }
    if let (Ok(entities), Ok(messages)) = (entities::require(), lifecycle::require()) {
        for id in entities.players(world) {
            entities.with_entity(world, id, |entity| {
                if mobs.game_mode(entity) != Some(3) && let Some(player) = entity.as_player() {
                    messages.send_component(player, r#"{"translate":"entity.alexscaves.luxtructosaurus.slain_message","fallback":"New forms are taking shape within Amber Monoliths...","color":"gold"}"#, true);
                }
            });
        }
    }
}

pub(crate) fn tick(world: World<'_>, now: i64, pos: Pos, state: u32, incarnation: u64) {
    let _ = advance(world, now, pos, state, incarnation);
}

fn advance(world: World<'_>, now: i64, pos: Pos, state: u32, incarnation: u64) -> Option<()> {
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != state || snapshot.incarnation != incarnation {
        return None;
    }
    let mut nbt: Nbt = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut wait = integer(&nbt, TIMER).max(0);
    let first = first_defeat(world);
    let defeated = first.is_some();
    let preempt = migration_active(now, first) && nbt.get(MIGRATED) != Some(&Value::Byte(1));
    if preempt || (wait == 0 && pending(&nbt).is_none()) {
        let pool = Candidates::current(world, pos)?;
        wait = prepare(
            world,
            &mut nbt,
            select(world, pos, &pool, defeated, preempt),
            preempt,
        )?;
    }
    if wait == 0 {
        let player = witness(world, pos)?;
        let pool = Candidates::current(world, pos)?;
        let id = pending(&nbt)?;
        let Some(row) = pool.rows().into_iter().find(|row| row.id == id) else {
            // Do not spawn a removed pool entry after a live biome/data change.
            nbt.remove(PENDING);
            nbt.remove(COUNT);
            let updated = fastnbt::to_bytes(&nbt).ok()?;
            return world.compare_entity(pos, &snapshot, &updated).then_some(());
        };
        if (row.id == ATL && !defeated) || !publish(world, pos, &row, integer(&nbt, COUNT), player)
        {
            return None;
        }
        if let Ok(effects) = effects::require() {
            effects.play_sound(
                world,
                center(pos),
                "alexscaves:amber_monolith_summon",
                SOUND_BLOCKS,
                1.,
                1.,
            );
        }
        wait = prepare(
            world,
            &mut nbt,
            select(world, pos, &pool, defeated, false),
            false,
        )?;
    }
    nbt.insert(TIMER.into(), Value::Int(wait - 1));
    let updated = fastnbt::to_bytes(&nbt).ok()?;
    world.compare_entity(pos, &snapshot, &updated).then_some(())
}
fn integer(nbt: &Nbt, key: &str) -> i32 {
    match nbt.get(key) {
        Some(Value::Int(value)) => *value,
        _ => 0,
    }
}

fn pending(nbt: &Nbt) -> Option<&str> {
    let Value::String(id) = nbt.get(PENDING)? else {
        return None;
    };
    Some(id)
}

fn prepare(
    world: World<'_>,
    nbt: &mut Nbt,
    row: Option<Species<'_>>,
    migration: bool,
) -> Option<i32> {
    let mean = *MEAN.get()?;
    let count = if let Some(row) = row {
        if row.count[1] > row.count[0] {
            Some(row.count[0] + world.random_int(row.count[1] - row.count[0])?)
        } else {
            Some(row.count[0])
        }
    } else {
        None
    };
    let wait = (mean / 2).saturating_add(world.random_int(mean)?);
    let wait = if migration {
        (wait.saturating_add(3) / 4).saturating_add(100)
    } else {
        wait
    };
    if let (Some(row), Some(count)) = (row, count) {
        nbt.insert(PENDING.into(), Value::String(row.id.into()));
        nbt.insert(COUNT.into(), Value::Int(count));
    } else {
        nbt.remove(PENDING);
        nbt.remove(COUNT);
    }
    if migration {
        nbt.insert(MIGRATED.into(), Value::Byte(1));
    }
    Some(wait)
}

fn select<'a>(
    world: World<'_>,
    pos: Pos,
    pool: &'a Candidates,
    defeated: bool,
    migration: bool,
) -> Option<Species<'a>> {
    let mut entries = pool.rows();
    if migration && entries.iter().any(|row| row.id == ATL) {
        entries.retain(|row| row.id == ATL);
    }
    let total = entries
        .iter()
        .try_fold(0_i32, |sum, row| sum.checked_add(row.weight))?;
    if total <= 0 {
        return None;
    }
    let mut last: Option<Species<'_>> = None;
    let tries = 4 + world.random_int(8)?;
    let es = entities::require().ok()?;
    let tags = tags::require().ok()?;
    let center = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    let nearby = es.entities_matching(
        world,
        center.map(|v| v - 64.),
        center.map(|v| v + 65.),
        -1,
        0,
    );
    for _ in 0..tries {
        if let Some(row) = last
            && (row.id != ATL || defeated)
            && !tags.contains("entity_type", "alexscaves:amber_monolith_skips", row.id)
            && !nearby.iter().any(|id| {
                es.with_entity(world, *id, |mob| {
                    mob.flags() & ENTITY_ALIVE != 0
                        && crate::mob_catalog::logical_entity_id(mob) == row.id
                }) == Some(true)
            })
        {
            return Some(row);
        }
        let mut roll = world.random_int(total)?;
        last = entries.iter().copied().find(|row| {
            roll -= row.weight;
            roll < 0
        });
    }
    last
}
fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|axis| f64::from(axis) + 0.5)
}

fn witness(world: World<'_>, pos: Pos) -> Option<i32> {
    let es = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let at = center(pos);
    es.players(world).into_iter().find(|id| {
        es.with_entity(world, *id, |player| {
            player.flags() & ENTITY_ALIVE != 0
                && mobs.game_mode(player) != Some(3)
                && player.view().is_some_and(|p| {
                    p.position
                        .iter()
                        .zip(at)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f64>()
                        < 28. * 28.
                })
        }) == Some(true)
    })
}

fn publish(world: World<'_>, origin: Pos, row: &Species<'_>, count: i32, witness: i32) -> bool {
    let (Ok(native), Ok(entities)) = (mobs::require(), entities::require()) else {
        return false;
    };
    let mut released = false;
    for _ in 0..count.clamp(0, row.count[1]) {
        for _ in 0..6 {
            let Some(pos) = sample(world, origin, row) else {
                continue;
            };
            let ground = row.pool.map_or_else(
                || ground(world, pos, row),
                |category| native.biome_spawner_position(world, origin, pos, category, row.id),
            );
            if !ground {
                continue;
            }
            let [x, _, z] = center(pos);
            let at = [x, f64::from(pos.y), z];
            let [width, height] = row.size;
            let half = width / 2.;
            let lo = [x - half, at[1], z - half];
            let hi = [x + half, at[1] + height, z + half];
            // Use native collision against the released physical dimensions
            // before publishing a smaller vanilla carrier.
            if entities.with_entity(world, witness, |player| {
                player.collision_box_clear(at, lo, hi)
            }) != Some(Some(true))
            {
                continue;
            }
            let Some(id) =
                native.spawn_with_reason(world, row.id, at, vanilla_spawn_reason::CHUNK_GENERATION)
            else {
                continue;
            };
            let yaw = world.random_float().unwrap_or(0.) * 360.;
            entities.with_entity(world, id, |actor| {
                if row.pool == Some(CAVE_CATEGORY) {
                    // The original finalizes the entire paid herd with one
                    // group-data object, not a new solitary adult every time.
                    crate::candy_spawns::finalize_cave_creature_birth(world, actor, released);
                }
                actor.change(&EntityChange {
                    mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                    yaw,
                    body_yaw: yaw,
                    head_yaw: yaw,
                    ..Default::default()
                });
            });
            released = true;
            break;
        }
    }
    released
}

fn sample(world: World<'_>, pos: Pos, row: &Species<'_>) -> Option<Pos> {
    for _ in 0..20 {
        let mut candidate = Pos {
            x: pos.x + world.random_int(20)? - 10,
            y: pos.y + 1,
            z: pos.z + world.random_int(20)? - 10,
        };
        while candidate.y > pos.y - 20 && replaceable(world, candidate) == Some(true) {
            candidate.y -= 1;
        }
        if candidate.y <= pos.y - 20 || world.block_state(candidate).is_none() {
            continue;
        }
        candidate.y += 1;
        if !row.cave_bound() || !world.can_see_sky(candidate) {
            return Some(candidate);
        }
    }
    None
}

fn replaceable(world: World<'_>, pos: Pos) -> Option<bool> {
    Some(
        state_properties::require()
            .ok()?
            .get(world.block_state(pos)?)?
            .replaceable,
    )
}

fn ground(world: World<'_>, feet: Pos, row: &Species<'_>) -> bool {
    let floor = Pos {
        y: feet.y - 1,
        ..feet
    };
    let kind = || {
        let state = world.block_state(floor)?;
        CONTENT.get()?.describe_state(state)
    };
    let (Some(block), Ok(tags)) = (kind(), tags::require()) else {
        return false;
    };
    let block = block.split('[').next().unwrap_or_default();
    if !world.face_sturdy(floor, 1)
        || world.fluid_id(feet).as_deref() != Some("minecraft:empty")
        || world.fluid_id(floor).as_deref() != Some("minecraft:empty")
    {
        return false;
    }
    if row.id == FROG {
        return tags.contains("block", "minecraft:frogs_spawnable_on", block)
            && world.raw_brightness(feet, 0).is_some_and(|light| light > 8);
    }
    tags.contains("block", "alexscaves:dinosaurs_spawnable_on", block)
        || (row.id == SUB
            && (block == "alexscaves:pewen_branch"
                || tags.contains("block", "minecraft:logs", block)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_monolith_keys_preserve_saved_counters() {
        assert_eq!(COUNT, "SpawnCount");
        assert_eq!(TIMER, "SpawnMobsIn");
        assert_eq!(MIGRATED, "PostBossSpawn");
    }

    #[test]
    fn first_defeat_arms_immediately_and_expires_at_24000() {
        assert!(!migration_active(900, None));
        assert!(migration_active(900, Some(900)));
        assert!(migration_active(24_899, Some(900)));
        assert!(!migration_active(24_900, Some(900)));
    }
}

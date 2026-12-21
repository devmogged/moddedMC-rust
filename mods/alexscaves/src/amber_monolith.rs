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
    lifecycle, mobs,
    saved_data::{self, Key},
    tags,
};

use crate::{CONTENT, abyssal_altar::Nbt};

pub(crate) const ID: &str = "alexscaves:amber_monolith";
const CAVE: &str = "alexscaves:primordial_caves";
const ATL: &str = "alexscaves:atlatitan";
const SUB: &str = "alexscaves:subterranodon";
const FROG: &str = "minecraft:frog";
const PENDING: &str = "EntityType";
const COUNT: &str = "SpawnCount";
const TIMER: &str = "SpawnMobsIn";
const MIGRATED: &str = "PostBossSpawn";
const MEAN: i32 = 32_000;
const MIGRATION_TICKS: i64 = 24_000;
static DEFEAT: OnceLock<Key> = OnceLock::new();

struct Species {
    id: &'static str,
    weight: i32,
    count: [i32; 2],
    size: [f64; 2],
}

const POOL: &[Species] = &[
    species(SUB, 6, [3, 5], [1.75, 1.2]),
    species("alexscaves:vallumraptor", 6, [6, 7], [0.8, 1.5]),
    species("alexscaves:grottoceratops", 27, [2, 4], [2.3, 2.5]),
    species("alexscaves:tremorsaurus", 5, [1, 1], [2.5, 3.85]),
    species("alexscaves:relicheirus", 13, [1, 1], [2.65, 5.9]),
    species(FROG, 7, [1, 2], [0.5, 0.5]),
    species(ATL, 10, [2, 3], [5.0, 8.0]),
];

const fn species(id: &'static str, weight: i32, count: [i32; 2], size: [f64; 2]) -> Species {
    Species {
        id,
        weight,
        count,
        size,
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
    mobs::require()?.require_extension(mobs::MobsExtension::SpawnContext)?;
    mobs::require()?.require_extension(mobs::MobsExtension::TravelRelationships)?;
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
    CONTENT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_active_entity_tick_end(reg, &[ID], tick)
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

fn tick(world: World<'_>, now: i64, pos: Pos, state: u32, incarnation: u64) {
    let _ = advance(world, now, pos, state, incarnation);
}

fn advance(world: World<'_>, now: i64, pos: Pos, state: u32, incarnation: u64) -> Option<()> {
    if world.in_biome(pos, CAVE) != Some(true) {
        return None;
    }
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != state || snapshot.incarnation != incarnation {
        return None;
    }
    let mut nbt: Nbt = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut wait = integer(&nbt, TIMER).max(0);
    let first = first_defeat(world);
    let defeated = first.is_some();
    let preempt = migration_active(now, first) && nbt.get(MIGRATED) != Some(&Value::Byte(1));
    if preempt || pending(&nbt).is_none() {
        wait = prepare(
            world,
            &mut nbt,
            select(world, pos, defeated, preempt)?,
            preempt,
        )?;
    }
    if wait > 0 {
        nbt.insert(TIMER.into(), Value::Int(wait - 1));
    } else if let Some(row) = pending(&nbt)
        && (row.id != ATL || defeated)
        && let Some(player) = witness(world, pos)
        && publish(world, pos, row, integer(&nbt, COUNT), player)
    {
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
        prepare(world, &mut nbt, select(world, pos, defeated, false)?, false)?;
        let next = integer(&nbt, TIMER);
        nbt.insert(TIMER.into(), Value::Int(next - 1));
    } else {
        return None;
    }
    let updated = fastnbt::to_bytes(&nbt).ok()?;
    world.compare_entity(pos, &snapshot, &updated).then_some(())
}
fn integer(nbt: &Nbt, key: &str) -> i32 {
    match nbt.get(key) {
        Some(Value::Int(value)) => *value,
        _ => 0,
    }
}

fn pending(nbt: &Nbt) -> Option<&'static Species> {
    let Value::String(id) = nbt.get(PENDING)? else {
        return None;
    };
    POOL.iter().find(|row| row.id == id)
}

fn prepare(world: World<'_>, nbt: &mut Nbt, row: &Species, migration: bool) -> Option<i32> {
    let count = row.count[0]
        + if row.count[1] > row.count[0] {
            world.random_int(row.count[1] - row.count[0])?
        } else {
            0
        };
    let wait = MEAN / 2 + world.random_int(MEAN)?;
    let wait = if migration {
        (wait + 3) / 4 + 100
    } else {
        wait
    };
    nbt.insert(PENDING.into(), Value::String(row.id.into()));
    nbt.insert(COUNT.into(), Value::Int(count));
    nbt.insert(TIMER.into(), Value::Int(wait));
    if migration {
        nbt.insert(MIGRATED.into(), Value::Byte(1));
    }
    Some(wait)
}

fn select(world: World<'_>, pos: Pos, defeated: bool, migration: bool) -> Option<&'static Species> {
    if migration {
        // The 2.0.2 migration filter leaves only the Atlatitan row. Its
        // attempts eventually fall back to their last sample, also Atlatitan.
        return POOL.iter().find(|row| row.id == ATL);
    }
    let entries = POOL.iter();
    let total = entries.clone().map(|row| row.weight).sum();
    let mut last = None;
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
            && (row != ATL || defeated)
            && !tags.contains("entity_type", "alexscaves:amber_monolith_skips", row)
            && !nearby.iter().any(|id| {
                es.with_entity(world, *id, |mob| {
                    crate::mob_catalog::logical_entity_id(mob) == row
                }) == Some(true)
            })
        {
            return POOL.iter().find(|entry| entry.id == row);
        }
        let mut roll = world.random_int(total)?;
        last = entries
            .clone()
            .find(|row| {
                roll -= row.weight;
                roll < 0
            })
            .map(|row| row.id);
    }
    POOL.iter().find(|row| Some(row.id) == last)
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

fn publish(world: World<'_>, origin: Pos, row: &Species, count: i32, witness: i32) -> bool {
    let (Ok(native), Ok(entities)) = (mobs::require(), entities::require()) else {
        return false;
    };
    let mut released = false;
    for _ in 0..count.clamp(0, row.count[1]) {
        for _ in 0..6 {
            let Some(pos) = sample(world, origin, row) else {
                continue;
            };
            if !ground(world, pos, row) {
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

fn sample(world: World<'_>, pos: Pos, row: &Species) -> Option<Pos> {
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
        if row.id == FROG || !world.can_see_sky(candidate) {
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

fn ground(world: World<'_>, feet: Pos, row: &Species) -> bool {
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
    fn first_defeat_arms_immediately_and_expires_at_24000() {
        assert!(!migration_active(900, None));
        assert!(migration_active(900, Some(900)));
        assert!(migration_active(24_899, Some(900)));
        assert!(!migration_active(24_900, Some(900)));
    }
}

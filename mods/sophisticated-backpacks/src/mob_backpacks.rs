//! Spawned backpacks carry their rolled loot until a physical carrier is first bound.

use super::*;
use moddedmc_api::{
    Pos,
    equipment::{self, Equipment, EquipmentDropActorKind, Slot, SpawnRandom, vanilla_spawn_reason},
    mobs::{AttributeOperation, require_attribute_modifiers},
};

const SPAWNED: &str = "sophisticatedbackpacks:spawned_with_backpack";
const CONTENTS: &str = "sophisticatedbackpacks:spawn_contents";
const LEGACY_SPAWNED: &str = "sophisticatedbackpacks:mob_spawned";
const LEGACY_CONTENTS: &str = "sophisticatedbackpacks:mob_contents";
const MAX_CONTENT_BYTES: usize = moddedmc_api::abi::MAX_STACK_BYTES - 1024;
const MUSIC: &str = "sophisticatedbackpacks:mob_jukebox";
const MAIN: &str = "sophisticatedcore:main_color";
const ACCENT: &str = "sophisticatedcore:accent_color";
const HEALTH: &str = "minecraft:max_health";
const HEALTH_MODIFIER: &str = "sophisticatedbackpacks:backpack_bearer_health_bonus";

const MOBS: &[(&str, &str, u32, u32)] = &[
    ("minecraft:creeper", "desert_pyramid", 894731, 0),
    ("minecraft:drowned", "shipwreck_treasure", 9433559, 7969893),
    ("minecraft:enderman", "end_city_treasure", 1447446, 0),
    ("minecraft:evoker", "woodland_mansion", 9804699, 1973274),
    ("minecraft:husk", "desert_pyramid", 7958625, 15125652),
    ("minecraft:piglin", "bastion_bridge", 10051392, 16380836),
    (
        "minecraft:piglin_brute",
        "bastion_treasure",
        5843472,
        16380836,
    ),
    ("minecraft:pillager", "pillager_outpost", 5451574, 9804699),
    ("minecraft:skeleton", "simple_dungeon", 12698049, 4802889),
    ("minecraft:stray", "igloo_chest", 6387319, 14543594),
    ("minecraft:vex", "woodland_mansion", 8032420, 15265265),
    ("minecraft:vindicator", "woodland_mansion", 9804699, 2580065),
    ("minecraft:witch", "buried_treasure", 3407872, 5349438),
    (
        "minecraft:wither_skeleton",
        "nether_bridge",
        1315860,
        4672845,
    ),
    ("minecraft:zombie", "simple_dungeon", 44975, 7969893),
    (
        "minecraft:zombie_villager",
        "village/village_armorer",
        5651507,
        7969893,
    ),
    (
        "minecraft:zombified_piglin",
        "bastion_other",
        15373203,
        5009705,
    ),
];
const TIER_DIFFICULTY: [u8; 6] = [0, 1, 1, 2, 3, 4];
const DROP_MULTIPLIER: [f32; 6] = [1.0, 1.25, 1.5, 3.0, 4.5, 6.0];

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    chance: f32,
    add_loot: bool,
    buff_health: bool,
    buff_with_potion_effects: bool,
    equip_with_armor: bool,
    play_jukebox: bool,
    drop_to_fake_players: bool,
    backpack_drop_chance: f32,
    looting_chance_increase_per_level: f32,
    leather_weight: u32,
    copper_weight: u32,
    iron_weight: u32,
    gold_weight: u32,
    diamond_weight: u32,
    netherite_weight: u32,
    min_backpack_tier_mid_difficulty: usize,
    min_backpack_tier_high_difficulty: usize,
    local_difficulty_effects_backpack_spawns: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            chance: 0.01,
            add_loot: crate::release_settings::ADD_LOOT,
            buff_health: crate::release_settings::BUFF_HEALTH,
            buff_with_potion_effects: crate::release_settings::BUFF_WITH_POTION_EFFECTS,
            equip_with_armor: crate::release_settings::EQUIP_WITH_ARMOR,
            play_jukebox: crate::release_settings::PLAY_JUKEBOX,
            drop_to_fake_players: false,
            backpack_drop_chance: 0.5,
            looting_chance_increase_per_level: 0.15,
            leather_weight: crate::release_settings::LEATHER_WEIGHT,
            copper_weight: crate::release_settings::COPPER_WEIGHT,
            iron_weight: crate::release_settings::IRON_WEIGHT,
            gold_weight: crate::release_settings::GOLD_WEIGHT,
            diamond_weight: crate::release_settings::DIAMOND_WEIGHT,
            netherite_weight: crate::release_settings::NETHERITE_WEIGHT,
            min_backpack_tier_mid_difficulty:
                crate::release_settings::MIN_BACKPACK_TIER_MID_DIFFICULTY,
            min_backpack_tier_high_difficulty:
                crate::release_settings::MIN_BACKPACK_TIER_HIGH_DIFFICULTY,
            local_difficulty_effects_backpack_spawns:
                crate::release_settings::LOCAL_DIFFICULTY_EFFECTS_BACKPACK_SPAWNS,
        }
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();
static LOOT_TABLES: OnceLock<HashMap<String, Option<String>>> = OnceLock::new();

// Presence controls eligibility independently of the optional loot table. Only
// the existing vanilla spawn callback domain is supported here.
fn entity_loot_tables(data: Option<&[u8]>) -> HashMap<String, Option<String>> {
    let document = data.and_then(|raw| serde_json::from_slice::<serde_json::Value>(raw).ok());
    let Some(configured) = document
        .as_ref()
        .and_then(|doc| doc.get("entityLootTableList"))
    else {
        return MOBS
            .iter()
            .map(|(kind, table, ..)| (kind.to_string(), Some(format!("minecraft:chests/{table}"))))
            .collect();
    };
    let mut tables = HashMap::new();
    let Some(entries) = configured.as_array() else {
        return tables;
    };
    for entry in entries {
        let Some((kind, table)) = entry.as_str().and_then(|entry| entry.split_once('|')) else {
            continue;
        };
        if !MOBS.iter().any(|(id, ..)| *id == kind) {
            continue;
        }
        if table == "null" {
            tables.insert(kind.to_string(), None);
        } else if table.len() <= 256 && storage_config::valid_id(table) {
            tables.insert(kind.to_string(), Some(table.to_string()));
        }
    }
    tables
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    equipment
        .require_equipment_drop_actor()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    // The host admits these hooks only with the actual native actor policy installed.
    // Do not register the older bool-only callback if the identity is unavailable.
    for (name, ..) in TIERS {
        equipment.on_equipment_drop_actor::<SpawnedBackpackDropPolicy>(
            registry,
            &format!("{NS}{name}"),
        )?;
    }
    let dir = moddedmc_api::data_dir();
    let data = std::fs::read(dir.join("entity-backpacks.json"))
        .or_else(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                std::fs::read(dir.join("mob-backpacks.json"))
            } else {
                Err(error)
            }
        })
        .ok();
    let config = data
        .as_deref()
        .and_then(|data| serde_json::from_slice(data).ok())
        .unwrap_or_default();
    let _ = CONFIG.set(config);
    let _ = LOOT_TABLES.set(entity_loot_tables(data.as_deref()));
    for (kind, ..) in MOBS {
        equipment.on_vanilla_spawn(registry, kind, spawn)?;
    }
    for (name, ..) in TIERS {
        let id = format!("{NS}{name}");
        equipment.on_equipment_conversion(registry, &id, converted)?;
    }
    Ok(())
}

fn converted(world: World<'_>, source: Entity<'_>, target: Entity<'_>, stack: &[u8]) {
    if spawned_marker(stack) != Some(Some(Value::Byte(1))) {
        return;
    }
    if let Ok(equipment) = equipment::require() {
        equipment.inherit_max_health(source, target, HEALTH_MODIFIER);
    }
    let previous = PLAYING
        .try_lock()
        .ok()
        .and_then(|mut playing| playing.remove(&(world.id(), source.id())));
    if let (Some(host), Some(track)) = (HOST.get(), previous)
        && host.mobs.uuid(source) == Some(track.uuid)
    {
        host.effects
            .stop_entity_audio(world, source.id(), &track.sound);
    }
}

fn drop_allowed(config: Config, actor: EquipmentDropActorKind) -> bool {
    match actor {
        EquipmentDropActorKind::NonPlayer => false,
        EquipmentDropActorKind::ClientBackedPlayer => true,
        EquipmentDropActorKind::SimulatedPlayer => config.drop_to_fake_players,
    }
}

fn drop_chance(config: Config, tier: usize, looting: u32) -> f32 {
    ((config.backpack_drop_chance.clamp(0.0, 1.0)
        + looting as f32 * config.looting_chance_increase_per_level.clamp(0.0, 0.3))
        * DROP_MULTIPLIER[tier])
        .min(1.0)
}

struct SpawnedBackpackDropPolicy;

impl equipment::EquipmentDropActorChanceHandler for SpawnedBackpackDropPolicy {
    fn chance(raw: &[u8], actor: EquipmentDropActorKind, looting: u32) -> Option<f32> {
        equipment_drop(raw, actor, looting)
    }
}

fn equipment_drop(raw: &[u8], actor: EquipmentDropActorKind, looting: u32) -> Option<f32> {
    equipment_drop_with_config(
        raw,
        actor,
        looting,
        CONFIG.get().copied().unwrap_or_default(),
    )
}

fn equipment_drop_with_config(
    raw: &[u8],
    actor: EquipmentDropActorKind,
    looting: u32,
    config: Config,
) -> Option<f32> {
    if spawned_marker(raw)? != Some(Value::Byte(1)) {
        return None;
    }
    if !drop_allowed(config, actor) {
        return Some(0.0);
    }
    let tier = usize::from(tier(&item_id(raw)?)?);
    Some(drop_chance(config, tier, looting))
}

fn tier_weights(config: Config, difficulty: f32) -> (usize, [u32; 6]) {
    let first = if config.local_difficulty_effects_backpack_spawns {
        match ((3.0 / 6.75 * difficulty - 0.1).floor() as u32).min(2) {
            1 => config.min_backpack_tier_mid_difficulty,
            2 => config.min_backpack_tier_high_difficulty,
            _ => 0,
        }
    } else {
        0
    };
    (
        first.min(TIER_DIFFICULTY.len()),
        [
            config.leather_weight,
            config.copper_weight,
            config.iron_weight,
            config.gold_weight,
            config.diamond_weight,
            config.netherite_weight,
        ]
        .map(|weight| weight.min(9999)),
    )
}

fn roll_index(weights: &[u32], random: &mut SpawnRandom<'_>) -> Option<usize> {
    let total: u32 = weights.iter().sum();
    if total == 0 {
        return None;
    }
    let mut roll = (random.next_u64() % u64::from(total)) as u32;
    weights.iter().position(|&weight| {
        if roll < weight {
            true
        } else {
            roll -= weight;
            false
        }
    })
}

fn spawn(world: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    let _ = spawn_backpack(world, mob, reason, &mut random);
}

fn spawn_backpack(
    world: World<'_>,
    mob: Entity<'_>,
    reason: u32,
    random: &mut SpawnRandom<'_>,
) -> Option<()> {
    let config = CONFIG.get().copied().unwrap_or_default();
    let kind = mob.type_id();
    let loot = LOOT_TABLES.get()?.get(kind)?;
    if config.chance <= 0.0
        || matches!(
            reason,
            vanilla_spawn_reason::LOAD
                | vanilla_spawn_reason::DIMENSION_TRAVEL
                | vanilla_spawn_reason::CONVERSION
        )
        || (reason == vanilla_spawn_reason::EVENT
            && matches!(
                kind,
                "minecraft:evoker"
                    | "minecraft:pillager"
                    | "minecraft:vindicator"
                    | "minecraft:witch"
            ))
    {
        return None;
    }
    let inverse_chance = (1.0 / config.chance.clamp(f32::MIN_POSITIVE, 1.0)) as u64;
    if !random.next_u64().is_multiple_of(inverse_chance) {
        return None;
    }
    let equipment = equipment::require().ok()?;
    if equipment.living_armor(mob)?[1] != "minecraft:air" {
        return None;
    }
    let (_, _, main, accent) = MOBS.iter().find(|(id, ..)| *id == kind)?;
    let regional_difficulty = equipment.regional_difficulty(mob)?;
    let (first, weights) = tier_weights(config, regional_difficulty);
    let tier = roll_index(&weights[first..], random)? + first;
    let difficulty = TIER_DIFFICULTY[tier];
    let carrier = format!("{NS}{}", TIERS[tier].0);
    let raw = marker(&carrier)?;
    let raw = tank::set_field(&raw, SPAWNED, Value::Byte(1))?;
    let raw = tank::set_field(&raw, MAIN, Value::Int((0xff00_0000 | main) as i32))?;
    let mut raw = tank::set_field(&raw, ACCENT, Value::Int((0xff00_0000 | accent) as i32))?;
    let size = Bag::new(tier as u8).items.len();
    let (mut contents, music) = if config.play_jukebox
        && tier_config::profile(tier as u8).is_some_and(|profile| profile.upgrade_slot_count > 0)
        && random.next_u64().is_multiple_of(4)
    {
        music_loot(&carrier, size, random)
    } else {
        (Vec::new(), None)
    };
    if config.add_loot {
        let rolls = u32::from(difficulty) + (random.next_u64() % 3) as u32;
        if let Some(loot) = loot.as_deref() {
            contents.extend(roll_contents(
                world,
                mob,
                loot,
                rolls,
                size - contents.len(),
                random,
            ));
        }
    }
    if !contents.is_empty() {
        let values = contents
            .into_iter()
            .map(|raw| {
                Value::ByteArray(fastnbt::ByteArray::new(
                    raw.into_iter().map(|b| b as i8).collect(),
                ))
            })
            .collect();
        raw = tank::set_field(&raw, CONTENTS, Value::List(values))?;
    }
    if !equipment.set_living_equipment(mob, Slot::Chest, Some(&raw), true) {
        return None;
    }
    if let Some(music) = music
        && let Ok(bytes) = fastnbt::to_bytes(&music)
    {
        mob.set_data(MUSIC, &bytes);
    }
    if config.buff_with_potion_effects {
        add_effects(mob, difficulty, random);
    }
    if config.buff_health && difficulty > 0 {
        add_health(mob, difficulty);
    }
    if config.equip_with_armor {
        add_armor(equipment, mob, tier, regional_difficulty, random);
    }
    Some(())
}

#[derive(Serialize, Deserialize)]
struct Music {
    carrier: String,
    discs: Vec<String>,
}

fn music_loot(
    carrier: &str,
    size: usize,
    random: &mut SpawnRandom<'_>,
) -> (Vec<Vec<u8>>, Option<Music>) {
    const DISCS: &[&str] = &[
        "11",
        "13",
        "5",
        "blocks",
        "bounce",
        "cat",
        "chirp",
        "creator",
        "creator_music_box",
        "far",
        "lava_chicken",
        "mall",
        "mellohi",
        "otherside",
        "pigstep",
        "precipice",
        "relic",
        "stal",
        "strad",
        "tears",
        "wait",
        "ward",
    ];
    let Some(host) = HOST.get() else {
        return (Vec::new(), None);
    };
    let advanced = random.next_u64().is_multiple_of(4);
    let upgrade = if advanced {
        "advanced_jukebox_upgrade"
    } else {
        "jukebox_upgrade"
    };
    let Some(upgrade) = marker(&format!("{NS}{upgrade}")) else {
        return (Vec::new(), None);
    };
    let count = if advanced {
        let groups = (jukebox::capacity(&upgrade).unwrap_or_default() / 3).max(1);
        1 + (random.next_u64() % groups as u64) as usize
    } else {
        1
    };
    let mut contents = vec![upgrade];
    let mut candidates: Vec<_> = DISCS
        .iter()
        .filter_map(|name| {
            let id = format!("minecraft:music_disc_{name}");
            let raw = marker(&id)?;
            (host.stacks.info(&raw).is_some() && jukebox::song(&raw).is_some()).then_some((id, raw))
        })
        .collect();
    let mut discs = Vec::new();
    for _ in 0..count.min(size.saturating_sub(1)).min(candidates.len()) {
        let index = (random.next_u64() % candidates.len() as u64) as usize;
        let (id, raw) = candidates.swap_remove(index);
        discs.push(id);
        contents.push(raw);
    }
    let music = (!discs.is_empty()).then(|| Music {
        carrier: carrier.to_owned(),
        discs,
    });
    (contents, music)
}

struct Playing {
    uuid: [u8; 16],
    sound: String,
    until: u64,
    next: usize,
}

static PLAYING: TrackedMap<(usize, i32), Playing> = TrackedMap::new();

pub(super) fn reconcile_playing(world: World<'_>, now: u64) {
    let Some(host) = HOST.get() else { return };
    let mob_ids: Vec<i32> = {
        let Ok(playing) = PLAYING.lock() else {
            return;
        };
        if playing.is_empty() {
            return;
        }
        playing
            .keys()
            .filter(|&&(wid, _)| wid == world.id())
            .map(|&(_, eid)| eid)
            .collect()
    };
    for id in mob_ids {
        host.entities.with_entity(world, id, |entity| {
            music_tick(world, entity, now);
        });
    }
}

pub(super) fn music_tick(world: World<'_>, mob: Entity<'_>, now: u64) {
    let Some(host) = HOST.get() else { return };
    let key = (world.id(), mob.id());
    let music = mob
        .data(MUSIC)
        .and_then(|bytes| fastnbt::from_bytes::<Music>(&bytes).ok());
    if music.is_none() && !PLAYING.has_entries() {
        return;
    }
    let Ok(mut playing) = PLAYING.try_lock() else {
        return;
    };
    if music.is_none() && !playing.contains_key(&key) {
        return;
    }
    let Some(uuid) = host.mobs.uuid(mob) else {
        return;
    };
    let armed = music.as_ref().is_some_and(|music| {
        mob.flags() & moddedmc_api::abi::ENTITY_ALIVE != 0
            && equipment::require()
                .ok()
                .and_then(|eq| eq.living_armor(mob))
                .is_some_and(|armor| armor[1] == music.carrier)
    });
    let previous = playing.get(&key).filter(|track| track.uuid == uuid);
    if !armed {
        if let Some(previous) = playing.remove(&key).filter(|track| track.uuid == uuid) {
            host.effects
                .stop_entity_audio(world, mob.id(), &previous.sound);
        }
        return;
    }
    if previous.is_some_and(|track| now < track.until) {
        return;
    }
    let Some(Music { discs, .. }) = music else {
        return;
    };
    if discs.is_empty() || discs.len() > 16 {
        return;
    }
    let index = previous.map_or(0, |track| track.next) % discs.len();
    let Some(song) = marker(&discs[index]).and_then(|raw| jukebox::song(&raw)) else {
        return;
    };
    if host.effects.start_entity_audio(
        world,
        mob.id(),
        &song.sound,
        moddedmc_api::effects::SOUND_RECORDS,
        1.0,
        1.0,
        song.ticks,
        false,
    ) {
        playing.insert(
            key,
            Playing {
                uuid,
                sound: song.sound,
                until: now.saturating_add(u64::from(song.ticks)),
                next: index + 1,
            },
        );
    }
}

pub(super) fn retire_music(world: World<'_>) {
    if !PLAYING.has_entries() {
        return;
    }
    let Some(host) = HOST.get() else { return };
    if let Ok(mut playing) = PLAYING.try_lock() {
        playing.retain(|&(id, entity), track| {
            id != world.id()
                || host.entities.with_entity(world, entity, |entity| {
                    host.mobs.uuid(entity) == Some(track.uuid)
                }) == Some(true)
        });
    }
}

fn roll_contents(
    world: World<'_>,
    mob: Entity<'_>,
    table: &str,
    thirds: u32,
    max_slots: usize,
    random: &mut SpawnRandom<'_>,
) -> Vec<Vec<u8>> {
    let (Ok(loot), Some(view)) = (moddedmc_api::container_loot::require(), mob.view()) else {
        return Vec::new();
    };
    let [x, y, z] = view.position.map(|p| p.floor() as i32);
    let pos = Pos { x, y, z };
    let mut contents = Vec::new();
    for portion in (0..thirds.div_ceil(3)).map(|i| (thirds - 3 * i).min(3)) {
        let Some(mut items) = loot.roll_entity(
            world,
            pos,
            table,
            mob.type_id(),
            "minecraft:generic",
            random.next_u64() as i64,
        ) else {
            continue;
        };
        let count = (items.len() * portion as usize / 3).min(max_slots - contents.len());
        for _ in 0..count {
            let slot = (random.next_u64() % items.len() as u64) as usize;
            let raw = items.swap_remove(slot);
            if processing::safe_stack(&raw) {
                contents.push(raw);
            }
        }
    }
    contents
}

fn add_health(mob: Entity<'_>, difficulty: u8) {
    let Some(host) = HOST.get() else { return };
    let Ok(modifiers) = require_attribute_modifiers() else {
        return;
    };
    let Some(max) = mob.attribute_value(HEALTH) else {
        return;
    };
    let bonus = max * f64::from(difficulty);
    if modifiers.set(
        mob,
        HEALTH,
        HEALTH_MODIFIER,
        bonus,
        AttributeOperation::AddValue,
        true,
    ) {
        host.mobs.heal(mob, bonus as f32);
    }
}

fn add_effects(mob: Entity<'_>, minimum: u8, random: &mut SpawnRandom<'_>) {
    let mut choices = [
        ("minecraft:resistance", 1),
        ("minecraft:fire_resistance", 0),
        ("minecraft:absorption", 0),
        ("minecraft:health_boost", 0),
        ("minecraft:speed", 0),
        ("minecraft:strength", 0),
    ];
    if random.next_u64().is_multiple_of(2) {
        choices[0].0 = "minecraft:regeneration";
    }
    let difficulty = minimum.max((random.next_u64() % 4) as u8);
    let mut available = choices.len();
    for _ in 0..usize::from(difficulty + 2).min(available) {
        let index = (random.next_u64() % available as u64) as usize;
        let (kind, maximum) = choices[index];
        available -= 1;
        choices.swap(index, available);
        let amplifier = minimum
            .max((random.next_u64() % u64::from(difficulty + 1)) as u8)
            .min(maximum);
        mob.add_effect(kind, 36_000, amplifier, false, true);
    }
}

fn add_armor(
    equipment: Equipment,
    mob: Entity<'_>,
    tier: usize,
    regional_difficulty: f32,
    random: &mut SpawnRandom<'_>,
) {
    const MATERIALS: [&str; 5] = ["netherite", "diamond", "golden", "iron", "leather"];
    const WEIGHTS: [u32; 5] = [1, 3, 9, 27, 81];
    const START: [usize; 6] = [3, 3, 2, 1, 0, 0];
    for (slot, piece) in [
        (Slot::Head, "helmet"),
        (Slot::Legs, "leggings"),
        (Slot::Feet, "boots"),
    ] {
        let first = if tier == 1 && slot == Slot::Head {
            2
        } else {
            START[tier]
        };
        let end = first + if tier == 5 { 1 } else { 2 };
        let Some(index) = roll_index(&WEIGHTS[first..end], random) else {
            continue;
        };
        let Some(raw) = marker(&format!("minecraft:{}_{piece}", MATERIALS[first + index])) else {
            continue;
        };
        let difficulty = u64::from(TIER_DIFFICULTY[tier]);
        let enchanted = if random.next_u64().is_multiple_of(6 - difficulty) {
            let special = ((regional_difficulty - 2.0) / 2.0).clamp(0.0, 1.0);
            let power = (5.0 + special * 18.0 + difficulty as f32 * 6.0) as i32;
            moddedmc_api::enchantments::require()
                .ok()
                .and_then(|registry| {
                    registry.apply_tagged(&raw, "minecraft:on_mob_spawn_equipment", power)
                })
        } else {
            None
        };
        equipment.set_living_equipment(
            mob,
            slot,
            Some(enchanted.as_deref().unwrap_or(&raw)),
            false,
        );
    }
}

/// Unopened mob bags can already own generated loot. Their separate opening
/// policy must run before any inventory-over-item interaction can use them.
pub(super) fn plain_for_stash(raw: &[u8]) -> bool {
    [SPAWNED, CONTENTS, LEGACY_SPAWNED, LEGACY_CONTENTS]
        .iter()
        .all(|key| matches!(tank::field(raw, key), Some(None)))
}

/// Take the bounded loot image from an uninitialized carrier. The replacement
/// and the archive are committed together by the caller.
fn spawned_marker(raw: &[u8]) -> Option<Option<Value>> {
    Some(tank::field(raw, SPAWNED)?.or(tank::field(raw, LEGACY_SPAWNED)?))
}

pub(super) fn clear_spawn_metadata(custom: &mut HashMap<String, Value>) {
    for key in [SPAWNED, CONTENTS, LEGACY_SPAWNED, LEGACY_CONTENTS] {
        custom.remove(key);
    }
}

pub(super) fn bind(raw: &[u8], bag: &mut Bag) -> Option<Vec<u8>> {
    let Some(spawned) = spawned_marker(raw)? else {
        return Some(raw.to_vec());
    };
    if spawned != Value::Byte(1) {
        return None;
    }
    if let Some(contents) = tank::field(raw, CONTENTS)?.or(tank::field(raw, LEGACY_CONTENTS)?) {
        let Value::List(items) = contents else {
            return None;
        };
        if items.len() > bag.items.len() {
            return None;
        }
        let mut size = 0;
        for (slot, item) in bag.items.iter_mut().zip(items) {
            let Value::ByteArray(bytes) = item else {
                return None;
            };
            size += bytes.len();
            if size > MAX_CONTENT_BYTES {
                return None;
            }
            let stack: Vec<u8> = bytes.into_inner().into_iter().map(|b| b as u8).collect();
            let music_upgrade = single_item_id(&stack).is_some_and(|id| {
                matches!(
                    id.as_str(),
                    "sophisticatedbackpacks:jukebox_upgrade"
                        | "sophisticatedbackpacks:advanced_jukebox_upgrade"
                )
            });
            if (!processing::safe_stack(&stack) && !music_upgrade)
                || stack_count(&stack).is_none_or(|count| count <= 0)
            {
                return None;
            }
            *slot = Some(stack);
        }
    }
    let mut fields = stack_fields(raw)?;
    let Value::Compound(components) = fields.get_mut("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get_mut("minecraft:custom_data")? else {
        return None;
    };
    clear_spawn_metadata(custom);
    fastnbt::to_bytes(&fields).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_entity_loot_list_preserves_all_default_tables() {
        let defaults = entity_loot_tables(None);
        assert_eq!(defaults.len(), 17);
        for (kind, table, ..) in MOBS {
            assert_eq!(
                defaults.get(*kind),
                Some(&Some(format!("minecraft:chests/{table}")))
            );
        }
        assert_eq!(entity_loot_tables(Some(br#"{"chance":1}"#)), defaults);
    }

    #[test]
    fn configured_mobs_distinguish_eligibility_from_optional_qualified_loot() {
        let tables = entity_loot_tables(Some(
            br#"{"entityLootTableList":[
                "minecraft:creeper|null",
                "minecraft:creeper|minecraft:chests/jungle_temple_dispenser",
                "minecraft:witch|null",
                "minecraft:zombie|pack_example:mob/zombie",
                "pack_example:other|null"
            ]}"#,
        ));
        assert_eq!(tables.len(), 3);
        assert_eq!(
            tables.get("minecraft:creeper").and_then(Option::as_deref),
            Some("minecraft:chests/jungle_temple_dispenser")
        );
        assert_eq!(tables.get("minecraft:witch"), Some(&None));
        assert_eq!(
            tables.get("minecraft:zombie").and_then(Option::as_deref),
            Some("pack_example:mob/zombie")
        );
        assert!(!tables.contains_key("minecraft:enderman"));
        assert!(!tables.contains_key("pack_example:other"));
    }

    #[test]
    fn explicit_invalid_entries_do_not_expand_the_callback_domain() {
        let tables = entity_loot_tables(Some(
            br#"{"entityLootTableList":[
                "minecraft:creeper|null",
                "minecraft:creeper|bad_unqualified",
                "minecraft:zombie|x:bad|extra",
                "minecraft:witch|UPPER:case",
                "minecraft:skeleton|",
                7
            ]}"#,
        ));
        assert_eq!(
            tables,
            HashMap::from([("minecraft:creeper".to_string(), None)])
        );
        assert!(entity_loot_tables(Some(br#"{"entityLootTableList":[]}"#)).is_empty());
        assert!(entity_loot_tables(Some(br#"{"entityLootTableList":null}"#)).is_empty());
    }
}

#[cfg(test)]
mod fake_player_drop_tests {
    use super::*;

    #[test]
    fn fake_player_drop_defaults_off_and_requires_explicit_enable() {
        let default = Config::default();
        let omitted: Config = serde_json::from_str("{}").unwrap();
        let enabled: Config = serde_json::from_str(r#"{"dropToFakePlayers":true}"#).unwrap();
        for config in [default, omitted] {
            assert!(!config.drop_to_fake_players);
            assert!(drop_allowed(
                config,
                EquipmentDropActorKind::ClientBackedPlayer
            ));
            assert!(!drop_allowed(
                config,
                EquipmentDropActorKind::SimulatedPlayer
            ));
            assert!(!drop_allowed(config, EquipmentDropActorKind::NonPlayer));
        }
        assert!(enabled.drop_to_fake_players);
        assert!(drop_allowed(
            enabled,
            EquipmentDropActorKind::ClientBackedPlayer
        ));
        assert!(drop_allowed(
            enabled,
            EquipmentDropActorKind::SimulatedPlayer
        ));
        assert!(!drop_allowed(enabled, EquipmentDropActorKind::NonPlayer));
    }

    #[test]
    fn eligible_actor_keeps_original_tier_and_looting_formula() {
        let off = Config {
            backpack_drop_chance: 0.2,
            looting_chance_increase_per_level: 0.15,
            ..Config::default()
        };
        let on = Config {
            drop_to_fake_players: true,
            ..off
        };
        for (tier, multiplier) in DROP_MULTIPLIER.into_iter().enumerate() {
            for looting in [0, 1, 4] {
                let expected = ((0.2 + looting as f32 * 0.15) * multiplier).min(1.0);
                assert_eq!(drop_chance(off, tier, looting), expected);
                assert_eq!(drop_chance(on, tier, looting), expected);
            }
        }
        let clamped = Config {
            backpack_drop_chance: -1.0,
            looting_chance_increase_per_level: 2.0,
            ..off
        };
        assert_eq!(drop_chance(clamped, 0, 0), 0.0);
        assert_eq!(drop_chance(clamped, 0, 1), 0.3);
        assert_eq!(drop_chance(clamped, 5, 1), 1.0);
    }

    #[test]
    fn spawned_and_legacy_carriers_apply_actual_actor_gate() {
        let ordinary = marker("sophisticatedbackpacks:diamond_backpack").unwrap();
        let off = Config {
            backpack_drop_chance: 1.0,
            ..Config::default()
        };
        let on = Config {
            drop_to_fake_players: true,
            ..off
        };
        for key in [SPAWNED, LEGACY_SPAWNED] {
            let spawned = tank::set_field(&ordinary, key, Value::Byte(1)).unwrap();
            for config in [off, on] {
                assert_eq!(
                    equipment_drop_with_config(
                        &spawned,
                        EquipmentDropActorKind::NonPlayer,
                        0,
                        config
                    ),
                    Some(0.0)
                );
                assert_eq!(
                    equipment_drop_with_config(
                        &spawned,
                        EquipmentDropActorKind::ClientBackedPlayer,
                        0,
                        config
                    ),
                    Some(1.0)
                );
                assert_eq!(
                    equipment_drop_with_config(
                        &spawned,
                        EquipmentDropActorKind::SimulatedPlayer,
                        0,
                        config
                    ),
                    Some(if config.drop_to_fake_players {
                        1.0
                    } else {
                        0.0
                    })
                );
            }
        }
    }

    #[test]
    fn unspawned_carrier_leaves_native_drop_rule_untouched() {
        let ordinary = marker("sophisticatedbackpacks:backpack").unwrap();
        for actor in [
            EquipmentDropActorKind::NonPlayer,
            EquipmentDropActorKind::ClientBackedPlayer,
            EquipmentDropActorKind::SimulatedPlayer,
        ] {
            assert_eq!(equipment_drop(&ordinary, actor, 3), None);
        }
    }
}

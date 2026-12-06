//! Native monster backpack equipment and player-kill drops.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    container_loot::{self, ContainerLoot},
    content::World,
    entities::Entity,
    equipment::{self, DropDecision, Equipment, Slot, SpawnRandom, vanilla_spawn_reason as spawn},
    mobs::{self, Mobs, MobsExtension},
};
use serde::Deserialize;

use crate::{
    NS, TIERS, custom_data, dye, item_id, marker, stack_count, stack_fields, tier, tier_config,
};

const SPAWNED: &str = "sophisticatedbackpacks:mob_spawned";
const CONTENTS: &str = "sophisticatedbackpacks:mob_contents";
const WEIGHTS: [u32; 6] = [625, 250, 125, 25, 5, 1];
const MIN_DIFFICULTY: [u32; 6] = [0, 1, 1, 2, 3, 4];
const DROP_MULTIPLIER: [f32; 6] = [1.0, 1.25, 1.5, 3.0, 4.5, 6.0];
const MAX_CONTENT_BYTES: usize = moddedmc_api::abi::MAX_STACK_BYTES - 1024;

// Release Config.EntityBackpackAdditionsConfig and EntityBackpackColors.
const BEARERS: [(&str, &str, u32, u32); 17] = [
    ("creeper", "desert_pyramid", 894731, 0),
    ("drowned", "shipwreck_treasure", 9433559, 7969893),
    ("enderman", "end_city_treasure", 1447446, 0),
    ("evoker", "woodland_mansion", 9804699, 1973274),
    ("husk", "desert_pyramid", 7958625, 15125652),
    ("piglin", "bastion_bridge", 10051392, 16380836),
    ("piglin_brute", "bastion_treasure", 5843472, 16380836),
    ("pillager", "pillager_outpost", 5451574, 9804699),
    ("skeleton", "simple_dungeon", 12698049, 4802889),
    ("stray", "igloo_chest", 6387319, 14543594),
    ("vex", "woodland_mansion", 8032420, 15265265),
    ("vindicator", "woodland_mansion", 9804699, 2580065),
    ("witch", "buried_treasure", 3407872, 5349438),
    ("wither_skeleton", "nether_bridge", 1315860, 4672845),
    ("zombie", "simple_dungeon", 44975, 7969893),
    (
        "zombie_villager",
        "village/village_armorer",
        5651507,
        7969893,
    ),
    ("zombified_piglin", "bastion_other", 15373203, 5009705),
];

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    chance: f32,
    add_loot: bool,
    backpack_drop_chance: f32,
    looting_chance_increase_per_level: f32,
    local_difficulty_effects_backpack_spawns: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            chance: 0.01,
            add_loot: true,
            backpack_drop_chance: 0.5,
            looting_chance_increase_per_level: 0.15,
            local_difficulty_effects_backpack_spawns: true,
        }
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();
static HOST: OnceLock<(Equipment, ContainerLoot, Mobs)> = OnceLock::new();

fn load_config() -> Config {
    let path = moddedmc_api::data_dir().join("entity-backpacks.json");
    let result = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
            .ok()
            .filter(|config| {
                (0.0..=1.0).contains(&config.chance)
                    && (0.0..=1.0).contains(&config.backpack_drop_chance)
                    && (0.0..=0.3).contains(&config.looting_chance_increase_per_level)
            }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Config::default(),
        Err(_) => None,
    };
    result.unwrap_or_else(|| {
        moddedmc_api::warn("Backpacks: invalid entity-backpacks.json; using release defaults");
        Config::default()
    })
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let equipment = equipment::require()?;
    equipment.require_vanilla_spawn()?;
    equipment.require_living_actions()?;
    equipment.require_spawn_drop_rules()?;
    let loot = container_loot::require()?;
    loot.require_explicit_rolls()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::RaidContext)?;
    let _ = HOST.set((equipment, loot, mobs));
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let &(equipment, _, _) = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    let config = CONFIG.get_or_init(load_config);
    // The drop rule also applies to carriers saved while new spawn rolls were enabled.
    for (item, _, _, _) in TIERS {
        equipment.on_death_drop(reg, &format!("{NS}{item}"), drop_backpack)?;
    }
    if config.chance > 0.0 {
        for (kind, _, _, _) in BEARERS {
            equipment.on_vanilla_spawn(reg, &format!("minecraft:{kind}"), on_spawn)?;
        }
    }
    Ok(())
}

fn min_tier(difficulty: f32) -> usize {
    ((3.0 / 6.75 * difficulty - 0.1).floor() as usize).min(2)
}

fn tier_for_draw(minimum: usize, mut draw: u32) -> Option<u8> {
    for (tier, weight) in WEIGHTS.into_iter().enumerate().skip(minimum) {
        if draw < weight {
            return Some(tier as u8);
        }
        draw -= weight;
    }
    None
}

fn on_spawn(world: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    let (Some(&(equipment, loot, mobs)), Some(config)) = (HOST.get(), CONFIG.get()) else {
        return;
    };
    // Conversion carries existing equipment across. Trial spawners may supply
    // their own equipment; require an empty chest slot in that case.
    if matches!(
        reason,
        spawn::CONVERSION | spawn::LOAD | spawn::DIMENSION_TRAVEL
    ) || mobs.raid_member(world, mob) == Some(true)
        || reason == spawn::TRIAL_SPAWNER
            && equipment
                .living_armor(mob)
                .is_none_or(|armor| !matches!(armor[1].as_str(), "" | "minecraft:air"))
    {
        return;
    }
    let Some((_, table, main, accent)) = BEARERS
        .iter()
        .copied()
        .find(|&(kind, ..)| mob.type_id().trim_start_matches("minecraft:") == kind)
    else {
        return;
    };
    if random.below((1.0 / config.chance) as u32) != Some(0) {
        return;
    }
    let minimum = if config.local_difficulty_effects_backpack_spawns {
        min_tier(equipment.regional_difficulty(mob).unwrap_or_default())
    } else {
        0
    };
    let Some(tier) = random
        .below(WEIGHTS[minimum..].iter().sum())
        .and_then(|draw| tier_for_draw(minimum, draw))
    else {
        return;
    };
    let Some(extra_rolls) = random.below(3) else {
        return;
    };
    let factor_thirds = MIN_DIFFICULTY[tier as usize] + extra_rolls;
    let mut contents = Vec::new();
    if config.add_loot
        && factor_thirds > 0
        && let Some(view) = mob.view()
    {
        let [x, y, z] = view.position.map(|coordinate| coordinate.floor() as i32);
        let pos = Pos { x, y, z };
        let key = format!("minecraft:chests/{table}");
        let mut thirds = factor_thirds;
        while thirds > 0 {
            if let Some(mut loot) = loot.roll_entity(
                world,
                pos,
                &key,
                mob.type_id(),
                "minecraft:generic",
                random.next_u64() as i64,
            ) {
                let wanted = loot.len() * thirds.min(3) as usize / 3;
                for index in 0..wanted {
                    if let Some(offset) = random.below((loot.len() - index) as u32) {
                        loot.swap(index, index + offset as usize);
                    }
                }
                loot.truncate(wanted);
                contents.extend(loot);
            }
            thirds = thirds.saturating_sub(3);
        }
    }
    if let Some(stack) = spawn_stack(tier, main, accent, contents) {
        let _ = equipment.set_living_equipment(mob, Slot::Chest, Some(&stack), true);
    }
}

fn spawn_stack(tier: u8, main: u32, accent: u32, contents: Vec<Vec<u8>>) -> Option<Vec<u8>> {
    let name = TIERS.get(tier as usize)?.0;
    let raw = marker(&format!("{NS}{name}"))?;
    let mut stack = stack_fields(&raw)?;
    let capacity = tier_config::profile(tier)?.inventory_slot_count;
    let mut size = 0;
    let contents: Vec<Value> = contents
        .into_iter()
        .take(capacity)
        .take_while(|bytes| {
            size += bytes.len();
            size <= MAX_CONTENT_BYTES
        })
        .map(|bytes| Value::ByteArray(ByteArray::new(bytes.into_iter().map(|b| b as i8).collect())))
        .collect();
    let mut data = HashMap::from([
        (SPAWNED.into(), Value::Byte(1)),
        (dye::MAIN.into(), Value::Int((main | 0xff000000) as i32)),
        (dye::ACCENT.into(), Value::Int((accent | 0xff000000) as i32)),
    ]);
    if !contents.is_empty() {
        data.insert(CONTENTS.into(), Value::List(contents));
    }
    stack.insert(
        "components".into(),
        Value::Compound(HashMap::from([(
            "minecraft:custom_data".into(),
            Value::Compound(data),
        )])),
    );
    fastnbt::to_bytes(&stack).ok()
}

fn drop_probability(config: &Config, tier: u8, looting: u32) -> f32 {
    (config.backpack_drop_chance + config.looting_chance_increase_per_level * looting as f32)
        * DROP_MULTIPLIER[tier as usize]
}

fn drop_backpack(
    raw: &[u8],
    slot: Slot,
    caused_by_player: bool,
    looting: u32,
    mut random: SpawnRandom<'_>,
) -> DropDecision {
    if slot != Slot::Chest
        || custom_data(raw).and_then(|mut data| data.remove(SPAWNED)) != Some(Value::Byte(1))
    {
        return DropDecision::Vanilla;
    }
    let tier = item_id(raw).and_then(|item| tier(&item));
    if caused_by_player
        && tier.zip(CONFIG.get()).is_some_and(|(tier, config)| {
            random.next_f32() < drop_probability(config, tier, looting)
        })
    {
        DropDecision::DropIntact
    } else {
        DropDecision::Suppress
    }
}

/// The generated contents remain in the physical stack until its archive is
/// initialized. The carrier rewrite and archive postimage share one commit.
pub(super) fn initial_contents(raw: &[u8], capacity: usize) -> Option<Vec<Vec<u8>>> {
    let Some(mut data) = custom_data(raw) else {
        return Some(Vec::new());
    };
    let Some(contents) = data.remove(CONTENTS) else {
        return Some(Vec::new());
    };
    let Value::List(contents) = contents else {
        return None;
    };
    if contents.len() > capacity || data.get(SPAWNED) != Some(&Value::Byte(1)) {
        return None;
    }
    let mut size = 0;
    contents
        .into_iter()
        .map(|entry| {
            let Value::ByteArray(bytes) = entry else {
                return None;
            };
            size += bytes.len();
            if size > MAX_CONTENT_BYTES {
                return None;
            }
            let bytes: Vec<u8> = bytes.into_inner().into_iter().map(|b| b as u8).collect();
            stack_count(&bytes)?;
            item_id(&bytes)?;
            Some(bytes)
        })
        .collect()
}

pub(super) fn clear_spawn_metadata(data: &mut HashMap<String, Value>) {
    data.remove(SPAWNED);
    data.remove(CONTENTS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_ranges_and_source_drop_multiplier() {
        assert_eq!(min_tier(0.0), 0);
        assert_eq!(min_tier(3.0), 1);
        assert_eq!(min_tier(5.0), 2);
        assert_eq!(tier_for_draw(0, 624), Some(0));
        assert_eq!(tier_for_draw(0, 625), Some(1));
        assert_eq!(tier_for_draw(2, 125), Some(3));
        assert_eq!(tier_for_draw(2, 156), None);
        let config = Config::default();
        assert_eq!(drop_probability(&config, 0, 0), 0.5);
        assert_eq!(drop_probability(&config, 1, 1), 0.65 * 1.25);
    }

    #[test]
    fn initialization_moves_exact_contents_into_a_new_archive_record_once() {
        let item = marker("minecraft:diamond").unwrap();
        let raw = spawn_stack(0, 0x112233, 0x445566, vec![item.clone()]).unwrap();
        let mut store = crate::Store::default();
        let (id, rewritten) = store.initialize_carrier(&raw).unwrap();
        assert_eq!(store.bags[&id].items[0], Some(item));
        let data = custom_data(&rewritten).unwrap();
        assert!(!data.contains_key(CONTENTS));
        assert!(!data.contains_key(SPAWNED));
        assert_eq!(data[dye::MAIN], Value::Int(0xff112233u32 as i32));
        assert!(store.initialize_carrier(&rewritten).is_none());
        assert_eq!(store.bags.len(), 1);
    }
}

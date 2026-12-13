//! Configurable monster equipment distributions, using the 10.18 defaults.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, Difficulty, World, WorldExtension},
    entities::Entity,
    equipment::{self, Slot, SpawnRandom, vanilla_spawn_reason},
};
use std::{collections::HashSet, sync::OnceLock};

const DEFAULT_FILE: &str = concat!(
    "# mobs (comma-separated) dimensions (comma-separated or *) chance (or *) | head | chest | legs | feet | main hand | off hand\n",
    "# Space-separated item IDs; duplicates increase weight. Empty slots are allowed.\n",
    "minecraft:zombie minecraft:overworld * | rustedchainmail_helmet rustednorman_helmet rustedkettlehat rustedbarbute rustedgreathelm | rustedchainmail_chestplate rustedcrusader_chestplate rustedhalfarmor_chestplate | rustedchainmail_leggings | rustedchainmail_boots rustedcrusader_boots | rusted_bastardsword rusted_bastardsword rusted_heavymace | corruptedroundshield\n",
    "minecraft:skeleton minecraft:overworld * | rustedchainmail_helmet rustednorman_helmet rustedkettlehat rustedbarbute rustedgreathelm | rustedchainmail_chestplate rustedcrusader_chestplate rustedhalfarmor_chestplate | rustedchainmail_leggings | rustedchainmail_boots rustedcrusader_boots | rusted_bastardsword minecraft:bow | corruptedroundshield\n",
    "minecraft:piglin_brute,minecraft:zombified_piglin * * | minecraft:golden_helmet | minecraft:golden_chestplate brigandine_chestplate | minecraft:golden_leggings | minecraft:golden_boots gambeson_boots | gold_bastardsword gold_guisarme gold_shortsword gold_lochaberaxe | gold_buckler gold_target\n",
    "minecraft:wither_skeleton * 0.3 | sallet maximilian_helmet maximilian_helmet | gothic_chestplate maximilian_chestplate | gothic_leggings maximilian_leggings | gothic_boots | steel_zweihander steel_flamebladedsword steel_lucernhammer |\n",
);
const SLOTS: [Slot; 6] = [
    Slot::Head,
    Slot::Chest,
    Slot::Legs,
    Slot::Feet,
    Slot::MainHand,
    Slot::OffHand,
];
type ResolvedSlots = [Vec<Vec<u8>>; SLOTS.len()];

#[derive(Debug)]
struct Pool {
    mobs: Vec<String>,
    dimensions: Vec<String>,
    chance: f64,
    slots: [Vec<String>; 6],
    resolved_slots: OnceLock<ResolvedSlots>,
}

impl Pool {
    fn parse(line: &str, default_chance: f64) -> Option<Self> {
        let mut columns = line.split('|');
        let mut header = columns.next()?.split_whitespace();
        let mobs: Vec<String> = header.next()?.split(',').map(str::to_owned).collect();
        if mobs.iter().any(|mob| !mob.starts_with("minecraft:")) {
            return None;
        }
        let dimensions = match header.next()? {
            "*" => Vec::new(),
            ids => ids.split(',').map(str::to_owned).collect(),
        };
        let chance = match header.next()? {
            "*" => default_chance,
            value => value.parse::<f64>().ok()?,
        };
        if header.next().is_some() || !(0.0..=1.0).contains(&chance) {
            return None;
        }
        let mut slots = std::array::from_fn(|_| Vec::new());
        for slot in &mut slots {
            for item in columns.next()?.split_whitespace() {
                slot.push(if item.contains(':') {
                    item.to_owned()
                } else {
                    format!("magistuarmory:{item}")
                });
            }
        }
        if columns.next().is_some() {
            return None;
        }
        Some(Self {
            mobs,
            dimensions,
            chance,
            slots,
            resolved_slots: OnceLock::new(),
        })
    }

    fn matches(&self, kind: &str, dimension: &str) -> bool {
        // Vanilla spawn hooks return the entity's resource name, which may
        // omit the minecraft namespace. Custom namespaces remain distinct.
        let kind = kind.strip_prefix("minecraft:").unwrap_or(kind);
        self.mobs
            .iter()
            .any(|mob| mob.strip_prefix("minecraft:") == Some(kind))
            && (self.dimensions.is_empty() || self.dimensions.iter().any(|id| id == dimension))
    }

    fn retain_items(&mut self, enabled: impl Fn(&str) -> bool) {
        for slot in &mut self.slots {
            slot.retain(|id| enabled(id));
        }
    }

    fn resolve_slots(&self, mut resolve: impl FnMut(&str) -> Option<Vec<u8>>) -> &ResolvedSlots {
        self.resolved_slots.get_or_init(|| {
            self.slots
                .each_ref()
                .map(|slot| slot.iter().filter_map(|id| resolve(id)).collect())
        })
    }
}

static POOLS: OnceLock<Vec<Pool>> = OnceLock::new();

fn roll_bound(count: usize, chance: f64) -> usize {
    if count == 0 || chance <= 0.0 {
        return 0;
    }
    (count as f64 / chance).min(f64::from(i32::MAX)) as usize
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    let equipment = equipment::require()?;
    equipment.require_vanilla_spawn()?;
    equipment.require_stack_slot()?;
    let content = content::require()?;
    content.require_extension(WorldExtension::MobWorldQueries)?;
    content.require_extension(WorldExtension::Dimension)?;
    content.require_extension(WorldExtension::Random)?;
    let path = moddedmc_api::data_dir().join("mobs_equipment.txt");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Err(error) = std::fs::write(path, DEFAULT_FILE) {
                moddedmc_api::warn(&format!(
                    "Epic Knights: cannot create monster pools: {error}"
                ));
            }
            DEFAULT_FILE.to_owned()
        }
        Err(error) => {
            moddedmc_api::warn(&format!("Epic Knights: cannot read monster pools: {error}"));
            DEFAULT_FILE.to_owned()
        }
    };
    // GeneralConfig.java stores a float. MobEquipment widens it before slot rolls.
    let chance = f64::from(crate::config::general().equip_chance);
    let mut pools = Vec::new();
    for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(mut pool) = Pool::parse(line, chance) {
            // The release resolves registered item IDs before constructing its
            // weighted slot lists; disabled items must not consume a roll.
            pool.retain_items(crate::config::item_enabled);
            pools.push(pool);
        } else {
            moddedmc_api::warn(&format!(
                "Epic Knights: invalid monster pool on line {}",
                index + 1
            ));
        }
    }
    let _ = POOLS.set(pools);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let pools = POOLS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let mut kinds = HashSet::new();
    for kind in pools.iter().flat_map(|pool| &pool.mobs) {
        if kinds.insert(kind.as_str()) {
            match equipment.on_vanilla_spawn(reg, kind, equip_spawn) {
                Ok(()) => {}
                Err(RegistrationError::InvalidDefinition) => {
                    moddedmc_api::warn(&format!("Epic Knights: unknown vanilla mob {kind}"));
                }
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn equip_spawn(world: World<'_>, mob: Entity<'_>, reason: u32, _random: SpawnRandom<'_>) {
    if matches!(
        reason,
        vanilla_spawn_reason::LOAD | vanilla_spawn_reason::DIMENSION_TRAVEL
    ) {
        return;
    }
    let config = crate::config::general();
    if !config.equip_monsters || (config.hard_only && world.difficulty() != Some(Difficulty::Hard))
    {
        return;
    }
    let Some(pools) = POOLS.get() else {
        return;
    };
    let kind = mob.type_id();
    let dimension = world.dimension_id().unwrap_or_default();
    let matching: Vec<_> = pools
        .iter()
        .filter(|pool| pool.matches(kind, dimension))
        .collect();
    if matching.is_empty() {
        return;
    }
    let Some(index) = world.random_int(matching.len() as i32) else {
        return;
    };
    let pool = matching[index as usize];
    let Ok(equipment) = equipment::require() else {
        return;
    };
    // The item registry is frozen by the time mobs spawn. Resolve stack IDs
    // before any slot roll, as the release does when loading its pools.
    let slots = pool.resolve_slots(|item| {
        let stack = fastnbt::to_bytes(&fastnbt::nbt!({"id": item, "count": 1i32})).ok()?;
        equipment.stack_slot(&stack).map(|_| stack)
    });
    for (slot, items) in SLOTS.into_iter().zip(slots) {
        let chance = if slot == Slot::OffHand {
            pool.chance * 0.5
        } else {
            pool.chance
        };
        let bound = roll_bound(items.len(), chance);
        let Some(item) = (bound > 0)
            .then(|| world.random_int(bound as i32))
            .flatten()
            .and_then(|index| items.get(index as usize))
        else {
            if config.override_equipment {
                equipment.set_living_equipment(mob, slot, None, false);
            }
            continue;
        };
        equipment.set_living_equipment(mob, slot, Some(item), false);
    }
}

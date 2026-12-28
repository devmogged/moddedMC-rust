//! The shipped 2.0.2 Candy Cavity introductions for the available native mobs.
//! Local density uses the biome's native named costs, not substitute weights.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, Content, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    mobs::{
        self, MobsExtension, NamedSpawnCategory, NamedSpawnPackLimits, Spawn, SpawnCategory,
        SpawnCheck, SpawnLocation,
    },
};

const BIOME: &str = "alexscaves:candy_cavity";
const CANIAC: &str = crate::caniac::ID;
const GUMBEEPER: &str = crate::gumbeeper::ID;
const CARAMEL_CUBE: &str = crate::caramel_cube::ID;
const GUM_WORM: &str = crate::gum_worm::ID;
const CANDICORN: &str = crate::candicorn::ID;
const GUMMY_BEAR: &str = crate::gummy_bear::ID;
const VARIANT_DATA: &str = "alexscaves:candy_variant";

// GummyColors' actual ordinal order is red, green, yellow, blue, pink.
// The five values are not interchangeable with item or texture ordering.
const GUMMY_FOOD: [&str; 5] = [
    "alexscaves:sweetish_fish_red",
    "alexscaves:sweetish_fish_green",
    "alexscaves:sweetish_fish_yellow",
    "alexscaves:sweetish_fish_blue",
    "alexscaves:sweetish_fish_pink",
];

fn variant_field(kind: &str) -> Option<&'static str> {
    match kind {
        CANDICORN => Some("Variant"),
        GUMMY_BEAR => Some("GummyColor"),
        _ => None,
    }
}

fn read_variant(kind: &str, bytes: Option<&[u8]>) -> Option<u8> {
    let field = variant_field(kind)?;
    let Some(bytes) = bytes else {
        // The original default is zero, including an old save without a variant.
        return Some(0);
    };
    let saved: std::collections::BTreeMap<String, fastnbt::Value> =
        fastnbt::from_bytes(bytes).ok()?;
    match saved.get(field)? {
        fastnbt::Value::Int(value) if (0..5).contains(value) => u8::try_from(*value).ok(),
        _ => None,
    }
}

fn variant_bytes(kind: &str, value: u8) -> Option<Vec<u8>> {
    if value >= 5 {
        return None;
    }
    let saved = std::collections::BTreeMap::from([(
        variant_field(kind)?,
        fastnbt::Value::Int(i32::from(value)),
    )]);
    fastnbt::to_bytes(&saved).ok()
}

fn write_variant(mob: Entity<'_>, kind: &str, value: u8) -> bool {
    variant_bytes(kind, value).is_some_and(|bytes| mob.set_data(VARIANT_DATA, &bytes))
}

fn fresh_variant_reason(reason: u32) -> bool {
    // Only the ordinary released natural/egg entrances selected by this port.
    // A bred child has already received its initiating parent's value, and
    // a saved actor must never roll a new value during hydration.
    matches!(
        reason,
        abi::vanilla_spawn_reason::NATURAL
            | abi::vanilla_spawn_reason::CHUNK_GENERATION
            | abi::vanilla_spawn_reason::SPAWN_ITEM_USE
    )
}

fn init_variant(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    if !fresh_variant_reason(reason) || mob.data(VARIANT_DATA).is_some() {
        return;
    }
    let Ok(native) = mobs::require() else {
        return;
    };
    let Some(kind) = native
        .kind(mob)
        .filter(|kind| variant_field(kind).is_some())
    else {
        return;
    };
    if let Some(value) = random.below(5).and_then(|roll| u8::try_from(roll).ok()) {
        write_variant(mob, kind, value);
    }
}

fn inherit_variant(_: World<'_>, parent: Entity<'_>, mate: Entity<'_>, child: Entity<'_>) {
    let Ok(native) = mobs::require() else {
        return;
    };
    if let Some(kind) = native.kind(child)
        && native.kind(parent) == Some(kind)
        && native.kind(mate) == Some(kind)
        && let Some(value) = read_variant(kind, parent.data(VARIANT_DATA).as_deref())
    {
        write_variant(child, kind, value);
    }
}

fn gummy_food_matches(value: Option<u8>, item: &str) -> Option<bool> {
    let index = GUMMY_FOOD.iter().position(|candidate| *candidate == item)?;
    Some(value.is_some_and(|value| usize::from(value) == index))
}

/// None is an unrelated item; false is a known fish of the wrong color.
pub(crate) fn gummy_food(bear: Entity<'_>, item: &str) -> Option<bool> {
    gummy_food_matches(
        read_variant(GUMMY_BEAR, bear.data(VARIANT_DATA).as_deref()),
        item,
    )
}

// ACEntityRegistry.CAVE_CREATURE is friendly but persistent, unlike DEEP_SEA_CREATURE.
// The native scheduler retains its separate cap and passive-category cadence.
const CAVE_CREATURE: NamedSpawnCategory<'static> = NamedSpawnCategory {
    id: "alexscaves:cave_creature",
    cap: 10,
    despawn_distance: 128,
    friendly: true,
    persistent: true,
};
const CAVE_CREATURES: [Spawn<'static, NamedSpawnCategory<'static>>; 2] = [
    cave_creature(CANDICORN, 4, 6),
    cave_creature(GUMMY_BEAR, 1, 3),
];

const POOL: [Spawn<'static>; 4] = [
    hostile(CANIAC, 100, 1, 1),
    hostile(GUMBEEPER, 100, 1, 2),
    hostile(CARAMEL_CUBE, 40, 2, 3),
    hostile(GUM_WORM, 80, 1, 1),
];

const fn hostile(
    kind: &'static str,
    weight: i32,
    min_count: i32,
    max_count: i32,
) -> Spawn<'static> {
    Spawn {
        kind,
        biomes: BIOME,
        category: SpawnCategory::Monster,
        weight,
        min_count,
        max_count,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    }
}

const fn cave_creature(
    kind: &'static str,
    min_count: i32,
    max_count: i32,
) -> Spawn<'static, NamedSpawnCategory<'static>> {
    Spawn {
        kind,
        biomes: BIOME,
        category: CAVE_CREATURE,
        weight: 100,
        min_count,
        max_count,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::MonsterSpawnDark)?;
    content.require_extension(WorldExtension::FluidId)?;
    let native = mobs::require()?;
    native.require_extension(MobsExtension::NaturalSpawns)?;
    native.require_extension(MobsExtension::SuccessfulSpawns)?;
    native.require_extension(MobsExtension::AgeAndBreeding)?;
    native.require_extension(MobsExtension::SpawnContext)?;
    native.require_extension(MobsExtension::OffspringInitialization)?;
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    mobs::require_named_natural_spawns()?;
    Ok(())
}

pub(crate) fn register(
    registry: &mut Registry<'_>,
    callback: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    let native = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for spawn in &POOL {
        native.add_spawn(registry, spawn, callback)?;
    }
    let named =
        mobs::require_named_natural_spawns().map_err(|_| RegistrationError::InvalidDefinition)?;
    for spawn in &CAVE_CREATURES {
        // Neither release class overrides Mob's inherited cluster cap or
        // adds a group stop. The biome row's group range is separate.
        named.add(
            registry,
            spawn,
            NamedSpawnPackLimits {
                max_cluster_size: 4,
                use_carrier_group_stop: false,
            },
            callback,
        )?;
        native.on_spawned(registry, spawn.kind, cave_creature_birth)?;
        native.on_spawn_context(registry, spawn.kind, init_variant)?;
        native.on_bred(registry, spawn.kind, inherit_variant)?;
    }
    Ok(())
}

pub(crate) fn owns(kind: &str) -> bool {
    matches!(
        kind,
        CANIAC | GUMBEEPER | CARAMEL_CUBE | GUM_WORM | CANDICORN | GUMMY_BEAR
    )
}

pub(crate) fn allows(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    if matches!(check.kind, CANDICORN | GUMMY_BEAR) {
        let below = check.position.offset(0, -1, 0);
        // Both authored placement methods require frosted chocolate under
        // the feet and an empty fluid state in both cells. Neither draws on light.
        let frosted = content::require()
            .ok()
            .and_then(|content| content.state(crate::candy_decor::FROSTED));
        return frosted.is_some()
            && world.block_state(below) == frosted
            && [check.position, below]
                .into_iter()
                .all(|pos| world.with_fluid_id(pos, |id| id == "minecraft:empty") == Some(true));
    }

    // The original additional draw is made only after vanilla's dark check,
    // never by reducing the biome table's declared weight.
    world.monster_spawn_dark(check.position) == Some(true)
        && match check.kind {
            CANIAC | GUMBEEPER => world.random_int(10) == Some(0),
            GUM_WORM => world.random_int(6) == Some(0),
            CARAMEL_CUBE => true,
            _ => false,
        }
}

// Both finalizeSpawn methods hand an AgeableMobGroupData chance to vanilla.
// The first successful birth is adult; only later births draw for a baby.
fn cave_creature_birth(world: World<'_>, entity: Entity<'_>, _: u8, _: u64, claimed: bool) -> bool {
    finalize_cave_creature_birth(world, entity, claimed)
}

pub(crate) fn finalize_cave_creature_birth(
    world: World<'_>,
    entity: Entity<'_>,
    has_older_member: bool,
) -> bool {
    let Ok(native) = mobs::require() else {
        return false;
    };
    let chance = match native.kind(entity) {
        Some(CANDICORN) => 0.2,
        Some(GUMMY_BEAR) => 0.25,
        _ => return false,
    };
    if has_older_member && world.random_float().is_some_and(|roll| roll <= chance) {
        native.set_age(entity, -24_000);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candy_variants_round_trip_exact_fields_and_food_ordinals() {
        for kind in [CANDICORN, GUMMY_BEAR] {
            assert_eq!(read_variant(kind, None), Some(0));
            for value in 0..5 {
                let bytes = variant_bytes(kind, value).unwrap();
                assert_eq!(read_variant(kind, Some(&bytes)), Some(value));
                let other = if kind == CANDICORN {
                    GUMMY_BEAR
                } else {
                    CANDICORN
                };
                assert_eq!(read_variant(other, Some(&bytes)), None);
            }
            assert!(variant_bytes(kind, 5).is_none());
            assert_eq!(read_variant(kind, Some(&[])), None);
        }
        for (value, fish) in GUMMY_FOOD.iter().enumerate() {
            let value = u8::try_from(value).unwrap();
            for color in 0..5 {
                assert_eq!(gummy_food_matches(Some(color), fish), Some(color == value));
            }
            assert_eq!(gummy_food_matches(None, fish), Some(false));
        }
        assert_eq!(gummy_food_matches(Some(0), "minecraft:cod"), None);
        assert_eq!(gummy_food_matches(Some(4), "minecraft:potion"), None);
    }

    #[test]
    fn candy_variant_spawn_does_not_override_offspring_or_saved_actors() {
        for reason in [
            abi::vanilla_spawn_reason::NATURAL,
            abi::vanilla_spawn_reason::CHUNK_GENERATION,
            abi::vanilla_spawn_reason::SPAWN_ITEM_USE,
        ] {
            assert!(fresh_variant_reason(reason));
        }
        for reason in [
            abi::vanilla_spawn_reason::BREEDING,
            abi::vanilla_spawn_reason::LOAD,
            abi::vanilla_spawn_reason::DIMENSION_TRAVEL,
            abi::vanilla_spawn_reason::MOB_SUMMONED,
        ] {
            assert!(!fresh_variant_reason(reason));
        }
    }
}

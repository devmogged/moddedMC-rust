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
const CANDICORN_VARIANT: &str = "alexscaves:candicorn_variant";
const GUMMY_BEAR_COLOR: &str = "alexscaves:gummy_bear_color";
// GummyColors' release ordinal order, not the registry's alphabetical order.
const GUMMY_FISH: [&str; 5] = [
    "alexscaves:sweetish_fish_red",
    "alexscaves:sweetish_fish_green",
    "alexscaves:sweetish_fish_yellow",
    "alexscaves:sweetish_fish_blue",
    "alexscaves:sweetish_fish_pink",
];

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
        native.on_spawn_context(registry, spawn.kind, living_color_spawn)?;
        native.on_bred(registry, spawn.kind, living_color_bred)?;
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

fn color_fields(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        CANDICORN => Some((CANDICORN_VARIANT, "Variant")),
        GUMMY_BEAR => Some((GUMMY_BEAR_COLOR, "GummyColor")),
        _ => None,
    }
}

fn decode_color(raw: Option<&[u8]>, field: &str) -> Option<usize> {
    let Some(raw) = raw else {
        // Both released entity data definitions start at ordinal zero.
        // Existing saves without the new compound retain that default.
        return Some(0);
    };
    let data: std::collections::BTreeMap<String, i32> = fastnbt::from_bytes(raw).ok()?;
    let color = usize::try_from(*data.get(field)?).ok()?;
    (color < GUMMY_FISH.len()).then_some(color)
}

fn color(mob: Entity<'_>, kind: &str) -> Option<usize> {
    let (key, field) = color_fields(kind)?;
    decode_color(mob.data(key).as_deref(), field)
}

fn encode_color(field: &str, value: usize) -> Option<Vec<u8>> {
    if value >= GUMMY_FISH.len() {
        return None;
    }
    fastnbt::to_bytes(&std::collections::BTreeMap::from([(
        field,
        i32::try_from(value).ok()?,
    )]))
    .ok()
}

fn set_color(mob: Entity<'_>, kind: &str, value: usize) {
    if let Some((key, field)) = color_fields(kind)
        && let Some(nbt) = encode_color(field, value)
    {
        mob.set_data(key, &nbt);
    }
}

pub(crate) fn gummy_food(bear: Entity<'_>, item: &str) -> bool {
    if !GUMMY_FISH.contains(&item) {
        return false;
    }
    color(bear, GUMMY_BEAR)
        .and_then(|variant| GUMMY_FISH.get(variant))
        .is_some_and(|food| *food == item)
}

fn living_color_spawn(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    // Fresh ordinary natural / egg / dispenser publication has its own native
    // random source. Bred children already received the initiating parent's
    // color in the pre-insertion callback; never overwrite it with a random roll.
    if !matches!(
        reason,
        abi::vanilla_spawn_reason::NATURAL
            | abi::vanilla_spawn_reason::CHUNK_GENERATION
            | abi::vanilla_spawn_reason::SPAWN_ITEM_USE
            | abi::vanilla_spawn_reason::DISPENSER
    ) {
        return;
    }
    let Some(kind) = mobs::require().ok().and_then(|mobs| mobs.kind(mob)) else {
        return;
    };
    if color_fields(kind).is_some()
        && let Some(variant) = random.below(5)
    {
        set_color(mob, kind, variant as usize);
    }
}

fn living_color_bred(_: World<'_>, parent: Entity<'_>, mate: Entity<'_>, baby: Entity<'_>) {
    let Ok(mobs) = mobs::require() else {
        return;
    };
    let Some(kind) = mobs.kind(baby) else {
        return;
    };
    if mobs.kind(parent) == Some(kind)
        && mobs.kind(mate) == Some(kind)
        && let Some(variant) = color(parent, kind)
    {
        set_color(baby, kind, variant);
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
mod color_tests {
    use super::*;

    #[test]
    fn release_colors_and_fish_order() {
        assert_eq!(
            GUMMY_FISH,
            [
                "alexscaves:sweetish_fish_red",
                "alexscaves:sweetish_fish_green",
                "alexscaves:sweetish_fish_yellow",
                "alexscaves:sweetish_fish_blue",
                "alexscaves:sweetish_fish_pink",
            ]
        );
        for kind in [CANDICORN, GUMMY_BEAR] {
            let (_, field) = color_fields(kind).unwrap();
            assert_eq!(decode_color(None, field), Some(0));
            for value in 0..5 {
                let nbt = encode_color(field, value).unwrap();
                assert_eq!(decode_color(Some(&nbt), field), Some(value));
            }
            assert!(encode_color(field, 5).is_none());
            for invalid in [-1, 5] {
                let raw = fastnbt::to_bytes(&std::collections::BTreeMap::from([(
                    field, invalid,
                )]))
                .unwrap();
                assert_eq!(decode_color(Some(&raw), field), None);
            }
        }
        assert!(color_fields(CANIAC).is_none());
    }
}

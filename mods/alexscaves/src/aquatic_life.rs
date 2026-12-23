//! Species behavior accompanying the release biome tables.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{Content, World},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    mobs::{self, MobsExtension},
};

pub(crate) const RADGILL: &str = "alexscaves:radgill";
pub(crate) const SWEETISH: &str = "alexscaves:sweetish_fish";
pub(crate) const SWEETISH_COLOR: &str = "alexscaves:gummy_color";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    crate::aquatic_goals::require(content)?;
    crate::lanternfish_school::require(content)?;
    crate::tripodfish_perch::require(content)?;
    crate::gossamer_worm::require(content)?;
    crate::hullbreaker::require(content)?;
    mobs::require()?.require_extension(MobsExtension::SpawnContext)?;
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    effects::require()?.require_mob_sounds()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let native = mobs::require_native_fish_buckets().map_err(missing)?;
    for (mob, wet, released) in [
        (RADGILL, 500, 2000),
        (SWEETISH, 400, 400),
        ("alexscaves:lanternfish", 200, 2000),
        ("alexscaves:sea_pig", 40, 2000),
        ("alexscaves:gossamer_worm", 300, 2000),
        ("alexscaves:tripodfish", 300, 2000),
    ] {
        native.air_supply(registry, mob, wet, released)?;
    }
    let fx = effects::require().map_err(missing)?;
    for mob in [
        RADGILL,
        SWEETISH,
        "alexscaves:lanternfish",
        "alexscaves:tripodfish",
    ] {
        let hurt = format!("{mob}_hurt");
        fx.mob_sounds(registry, mob, "", &hurt, &hurt, "")?;
    }
    fx.mob_sounds(
        registry,
        "alexscaves:gossamer_worm",
        "alexscaves:gossamer_worm_idle",
        "alexscaves:gossamer_worm_hurt",
        "alexscaves:gossamer_worm_death",
        "",
    )?;
    fx.mob_sounds(
        registry,
        crate::aquatic_goals::TRILOCARIS,
        "",
        "alexscaves:trilocaris_hurt",
        "alexscaves:trilocaris_death",
        "",
    )?;
    mobs::require()
        .map_err(missing)?
        .on_spawn_context(registry, SWEETISH, sweetish_spawn)?;
    crate::lanternfish_school::register(registry)?;
    crate::tripodfish_perch::register(registry)?;
    crate::gossamer_worm::register(registry)?;
    crate::hullbreaker::register(registry)?;
    crate::aquatic_goals::register(registry)
}

fn sweetish_spawn(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    // A bucket's item id fixes the color after the release's random spawn roll.
    let Some(variant) = random.below(5) else {
        return;
    };
    if reason != abi::vanilla_spawn_reason::BUCKET
        && let Ok(nbt) = fastnbt::to_bytes(&fastnbt::nbt!({"Variant": variant as i32}))
    {
        mob.set_data(SWEETISH_COLOR, &nbt);
    }
}

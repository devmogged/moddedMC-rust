use crate::aquatic_life::{RADGILL, SWEETISH, SWEETISH_COLOR};
use fastnbt::nbt;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    items::{self, Item},
    mobs,
};

const FISH_BUCKET_CARRIER: &str = "minecraft:cod_bucket";

const VESSELS: &[(&str, &str, &str)] = &[
    ("pewen_boat", "Pewen Boat", "minecraft:oak_boat"),
    (
        "pewen_chest_boat",
        "Pewen Boat with Chest",
        "minecraft:oak_chest_boat",
    ),
    ("thornwood_boat", "Thornwood Boat", "minecraft:oak_boat"),
    (
        "thornwood_chest_boat",
        "Thornwood Boat with Chest",
        "minecraft:oak_chest_boat",
    ),
    ("submarine", "Submarine", "minecraft:oak_boat"),
    (
        "gossamer_worm_bucket",
        "Bucket of Gossamer Worm",
        FISH_BUCKET_CARRIER,
    ),
    (
        "lanternfish_bucket",
        "Bucket of Lanternfish",
        FISH_BUCKET_CARRIER,
    ),
    (
        "tripodfish_bucket",
        "Bucket of Tripodfish",
        FISH_BUCKET_CARRIER,
    ),
    ("radgill_bucket", "Bucket of Radgill", FISH_BUCKET_CARRIER),
    ("sea_pig_bucket", "Bucket of Sea Pig", FISH_BUCKET_CARRIER),
    (
        "trilocaris_bucket",
        "Bucket of Trilocaris",
        FISH_BUCKET_CARRIER,
    ),
];

// GummyColors ordinal order in the release. A bucket carries the color even without saved data.
const SWEETISH_BUCKETS: &[&str] = &[
    "alexscaves:sweetish_fish_red_bucket",
    "alexscaves:sweetish_fish_green_bucket",
    "alexscaves:sweetish_fish_yellow_bucket",
    "alexscaves:sweetish_fish_blue_bucket",
    "alexscaves:sweetish_fish_pink_bucket",
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_fish_buckets()?.require_retained_main_hand()?;
    mobs::require_native_fish_buckets()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let items = items::require().map_err(missing)?;
    let defaults = items::require_defaults().map_err(missing)?;
    let buckets = mobs::require_fish_buckets().map_err(missing)?;
    let native = mobs::require_native_fish_buckets().map_err(missing)?;
    let colored = SWEETISH_BUCKETS.iter().map(|id| {
        (
            id.trim_start_matches("alexscaves:"),
            "Bucket of Sweetish Fish",
            "minecraft:tropical_fish_bucket",
        )
    });
    for (path, label, carrier) in VESSELS.iter().copied().chain(colored) {
        let id = format!("alexscaves:{path}");
        let rarity = if path == "submarine" {
            "uncommon"
        } else {
            "common"
        };
        let stack = fastnbt::to_bytes(&nbt!({
            "id": carrier,
            "count": 1i32,
            "components": {"minecraft:max_stack_size": 1i32, "minecraft:rarity": rarity},
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            registry,
            &Item {
                id: &id,
                display_name: label,
                carrier,
                model: &format!("alexscaves:item/{path}"),
            },
            &stack,
        )?;
        if let Some(mob) = path.strip_suffix("_bucket") {
            items.crafting_remainder(registry, &id, "minecraft:bucket")?;
            if mob == "radgill" {
                native.bind_native(registry, &id, RADGILL, "alexscaves:acid_bucket")?;
            } else if carrier == FISH_BUCKET_CARRIER {
                buckets.bind(registry, &id, &format!("alexscaves:{mob}"))?;
                if mob == "sea_pig" {
                    buckets.retain_main_hand(registry, &id, crate::sea_pig::DIGESTS)?;
                }
            }
        }
    }
    native.bind_variants(
        registry,
        SWEETISH_BUCKETS,
        SWEETISH,
        "alexscaves:purple_soda_bucket",
        SWEETISH_COLOR,
    )
}

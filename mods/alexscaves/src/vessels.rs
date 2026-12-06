use fastnbt::nbt;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    items::{self, Item},
    mobs,
};

const WATER_MOB_BUCKET: &str = "minecraft:cod_bucket";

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
        WATER_MOB_BUCKET,
    ),
    (
        "lanternfish_bucket",
        "Bucket of Lanternfish",
        WATER_MOB_BUCKET,
    ),
    (
        "tripodfish_bucket",
        "Bucket of Tripodfish",
        WATER_MOB_BUCKET,
    ),
    ("sea_pig_bucket", "Bucket of Sea Pig", WATER_MOB_BUCKET),
    (
        "trilocaris_bucket",
        "Bucket of Trilocaris",
        WATER_MOB_BUCKET,
    ),
    (
        "sweetish_fish_red_bucket",
        "Bucket of Sweetish Fish",
        "minecraft:tropical_fish_bucket",
    ),
    (
        "sweetish_fish_green_bucket",
        "Bucket of Sweetish Fish",
        "minecraft:tropical_fish_bucket",
    ),
    (
        "sweetish_fish_blue_bucket",
        "Bucket of Sweetish Fish",
        "minecraft:tropical_fish_bucket",
    ),
    (
        "sweetish_fish_yellow_bucket",
        "Bucket of Sweetish Fish",
        "minecraft:tropical_fish_bucket",
    ),
    (
        "sweetish_fish_pink_bucket",
        "Bucket of Sweetish Fish",
        "minecraft:tropical_fish_bucket",
    ),
];

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_fish_buckets()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let items = items::require().map_err(missing)?;
    let defaults = items::require_defaults().map_err(missing)?;
    let buckets = mobs::require_fish_buckets().map_err(missing)?;
    for &(path, label, carrier) in VESSELS {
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
            if carrier == WATER_MOB_BUCKET {
                buckets.bind(registry, &id, &format!("alexscaves:{mob}"))?;
            }
        }
    }
    Ok(())
}

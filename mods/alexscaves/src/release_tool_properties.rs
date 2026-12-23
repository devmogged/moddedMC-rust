// Generated from original registered item properties by scripts/port_factories.py --tools.

pub(crate) const MAGIC_CONCH: u16 = 5;
pub(crate) const ORTHOLANCE: u16 = 340;
pub(crate) const PRIMITIVE_CLUB: u16 = 120;
pub(crate) const SEA_STAFF: u16 = 850;
pub(crate) const SUGAR_STAFF: u16 = 100;

/// Items whose original registered factory opts its own settings into fire resistance.
pub(crate) const FIRE_RESISTANT: &[&str] = &[
    "alexscaves:extinction_spear",
    "alexscaves:ominous_catalyst",
    "alexscaves:tectonic_shard",
];

pub(crate) const CANDY_CANE_HOOK_ENCHANTABILITY: i32 = 1;
pub(crate) const DREADBOW_ENCHANTABILITY: i32 = 1;
pub(crate) const EXTINCTION_SPEAR_ENCHANTABILITY: i32 = 1;
pub(crate) const GALENA_GAUNTLET_ENCHANTABILITY: i32 = 1;
pub(crate) const MAGIC_CONCH_ENCHANTABILITY: i32 = 1;
pub(crate) const PRIMITIVE_CLUB_ENCHANTABILITY: i32 = 1;
pub(crate) const RAYGUN_ENCHANTABILITY: i32 = 1;
pub(crate) const RESISTOR_SHIELD_ENCHANTABILITY: i32 = 1;
pub(crate) const SEA_STAFF_ENCHANTABILITY: i32 = 1;
pub(crate) const SUGAR_STAFF_ENCHANTABILITY: i32 = 1;
pub(crate) const TOTEM_OF_POSSESSION_ENCHANTABILITY: i32 = 1;

pub(crate) const DARKNESS_PROFILE: moddedmc_api::items::ArmorDefaults = moddedmc_api::items::ArmorDefaults {
    defense: [4, 5, 1, 1],
    durability: Some([195, 225, 240, 165]),
    enchantability: 40,
    toughness: 0.5,
    knockback: 0.0,
};

pub(crate) const DIVING_SUIT_PROFILE: moddedmc_api::items::ArmorDefaults = moddedmc_api::items::ArmorDefaults {
    defense: [2, 6, 5, 2],
    durability: Some([260, 300, 320, 220]),
    enchantability: 25,
    toughness: 0.0,
    knockback: 0.0,
};

pub(crate) const GINGERBREAD_PROFILE: moddedmc_api::items::ArmorDefaults = moddedmc_api::items::ArmorDefaults {
    defense: [2, 4, 5, 2],
    durability: Some([130, 150, 160, 110]),
    enchantability: 25,
    toughness: 0.0,
    knockback: 0.0,
};

pub(crate) const HAZMAT_SUIT_PROFILE: moddedmc_api::items::ArmorDefaults = moddedmc_api::items::ArmorDefaults {
    defense: [2, 4, 5, 2],
    durability: Some([260, 300, 320, 220]),
    enchantability: 25,
    toughness: 0.5,
    knockback: 0.0,
};

pub(crate) const PRIMORDIAL_PROFILE: moddedmc_api::items::ArmorDefaults = moddedmc_api::items::ArmorDefaults {
    defense: [3, 4, 3, 2],
    durability: Some([260, 300, 320, 220]),
    enchantability: 25,
    toughness: 0.0,
    knockback: 0.0,
};

pub(crate) const RAINBOUNCE_PROFILE: moddedmc_api::items::ArmorDefaults = moddedmc_api::items::ArmorDefaults {
    defense: [2, 2, 1, 2],
    durability: Some([78, 90, 96, 66]),
    enchantability: 40,
    toughness: 0.0,
    knockback: 0.0,
};

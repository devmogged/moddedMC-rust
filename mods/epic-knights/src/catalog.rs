//! Registry identifiers and numeric gameplay facts verified against 10.18, 26.3.
#[derive(Clone, Copy)]
pub struct Tier {
    pub id: &'static str,
    pub density: f32,
    pub bonus: f32,
    pub uses: i32,
    pub enchant: i32,
    pub repair: &'static str,
    pub sword: &'static str,
}
pub const TIERS: &[Tier] = &[
    Tier {
        id: "wood",
        density: 0.0,
        bonus: 0.0,
        uses: 59,
        enchant: 15,
        repair: "#minecraft:planks",
        sword: "wooden_sword",
    },
    Tier {
        id: "stone",
        density: 1.0,
        bonus: 1.0,
        uses: 131,
        enchant: 5,
        repair: "#minecraft:stone_tool_materials",
        sword: "stone_sword",
    },
    Tier {
        id: "iron",
        density: 2.0,
        bonus: 2.0,
        uses: 250,
        enchant: 14,
        repair: "minecraft:iron_ingot",
        sword: "iron_sword",
    },
    Tier {
        id: "diamond",
        density: 3.0,
        bonus: 3.0,
        uses: 1561,
        enchant: 10,
        repair: "minecraft:diamond",
        sword: "diamond_sword",
    },
    Tier {
        id: "gold",
        density: 4.0,
        bonus: 0.0,
        uses: 32,
        enchant: 22,
        repair: "minecraft:gold_ingot",
        sword: "golden_sword",
    },
    Tier {
        id: "netherite",
        density: 5.0,
        bonus: 4.0,
        uses: 2031,
        enchant: 15,
        repair: "minecraft:netherite_ingot",
        sword: "netherite_sword",
    },
    Tier {
        id: "copper",
        density: 1.0,
        bonus: 0.0,
        uses: 150,
        enchant: 10,
        repair: "#c:ingots/copper",
        sword: "copper_sword",
    },
    Tier {
        id: "silver",
        density: 2.0,
        bonus: 1.0,
        uses: 230,
        enchant: 18,
        repair: "#c:ingots/gold",
        sword: "golden_sword",
    },
    Tier {
        id: "steel",
        density: 2.0,
        bonus: 2.5,
        uses: 400,
        enchant: 14,
        repair: "#c:ingots/steel",
        sword: "iron_sword",
    },
    Tier {
        id: "tin",
        density: 2.0,
        bonus: 0.0,
        uses: 130,
        enchant: 20,
        repair: "#c:ingots/copper",
        sword: "copper_sword",
    },
    Tier {
        id: "bronze",
        density: 2.0,
        bonus: 2.0,
        uses: 200,
        enchant: 15,
        repair: "#c:ingots/iron",
        sword: "iron_sword",
    },
];
#[derive(Clone, Copy)]
pub struct Weapon {
    pub id: &'static str,
    pub name: &'static str,
    pub base: f32,
    pub rate: f32,
    pub reach: f32,
    pub size: f32,
}
impl Weapon {
    pub fn damage(self, tier: Tier) -> f32 {
        self.base + 1.6 * tier.bonus / self.rate
    }
    pub fn speed(self, tier: Tier) -> f32 {
        self.rate - tier.density * self.size - 4.0
    }
    pub fn durability(self, tier: Tier) -> i32 {
        (tier.uses as f32 * (1.0 + self.size * 5.0)) as i32
    }
}
pub const WEAPONS: &[Weapon] = &[
    Weapon {
        id: "stylet",
        name: "Stiletto",
        base: 2.0,
        rate: 1.6,
        reach: 0.0,
        size: 0.0,
    },
    Weapon {
        id: "shortsword",
        name: "Short Sword",
        base: 2.5,
        rate: 1.7,
        reach: 0.0,
        size: 0.0,
    },
    Weapon {
        id: "katzbalger",
        name: "Katzbalger",
        base: 3.2,
        rate: 1.65,
        reach: 0.0,
        size: 0.0,
    },
    Weapon {
        id: "pike",
        name: "Pike",
        base: 3.0,
        rate: 1.17,
        reach: 3.0,
        size: 0.0,
    },
    Weapon {
        id: "ranseur",
        name: "Ranseur",
        base: 3.3,
        rate: 1.17,
        reach: 2.0,
        size: 0.0,
    },
    Weapon {
        id: "ahlspiess",
        name: "Ahlspiess",
        base: 2.8,
        rate: 1.28,
        reach: 1.0,
        size: 0.02,
    },
    Weapon {
        id: "chivalrylance",
        name: "Chivalry Lance",
        base: 2.5,
        rate: 0.84,
        reach: 2.0,
        size: 0.0,
    },
    Weapon {
        id: "bastardsword",
        name: "Bastard Sword",
        base: 4.25,
        rate: 1.4,
        reach: 0.0,
        size: 0.02,
    },
    Weapon {
        id: "estoc",
        name: "Estoc",
        base: 4.1,
        rate: 1.4,
        reach: 0.5,
        size: 0.02,
    },
    Weapon {
        id: "claymore",
        name: "Claymore",
        base: 5.3,
        rate: 1.22,
        reach: 0.0,
        size: 0.1,
    },
    Weapon {
        id: "zweihander",
        name: "Zweihander",
        base: 6.0,
        rate: 1.12,
        reach: 0.5,
        size: 0.05,
    },
    Weapon {
        id: "flamebladedsword",
        name: "Flame Bladed Sword",
        base: 6.0,
        rate: 1.12,
        reach: 0.5,
        size: 0.05,
    },
    Weapon {
        id: "lochaberaxe",
        name: "Lochaber Axe",
        base: 7.0,
        rate: 1.0,
        reach: 0.9,
        size: 0.05,
    },
    Weapon {
        id: "concavehalberd",
        name: "Concave Halberd",
        base: 7.3,
        rate: 0.9,
        reach: 1.0,
        size: 0.05,
    },
    Weapon {
        id: "heavymace",
        name: "Heavy Mace",
        base: 4.8,
        rate: 1.15,
        reach: 0.0,
        size: 0.05,
    },
    Weapon {
        id: "heavywarhammer",
        name: "Heavy War Hammer",
        base: 5.0,
        rate: 1.05,
        reach: 0.0,
        size: 0.05,
    },
    Weapon {
        id: "lucernhammer",
        name: "Lucerne Hammer",
        base: 4.4,
        rate: 1.1,
        reach: 0.7,
        size: 0.05,
    },
    Weapon {
        id: "morgenstern",
        name: "Morningstar",
        base: 4.7,
        rate: 1.25,
        reach: 0.0,
        size: 0.05,
    },
    Weapon {
        id: "chainmorgenstern",
        name: "Flail",
        base: 6.2,
        rate: 1.0,
        reach: 0.0,
        size: 0.06,
    },
    Weapon {
        id: "guisarme",
        name: "Guisarme",
        base: 3.15,
        rate: 1.12,
        reach: 1.9,
        size: 0.0,
    },
];
pub const SPECIAL_WEAPONS: &[(Weapon, usize)] = &[
    (
        Weapon {
            id: "blacksmith_hammer",
            name: "Blacksmith Hammer",
            base: 5.0,
            rate: 1.0,
            reach: 0.0,
            size: 0.05,
        },
        8,
    ),
    (
        Weapon {
            id: "barbedclub",
            name: "Barbed Club",
            base: 5.2,
            rate: 1.0,
            reach: 0.0,
            size: 0.0,
        },
        2,
    ),
    (
        Weapon {
            id: "pitchfork",
            name: "Pitchfork",
            base: 2.8,
            rate: 1.1,
            reach: 2.0,
            size: 0.05,
        },
        2,
    ),
    (
        Weapon {
            id: "noble_sword",
            name: "Noble Sword",
            base: 4.25,
            rate: 1.51,
            reach: 0.0,
            size: 0.02,
        },
        2,
    ),
    (
        Weapon {
            id: "rusted_bastardsword",
            name: "Rusted Bastard Sword",
            base: 2.0,
            rate: 1.51,
            reach: 0.0,
            size: 0.02,
        },
        2,
    ),
    (
        Weapon {
            id: "rusted_heavymace",
            name: "Rusted Heavy Mace",
            base: 2.0,
            rate: 1.51,
            reach: 0.0,
            size: 0.02,
        },
        2,
    ),
    (
        Weapon {
            id: "club",
            name: "Club",
            base: 7.0,
            rate: 0.8,
            reach: 0.0,
            size: 0.0,
        },
        0,
    ),
    (
        Weapon {
            id: "messer_sword",
            name: "Messer Sword",
            base: 3.4,
            rate: 1.5,
            reach: 0.0,
            size: 0.02,
        },
        2,
    ),
];
#[derive(Clone, Copy)]
pub struct Shield {
    pub id: &'static str,
    pub name: &'static str,
    pub base: i32,
    pub factor: f32,
    pub base_weight: f32,
    pub base_block_damage: f32,
}
impl Shield {
    pub fn durability(self, tier: Tier) -> i32 {
        (self.base as f32 + self.factor * tier.uses as f32) as i32
    }

    pub fn weight(self, tier: Tier) -> f32 {
        self.base_weight + tier.bonus
    }

    pub fn max_block_damage(self, tier: Tier) -> f32 {
        self.base_block_damage + tier.bonus
    }
}
pub const SHIELDS: &[Shield] = &[
    Shield {
        id: "heatershield",
        name: "Heater Shield",
        base: 350,
        factor: 0.8,
        base_weight: 4.0,
        base_block_damage: 10.0,
    },
    Shield {
        id: "target",
        name: "Target",
        base: 350,
        factor: 0.8,
        base_weight: 1.0,
        base_block_damage: 6.0,
    },
    Shield {
        id: "buckler",
        name: "Buckler",
        base: 350,
        factor: 0.8,
        base_weight: 1.0,
        base_block_damage: 6.0,
    },
    Shield {
        id: "rondache",
        name: "Rondache",
        base: 420,
        factor: 1.2,
        base_weight: 6.0,
        base_block_damage: 13.0,
    },
    Shield {
        id: "tartsche",
        name: "Tartsche",
        base: 350,
        factor: 0.8,
        base_weight: 4.0,
        base_block_damage: 10.0,
    },
    Shield {
        id: "ellipticalshield",
        name: "Elliptical Shield",
        base: 370,
        factor: 0.8,
        base_weight: 5.0,
        base_block_damage: 10.0,
    },
    Shield {
        id: "roundshield",
        name: "Round Shield",
        base: 350,
        factor: 0.8,
        base_weight: 3.0,
        base_block_damage: 7.0,
    },
    Shield {
        id: "pavese",
        name: "Pavise",
        base: 450,
        factor: 0.7,
        base_weight: 10.0,
        base_block_damage: 17.0,
    },
    Shield {
        id: "kiteshield",
        name: "Kite Shield",
        base: 370,
        factor: 0.8,
        base_weight: 5.0,
        base_block_damage: 10.0,
    },
];
pub const CORRUPTED: Shield = Shield {
    id: "corruptedroundshield",
    name: "Corrupted Round Shield",
    base: 100,
    factor: 0.8,
    base_weight: 2.0,
    base_block_damage: 4.0,
};
pub struct Armor {
    pub id: &'static str,
    pub slot: &'static str,
    pub carrier: &'static str,
    pub durability: i32,
    pub defense: f32,
    pub toughness: f32,
    pub knockback: f32,
    pub enchant: i32,
    pub repair: &'static str,
}
pub const MATERIALS: &[(&str, &str)] = &[
    ("steel_ingot", "iron_ingot"),
    ("steel_nugget", "iron_nugget"),
    ("steel_ring", "iron_nugget"),
    ("steel_chainmail", "iron_ingot"),
    ("steel_plate", "iron_ingot"),
    ("leather_strip", "leather"),
    ("hilt", "stick"),
    ("pole", "stick"),
    ("steel_chain", "iron_ingot"),
    ("woolen_fabric", "string"),
    ("small_steel_plate", "iron_nugget"),
    ("lamellar_rows", "iron_ingot"),
    ("darkening_template", "netherite_upgrade_smithing_template"),
    ("gilding_template", "netherite_upgrade_smithing_template"),
    ("chainmail_horse_armor", "iron_horse_armor"),
    ("barding", "diamond_horse_armor"),
];
include!("armor_catalog.rs");

// Standalone armor decorations have a stack limit of one. Attachment and
// rendering require the decoration recipe and client support.
pub const DECORATIONS: &[&str] = &[
    "torse_and_mantle_decoration",
    "gazelle_horns_decoration",
    "duck_decoration",
    "spike_decoration",
    "horse_decoration",
    "unicorn_decoration",
    "bullhorns_decoration",
    "dragon_decoration",
    "torse_decoration",
    "two_plumes_decoration",
    "antlers_decoration",
    "big_plume_decoration",
    "plume_left_decoration",
    "plume_middle_decoration",
    "plume_right_decoration",
    "bear_decoration",
    "lily_decoration",
    "lion_decoration",
    "demon_horns_decoration",
    "feathers_decoration",
    "viking_horns_decoration",
    "griffin_decoration",
    "hood_decoration",
    "ecranche_decoration",
    "rondel_decoration",
    "cat_ears_decoration",
];

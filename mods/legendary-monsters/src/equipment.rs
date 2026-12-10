//! Vanilla-class Enderitium equipment from ModItems and ModToolTiers 2.2.4.
//! These five tools use vanilla item classes in the exact release JAR.
//! The host preserves their carrier block-transformer components.
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::{ContentEvent, World},
    entities::{ENTITY_BLOCKING, ENTITY_LIVING, Entity},
    equipment::Equipment,
    items::{Item, ItemDefaults},
    player_actions::{self, ACTION_PRESSED, PlayerActions},
};
use std::{collections::HashMap, sync::OnceLock};

const DURABILITY: i32 = 2450;
const ENCHANTABILITY: i32 = 15;
const MINING_SPEED: f32 = 9.0;
const TIER_DAMAGE: f64 = 3.5;
// Item IDs are not allocated until registration is committed. Resolve the
// single repair ingredient through a datapack tag once the registry is live.
const INGOT: &str = "#legendary_monsters:enderitium_repair";
const VOID_REPAIR: &str = "#legendary_monsters:void_sword_repair";
const ATMOSPHERIC_BOOTS: &str = "legendary_monsters:atmospheric_boots";
const BLASTPROOF_HELMET: &str = "legendary_monsters:blastproof_helmet";
const SHULKER_HELMET: &str = "legendary_monsters:shulker_helmet";
const MOSSY_CHESTPLATE: &str = "legendary_monsters:mossy_chestplate";
const WITHERED_RIBCAGE: &str = "legendary_monsters:withered_ribcage";
const FROSTBITTEN_SHIELD: &str = "legendary_monsters:frostbitten_shield";
const SHULKER_SHIELD: &str = "legendary_monsters:shulker_shield";
const SPIKY_SHIELD: &str = "legendary_monsters:spiky_shield";
const FIERY_BOOTS: &str = "legendary_monsters:fiery_boots";
const BOOTS_ACTION: &str = "legendary_monsters:fiery_boots_ability";
const MOSSY_ACTION: &str = "legendary_monsters:mossy_chestplate_ability";
const TRAIL_TICKS: u64 = 300;
const TRAIL_CADENCE: i32 = 5;
static EQUIPMENT: OnceLock<Equipment> = OnceLock::new();
static ACTIONS: OnceLock<PlayerActions> = OnceLock::new();
static BOOT_TRAILS: crate::arena::Runtime<u64> = crate::arena::Runtime::new();

pub(crate) fn start() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    let equipment = moddedmc_api::equipment::require()?;
    equipment.require_blocking_use_duration()?;
    equipment.require_blocking_hurt()?;
    let _ = EQUIPMENT.set(equipment);
    let _ = ACTIONS.set(player_actions::require()?);
    Ok(())
}

fn shield_hurt(
    world: World<'_>,
    item: &str,
    defender: Entity<'_>,
    attacker: Option<Entity<'_>>,
    direct: bool,
    _: &str,
    _: f32,
) -> i32 {
    let Some(attacker) = attacker.filter(|entity| {
        entity
            .view()
            .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
    }) else {
        return 0;
    };
    match item {
        FROSTBITTEN_SHIELD => {
            attacker.add_effect(crate::frostbitten_golem::FREEZE, 60, 0, false, true);
        }
        SHULKER_SHIELD
            if defender
                .combat_random_float()
                .is_some_and(|roll| f64::from(roll) < 0.6) =>
        {
            attacker.add_effect("minecraft:levitation", 40, 1, false, false);
        }
        SPIKY_SHIELD if direct => {
            // Java evaluates nextInt() * 100 with signed 32-bit wrapping.
            let retaliates = world
                .random_int(65_536)
                .zip(world.random_int(65_536))
                .is_some_and(|(high, low)| ((high << 16) | low).wrapping_mul(100) > 50);
            if retaliates && let Some(damage) = attacker.attribute_value("minecraft:attack_damage")
            {
                attacker.hurt_by(
                    defender.id(),
                    "minecraft:thorns",
                    damage as f32 * 0.25 + 5.0,
                );
            }
        }
        _ => {}
    }
    0
}

fn protective_damage(item: &str, armor: [&str; 4], damage_type: &str, amount: f32) -> f32 {
    match (item, damage_type) {
        (ATMOSPHERIC_BOOTS, "minecraft:fall") if armor[3] == item => amount * 0.5,
        (BLASTPROOF_HELMET, "minecraft:explosion" | "minecraft:player_explosion")
            if armor[0] == item =>
        {
            amount * 0.65
        }
        _ => amount,
    }
}

fn worn_hurt(
    world: World<'_>,
    item: &str,
    player: Entity<'_>,
    armor: [&str; 4],
    damage_type: &str,
    amount: f32,
    _: f32,
) -> f32 {
    // ShulkerHelmetItem also clears levitation in its pre-damage event.
    if item == SHULKER_HELMET && armor[0] == item {
        player.remove_effect("minecraft:levitation");
    }
    if item == WITHERED_RIBCAGE
        && armor[1] == item
        && player.flags() & ENTITY_BLOCKING == 0
        && let Some((attacker, _)) = super::MOB_AI.get().and_then(|ai| ai.damage_source())
        && let Some(entities) = super::ENTITIES.get()
        && world.random_double().is_some_and(|roll| roll < 0.4)
    {
        entities.with_entity(world, attacker, |attacker| {
            attacker.add_effect("minecraft:wither", 40, 2, false, true);
        });
    }
    protective_damage(item, armor, damage_type, amount)
}

/// The released armor handlers inspect the worn slots, not carried stacks.
/// MossyChestplateItem and WitheredRibcageItem extend ArmorItem directly:
/// their instanceof ModArmorItem tests are false for these registered
/// items, so the night-vision branches are unreachable. ChorusHelmetItem
/// has no registered tick/damage handler; do not invent infection removal.
fn passive_effects(head: Option<&str>, chest: Option<&str>) -> [Option<&'static str>; 2] {
    [
        (head == Some(SHULKER_HELMET)).then_some("minecraft:levitation"),
        match chest {
            Some(MOSSY_CHESTPLATE) => Some("minecraft:poison"),
            Some(WITHERED_RIBCAGE) => Some("minecraft:wither"),
            _ => None,
        },
    ]
}

pub(crate) fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let (Some(entities), Some(effects)) = (super::ENTITIES.get(), super::EFFECTS.get()) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if !player.age().is_some_and(|age| age % TRAIL_CADENCE == 0) {
                return;
            }
            let head = player.player_inventory_item(39);
            let chest = player.player_inventory_item(38);
            let feet = player.player_inventory_item(36);
            if feet.as_deref() == Some(FIERY_BOOTS)
                && BOOT_TRAILS.with(player, |until| moddedmc_api::tick_count() < *until)
                    == Some(true)
            {
                super::terrain_attacks::boot_column(world, player);
            }
            for effect in passive_effects(head.as_deref(), chest.as_deref())
                .into_iter()
                .flatten()
            {
                if effects.has_effect(player, effect) == Some(true) {
                    player.remove_effect(effect);
                }
            }
            // AnnihilatorArmorItem.inventoryTick: weakness takes priority
            // over slowness when both are present.
            if feet.as_deref() != Some("legendary_monsters:annihilator_boots") {
                return;
            }
            if effects.has_effect(player, "minecraft:weakness") == Some(true) {
                player.remove_effect("minecraft:weakness");
            } else if effects.has_effect(player, "minecraft:slowness") == Some(true) {
                player.remove_effect("minecraft:slowness");
            }
        });
    }
}

fn gear_action(world: World<'_>, player: Entity<'_>, action: &str, _: u8) {
    if matches!(
        action,
        super::skeloraptor::ROAR_ACTION | super::skeloraptor::ATTACK_ACTION
    ) {
        super::skeloraptor::rider_action(world, player, action);
        return;
    }
    if action == MOSSY_ACTION {
        if player.player_inventory_item(38).as_deref() == Some(MOSSY_CHESTPLATE)
            && player.player_item_ready(MOSSY_CHESTPLATE, 240)
        {
            super::terrain_attacks::mossy_spawner(world, player);
        }
        return;
    }
    if action == BOOTS_ACTION
        && player.player_inventory_item(36).as_deref() == Some(FIERY_BOOTS)
        && player.player_item_ready(FIERY_BOOTS, 500)
    {
        BOOT_TRAILS.with(player, |until| {
            *until = moddedmc_api::tick_count().saturating_add(TRAIL_TICKS);
        });
        super::terrain_attacks::boot_column(world, player);
    }
}

pub(crate) fn compound(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn string(s: &str) -> Value {
    Value::String(s.to_owned())
}
fn modifier(attribute: &str, amount: f64) -> Value {
    modifier_with_id(attribute, attribute, amount)
}
fn modifier_with_id(attribute: &str, id: &str, amount: f64) -> Value {
    compound([
        ("type", string(&format!("minecraft:{attribute}"))),
        ("id", string(&format!("minecraft:base_{id}"))),
        ("amount", Value::Double(amount)),
        ("operation", string("add_value")),
        ("slot", string("mainhand")),
    ])
}

#[derive(Debug, PartialEq)]
struct WeaponMultipliers {
    damage_multiplier: f64,
    speed_multiplier: f64,
}

impl Default for WeaponMultipliers {
    fn default() -> Self {
        Self {
            damage_multiplier: 1.0,
            speed_multiplier: 1.0,
        }
    }
}

impl WeaponMultipliers {
    fn parse(input: &str) -> Option<Self> {
        let mut config = Self::default();
        let mut seen = [false; 2];
        for line in input.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=')?;
            let (index, slot) = match key.trim() {
                "damage_multiplier" => (0, &mut config.damage_multiplier),
                "speed_multiplier" => (1, &mut config.speed_multiplier),
                _ => return None,
            };
            let value: f64 = value.trim().parse().ok()?;
            if seen[index] || !(0.0..=1000.0).contains(&value) {
                return None;
            }
            seen[index] = true;
            *slot = value;
        }
        Some(config)
    }

    fn load(file: &str) -> Result<Self, RegistrationError> {
        match std::fs::read_to_string(moddedmc_api::data_dir().join(file)) {
            Ok(value) => Self::parse(&value).ok_or(RegistrationError::InvalidDefinition),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(RegistrationError::InvalidDefinition),
        }
    }
}

fn knight_sword_components(config: &WeaponMultipliers) -> Value {
    // The released override adds BOTH modifiers to ATTACK_DAMAGE, with
    // separate vanilla modifier IDs. Do not silently fix the source typo.
    compound([
        ("minecraft:max_damage", Value::Int(250)),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                modifier("attack_damage", 5.0 * config.damage_multiplier),
                modifier_with_id(
                    "attack_damage",
                    "attack_speed",
                    -2.3 * config.speed_multiplier,
                ),
            ]),
        ),
    ])
}

fn somber_key_components(config: &WeaponMultipliers) -> Value {
    // Released bytecode uses GOLDEN_HALBERD, not the vanilla GOLD tier in
    // the older public source. Both mainhand modifiers target attack damage.
    let Value::Compound(mut components) = tool_components("sword", 0.0, 0.0) else {
        unreachable!("sword component builder always produces a compound");
    };
    components.insert("minecraft:max_damage".into(), Value::Int(350));
    components.insert("minecraft:rarity".into(), string("epic"));
    components.insert(
        "minecraft:repairable".into(),
        compound([("items", string("minecraft:gold_block"))]),
    );
    components.insert(
        "minecraft:attribute_modifiers".into(),
        Value::List(vec![
            modifier("attack_damage", 6.5 * config.damage_multiplier),
            modifier_with_id(
                "attack_damage",
                "attack_speed",
                -2.5 * config.speed_multiplier,
            ),
        ]),
    );
    Value::Compound(components)
}

fn anchor_handle_components(config: &WeaponMultipliers) -> Value {
    // The released SwordItem uses the iron tier and two mainhand attack
    // damage modifiers. Preserve the carrier's iron sword tool defaults.
    compound([(
        "minecraft:attribute_modifiers",
        Value::List(vec![
            modifier("attack_damage", 5.0 * config.damage_multiplier),
            modifier_with_id(
                "attack_damage",
                "attack_speed",
                -3.0 * config.speed_multiplier,
            ),
        ]),
    )])
}
fn tool_components(kind: &str, damage: f64, speed: f64) -> Value {
    let rules = if kind == "sword" {
        vec![
            compound([
                ("blocks", string("minecraft:cobweb")),
                ("speed", Value::Float(15.0)),
                ("correct_for_drops", Value::Byte(1)),
            ]),
            compound([
                ("blocks", string("#minecraft:sword_efficient")),
                ("speed", Value::Float(1.5)),
            ]),
        ]
    } else {
        // The source tier's needs_dinosaur_bone_tool tag is absent in the release.
        // Its incorrect-block set is therefore empty.
        vec![compound([
            ("blocks", string(&format!("#minecraft:mineable/{kind}"))),
            ("speed", Value::Float(MINING_SPEED)),
            ("correct_for_drops", Value::Byte(1)),
        ])]
    };
    compound([
        ("minecraft:max_damage", Value::Int(DURABILITY)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(ENCHANTABILITY))]),
        ),
        ("minecraft:repairable", compound([("items", string(INGOT))])),
        (
            "minecraft:tool",
            compound([
                ("rules", Value::List(rules)),
                (
                    "damage_per_block",
                    Value::Int(if kind == "sword" { 2 } else { 1 }),
                ),
                (
                    "can_destroy_blocks_in_creative",
                    Value::Byte(i8::from(kind != "sword")),
                ),
            ]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                modifier("attack_damage", TIER_DAMAGE + damage),
                modifier("attack_speed", speed),
            ]),
        ),
    ])
}

fn annihilator_armor_components(slot: &str, defense: f64) -> Value {
    // The release's setDamage override always writes zero.
    let attributes = [
        ("armor", defense),
        ("armor_toughness", 4.0),
        ("knockback_resistance", 0.2),
    ]
    .into_iter()
    .map(|(attribute, amount)| {
        compound([
            ("type", string(&format!("minecraft:{attribute}"))),
            (
                "id",
                string(&format!(
                    "legendary_monsters:annihilator/{slot}/{attribute}"
                )),
            ),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string(slot)),
        ])
    })
    .collect();
    compound([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:rarity", string("epic")),
        ("minecraft:unbreakable", compound([])),
        ("minecraft:damage_resistant", fire_resistance()),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(35))]),
        ),
        ("minecraft:repairable", compound([("items", string(INGOT))])),
        ("minecraft:attribute_modifiers", Value::List(attributes)),
        (
            "minecraft:equippable",
            compound([
                ("slot", string(slot)),
                (
                    "equip_sound",
                    string("minecraft:item.armor.equip_netherite"),
                ),
                // shortcut: original custom wearable geometry needs client asset support.
                ("asset_id", string("minecraft:netherite")),
            ]),
        ),
    ])
}

/// These constructors do not set a durability component in the released
/// ModItems. Use a non-damageable carrier rather than inheriting vanilla
/// armor wear. The 26.3 equippable component supplies the actual armor slot.
fn protective_armor_components(atmospheric: bool) -> Value {
    ordinary_armor_components(if atmospheric {
        ArmorKind::Atmospheric
    } else {
        ArmorKind::Blastproof
    })
}

#[derive(Clone, Copy)]
enum ArmorKind {
    Atmospheric,
    Blastproof,
    Shulker,
    Chorus,
    Mossy,
    Withered,
    Fiery,
}

fn ordinary_armor_components(kind: ArmorKind) -> Value {
    let (path, slot, defense, toughness, knockback, repair, sound, asset) = match kind {
        ArmorKind::Atmospheric => (
            "atmospheric_boots",
            "feet",
            4.0,
            4.0,
            0.0,
            "#legendary_monsters:cloud_rod_repair",
            "minecraft:item.armor.equip_leather",
            "minecraft:leather",
        ),
        ArmorKind::Blastproof => (
            "blastproof_helmet",
            "head",
            3.0,
            2.0,
            f64::from(0.1_f32),
            "minecraft:iron_ingot",
            "minecraft:item.armor.equip_diamond",
            "minecraft:diamond",
        ),
        ArmorKind::Shulker => (
            "shulker_helmet",
            "head",
            3.0,
            2.0,
            0.0,
            "minecraft:shulker_shell",
            "minecraft:item.armor.equip_leather",
            "minecraft:leather",
        ),
        ArmorKind::Chorus => (
            "chorus_mask",
            "head",
            3.0,
            1.0,
            0.0,
            "minecraft:chorus_fruit",
            "minecraft:item.armor.equip_leather",
            "minecraft:leather",
        ),
        ArmorKind::Mossy => (
            "mossy_chestplate",
            "chest",
            8.0,
            2.0,
            0.5,
            "minecraft:iron_ingot",
            "minecraft:entity.iron_golem.repair",
            "minecraft:iron",
        ),
        ArmorKind::Fiery => (
            "fiery_boots",
            "feet",
            4.0,
            2.0,
            0.0,
            "#legendary_monsters:fiery_boots_repair",
            "minecraft:item.armor.equip_leather",
            "minecraft:leather",
        ),
        ArmorKind::Withered => (
            "withered_ribcage",
            "chest",
            7.0,
            2.0,
            f64::from(0.1_f32),
            "minecraft:bone_block",
            "minecraft:block.bone_block.break",
            "minecraft:iron",
        ),
    };
    let attributes = [
        ("armor", defense),
        ("armor_toughness", toughness),
        ("knockback_resistance", knockback),
    ]
    .into_iter()
    .map(|(attribute, amount)| {
        compound([
            ("type", string(&format!("minecraft:{attribute}"))),
            (
                "id",
                string(&format!("legendary_monsters:{path}/{attribute}")),
            ),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string(slot)),
        ])
    })
    .collect();
    let mut components = HashMap::from([
        ("minecraft:max_stack_size".to_owned(), Value::Int(1)),
        ("minecraft:rarity".to_owned(), string("epic")),
        (
            "minecraft:enchantable".to_owned(),
            compound([("value", Value::Int(25))]),
        ),
        (
            "minecraft:repairable".to_owned(),
            compound([("items", string(repair))]),
        ),
        (
            "minecraft:attribute_modifiers".to_owned(),
            Value::List(attributes),
        ),
        (
            "minecraft:equippable".to_owned(),
            compound([
                ("slot", string(slot)),
                ("equip_sound", string(sound)),
                ("asset_id", string(asset)),
            ]),
        ),
    ]);
    if matches!(
        kind,
        ArmorKind::Atmospheric | ArmorKind::Withered | ArmorKind::Fiery
    ) {
        components.insert("minecraft:damage_resistant".into(), fire_resistance());
    }
    if matches!(kind, ArmorKind::Atmospheric) {
        components.insert("minecraft:unbreakable".into(), compound([]));
    }
    Value::Compound(components)
}

/// VoidSwordItem itself only extends SwordItem. Its source VOID tier has
/// durability 1100, +2 base tier damage, enchantability 25 and repairs with
/// Dinosaur Bone. The original `needs_dinosaur_bone_tool` block tag is absent,
/// so there is no effective incorrect-block restriction to stage here.
pub(crate) fn void_sword_components() -> Value {
    let Value::Compound(mut components) = tool_components("sword", 3.0, -2.4) else {
        unreachable!("sword component builder always produces a compound");
    };
    components.insert("minecraft:rarity".into(), string("epic"));
    components.insert("minecraft:max_damage".into(), Value::Int(1100));
    components.insert(
        "minecraft:enchantable".into(),
        compound([("value", Value::Int(25))]),
    );
    components.insert(
        "minecraft:repairable".into(),
        compound([("items", string(VOID_REPAIR))]),
    );
    components.insert(
        "minecraft:attribute_modifiers".into(),
        Value::List(vec![
            modifier("attack_damage", 5.0),
            modifier("attack_speed", -2.4),
        ]),
    );
    Value::Compound(components)
}

pub(crate) fn register_item(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
    path: &str,
    name: &str,
    carrier: &str,
    components: Value,
) -> Result<(), RegistrationError> {
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", string(carrier)),
        ("components", components),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: &format!("legendary_monsters:{path}"),
            display_name: name,
            carrier,
            model: &format!("legendary_monsters:item/{path}"),
        },
        &bytes,
    )
}

pub(crate) fn fire_resistance() -> Value {
    compound([("types", string("#minecraft:is_fire"))])
}

fn item_properties(
    durability: i32,
    rarity: &str,
    fireproof: bool,
    repair: &str,
) -> HashMap<String, Value> {
    let mut components = HashMap::new();
    if durability > 0 {
        components.insert("minecraft:max_stack_size".into(), Value::Int(1));
        components.insert("minecraft:max_damage".into(), Value::Int(durability));
    }
    if rarity != "common" {
        components.insert("minecraft:rarity".into(), string(rarity));
    }
    if fireproof {
        components.insert("minecraft:damage_resistant".into(), fire_resistance());
    }
    if !repair.is_empty() {
        components.insert(
            "minecraft:repairable".into(),
            compound([("items", string(repair))]),
        );
    }
    components
}

fn register_encounter_equipment(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    // Active attacks and encounter summons are implemented alongside their entities.
    for (id, name, carrier, durability, rarity, fireproof, repair) in [
        (
            "atom_splitter",
            "Atom Splitter",
            "minecraft:paper",
            4,
            "epic",
            false,
            "",
        ),
        (
            "buckler_of_annihilation",
            "Buckler of Annihilation",
            "minecraft:shield",
            800,
            "epic",
            false,
            "",
        ),
        (
            "dinosaur_bone_shield",
            "Dinosaur Bone Shield",
            "minecraft:shield",
            2750,
            "epic",
            true,
            "#legendary_monsters:dinosaur_bone_shield_repair",
        ),
        (
            "frostbitten_shield",
            "Frostbitten Shield",
            "minecraft:shield",
            350,
            "epic",
            false,
            "#legendary_monsters:frostbitten_shield_repair",
        ),
        (
            "shulker_shield",
            "Shulker Shield",
            "minecraft:shield",
            450,
            "epic",
            false,
            "#legendary_monsters:shulker_shield_repair",
        ),
        (
            "spiky_shield",
            "Spiky Shield",
            "minecraft:shield",
            350,
            "epic",
            false,
            "#legendary_monsters:spiky_shield_repair",
        ),
        (
            "chorus_cannon",
            "Chorus Cannon",
            "minecraft:paper",
            300,
            "common",
            false,
            "#legendary_monsters:chorus_cannon_repair",
        ),
        (
            "sand_cannon",
            "Sand Cannon",
            "minecraft:bow",
            300,
            "common",
            false,
            "minecraft:chiseled_sandstone",
        ),
        (
            "guard_summoner",
            "Guard Summoner",
            "minecraft:paper",
            0,
            "common",
            false,
            "",
        ),
        (
            "knight_summoner",
            "Knight Summoner",
            "minecraft:paper",
            0,
            "common",
            false,
            "",
        ),
        (
            "totem_of_moss",
            "Totem of Moss",
            "minecraft:paper",
            0,
            "common",
            false,
            "",
        ),
        (
            "void_entity_warper",
            "Void Entity Warper",
            "minecraft:paper",
            0,
            "epic",
            false,
            "",
        ),
    ] {
        let mut components = item_properties(durability, rarity, fireproof, repair);
        if id == "sand_cannon" {
            components.insert(
                "minecraft:use_cooldown".into(),
                crate::sand_cannon::cooldown_component(),
            );
        }
        register_item(
            defaults,
            registry,
            id,
            name,
            carrier,
            Value::Compound(components),
        )?;
    }

    const BONE_REPAIR: &str = "#legendary_monsters:dinosaur_bone_repair";
    // Source getDefaultAttributeModifiers uses ATTACK_DAMAGE for both IDs.
    for (id, name, carrier, durability, rarity, fireproof, repair, enchantable, attributes) in [
        (
            "axe_of_lightning",
            "Axe of Lightning",
            "minecraft:diamond_axe",
            3000,
            "epic",
            true,
            BONE_REPAIR,
            25,
            Some((12.0, -2.8, 0.0)),
        ),
        (
            "dinosaur_bone_club",
            "Dinosaur Bone Club",
            "minecraft:diamond_sword",
            1650,
            "epic",
            false,
            BONE_REPAIR,
            25,
            Some((8.0, -3.0, 0.0)),
        ),
        (
            "fiery_jaw",
            "Fiery Jaw",
            "minecraft:diamond_axe",
            750,
            "epic",
            false,
            "minecraft:diamond",
            10,
            Some((5.0, -3.0, 0.0)),
        ),
        (
            "golden_halbert",
            "Golden Halberd",
            "minecraft:golden_axe",
            250,
            "rare",
            false,
            "minecraft:gold_ingot",
            22,
            Some((5.5, -3.1, 0.0)),
        ),
        (
            "monstrous_anchor",
            "Monstrous Anchor",
            "minecraft:diamond_sword",
            1100,
            "epic",
            false,
            "minecraft:diamond",
            10,
            Some((13.0, -3.35, 0.75)),
        ),
        (
            "mossy_hammer",
            "Mossy Hammer",
            "minecraft:diamond_pickaxe",
            900,
            "epic",
            false,
            "minecraft:iron_ingot",
            15,
            Some((8.0, -3.2, 0.0)),
        ),
        (
            "resurrected_javelin",
            "Resurrected Javelin",
            "minecraft:paper",
            1250,
            "common",
            false,
            "",
            1,
            Some((9.0, -2.7, 1.35)),
        ),
        (
            "sharp_battle_axe",
            "Sharp Battle Axe",
            "minecraft:diamond_axe",
            2450,
            "common",
            false,
            INGOT,
            15,
            None,
        ),
        (
            "shattered_greatsword",
            "Shattered Greatsword",
            "minecraft:diamond_sword",
            1500,
            "epic",
            false,
            "minecraft:iron_ingot",
            15,
            Some((11.0, -3.0, 1.0)),
        ),
        (
            "soul_great_sword",
            "Soul Great Sword",
            "minecraft:netherite_sword",
            2350,
            "epic",
            true,
            "minecraft:netherite_ingot",
            15,
            Some((12.0, -2.8, 1.0)),
        ),
        (
            "the_great_frost",
            "The Great Frost",
            "minecraft:diamond_sword",
            750,
            "epic",
            false,
            "minecraft:diamond",
            15,
            Some((6.0, -2.6, 0.0)),
        ),
        (
            "the_tesseract",
            "The Tesseract",
            "minecraft:diamond_sword",
            2100,
            "epic",
            true,
            BONE_REPAIR,
            15,
            Some((14.0, -2.8, 1.0)),
        ),
        (
            "wand_of_clouds",
            "Wand of Clouds",
            "minecraft:paper",
            2000,
            "epic",
            false,
            "minecraft:iron_ingot",
            10,
            Some((10.0, -2.7, 0.0)),
        ),
        (
            "withered_scythe",
            "Withered Scythe",
            "minecraft:paper",
            700,
            "epic",
            true,
            "",
            1,
            Some((9.0, -2.8, 0.0)),
        ),
    ] {
        let mut components = item_properties(durability, rarity, fireproof, repair);
        let mut modifiers = Vec::new();
        if let Some((damage, speed, reach)) = attributes {
            modifiers.push(modifier("attack_damage", damage));
            modifiers.push(modifier_with_id("attack_damage", "attack_speed", speed));
            if reach != 0.0 {
                modifiers.push(compound([
                    ("type", string("minecraft:entity_interaction_range")),
                    ("id", string("minecraft:reach")),
                    ("amount", Value::Double(reach)),
                    ("operation", string("add_value")),
                    ("slot", string("mainhand")),
                ]));
            }
        }
        components.insert(
            "minecraft:attribute_modifiers".into(),
            Value::List(modifiers),
        );
        if enchantable > 0 {
            components.insert(
                "minecraft:enchantable".into(),
                compound([("value", Value::Int(enchantable))]),
            );
        }
        if let Some((kind, mining_speed)) = match id {
            "axe_of_lightning" => Some(("axe", 10.0)),
            "mossy_hammer" => Some(("pickaxe", 9.0)),
            "sharp_battle_axe" => Some(("axe", 9.0)),
            _ => None,
        } {
            components.insert(
                "minecraft:tool".into(),
                compound([
                    ("damage_per_block", Value::Int(1)),
                    (
                        "rules",
                        Value::List(vec![compound([
                            ("blocks", string(&format!("#minecraft:mineable/{kind}"))),
                            ("speed", Value::Float(mining_speed)),
                            ("correct_for_drops", Value::Byte(1)),
                        ])]),
                    ),
                ]),
            );
        }
        register_item(
            defaults,
            registry,
            id,
            name,
            carrier,
            Value::Compound(components),
        )?;
    }

    register_item(
        defaults,
        registry,
        "fiery_boots",
        "Fiery Boots",
        "minecraft:paper",
        ordinary_armor_components(ArmorKind::Fiery),
    )
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_encounter_equipment(defaults, registry)?;
    let equipment = EQUIPMENT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for shield in [FROSTBITTEN_SHIELD, SHULKER_SHIELD, SPIKY_SHIELD] {
        equipment.blocking_use_duration(registry, shield, 72_000)?;
        equipment.on_blocking_hurt(registry, shield, shield_hurt)?;
    }
    let actions = ACTIONS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, translation, key) in [
        (
            BOOTS_ACTION,
            "key.legendary_monsters.fiery_boots_ability",
            "key.keyboard.x",
        ),
        (
            MOSSY_ACTION,
            "key.legendary_monsters.mossy_chestplate_ability",
            "key.keyboard.r",
        ),
        (
            super::skeloraptor::ROAR_ACTION,
            "key.legendary_monsters.roar_ability",
            "key.keyboard.r",
        ),
        (
            super::skeloraptor::ATTACK_ACTION,
            "key.legendary_monsters.skeloraptor_attack_ability",
            "key.mouse.left",
        ),
    ] {
        actions.add(registry, id, translation, key, ACTION_PRESSED, gear_action)?;
    }
    let knight_config = WeaponMultipliers::load("knights_sword.txt")?;
    let somber_config = WeaponMultipliers::load("somber_key.txt")?;
    let anchor_config = WeaponMultipliers::load("anchor_handle.txt")?;
    register_item(
        defaults,
        registry,
        "knights_sword",
        "Knight's Sword",
        "minecraft:iron_sword",
        knight_sword_components(&knight_config),
    )?;
    register_item(
        defaults,
        registry,
        "somber_key",
        "Somber Key",
        "minecraft:golden_sword",
        somber_key_components(&somber_config),
    )?;
    register_item(
        defaults,
        registry,
        "anchor_handle",
        "Anchor Handle",
        "minecraft:iron_sword",
        anchor_handle_components(&anchor_config),
    )?;
    register_item(
        defaults,
        registry,
        "void_sword",
        "Void Sword",
        "minecraft:diamond_sword",
        void_sword_components(),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_sword",
        "Enderitium Sword",
        "minecraft:diamond_sword",
        tool_components("sword", 3.0, -2.4),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_pickaxe",
        "Enderitium Pickaxe",
        "minecraft:diamond_pickaxe",
        tool_components("pickaxe", 1.0, -2.8),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_axe",
        "Enderitium Axe",
        "minecraft:diamond_axe",
        tool_components("axe", 5.0, -3.0),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_shovel",
        "Enderitium Shovel",
        "minecraft:diamond_shovel",
        tool_components("shovel", 1.5, -3.0),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_hoe",
        "Enderitium Hoe",
        "minecraft:diamond_hoe",
        tool_components("hoe", -3.0, 0.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_helmet",
        "Annihilator's Helmet",
        "minecraft:netherite_helmet",
        annihilator_armor_components("head", 6.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_chestplate",
        "Annihilator's Chestplate",
        "minecraft:netherite_chestplate",
        annihilator_armor_components("chest", 12.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_leggings",
        "Annihilator's Leggings",
        "minecraft:netherite_leggings",
        annihilator_armor_components("legs", 8.0),
    )?;
    register_item(
        defaults,
        registry,
        "annihilator_boots",
        "Annihilator's Boots",
        "minecraft:netherite_boots",
        annihilator_armor_components("feet", 5.0),
    )?;
    register_item(
        defaults,
        registry,
        "atmospheric_boots",
        "Atmospheric Boots",
        "minecraft:paper",
        protective_armor_components(true),
    )?;
    register_item(
        defaults,
        registry,
        "blastproof_helmet",
        "Blastproof Helmet",
        "minecraft:paper",
        protective_armor_components(false),
    )?;
    register_item(
        defaults,
        registry,
        "shulker_helmet",
        "Shulker Helmet",
        "minecraft:paper",
        ordinary_armor_components(ArmorKind::Shulker),
    )?;
    register_item(
        defaults,
        registry,
        "chorus_mask",
        "Chorus Mask",
        "minecraft:paper",
        ordinary_armor_components(ArmorKind::Chorus),
    )?;
    register_item(
        defaults,
        registry,
        "mossy_chestplate",
        "Mossy Chestplate",
        "minecraft:paper",
        ordinary_armor_components(ArmorKind::Mossy),
    )?;
    register_item(
        defaults,
        registry,
        "withered_ribcage",
        "Withered Ribcage",
        "minecraft:paper",
        ordinary_armor_components(ArmorKind::Withered),
    )?;
    let equipment = EQUIPMENT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    equipment.on_worn_hurt(registry, ATMOSPHERIC_BOOTS, worn_hurt)?;
    equipment.on_worn_hurt(registry, BLASTPROOF_HELMET, worn_hurt)?;
    equipment.on_worn_hurt(registry, SHULKER_HELMET, worn_hurt)?;
    equipment.on_worn_hurt(registry, WITHERED_RIBCAGE, worn_hurt)?;
    register_item(
        defaults,
        registry,
        "annihilator_upgrade_smithing_template",
        "Smithing Template",
        "minecraft:netherite_upgrade_smithing_template",
        annihilator_template_components(),
    )?;
    register_item(
        defaults,
        registry,
        "enderitium_upgrade_smithing_template",
        "Smithing Template",
        "minecraft:netherite_upgrade_smithing_template",
        compound([
            ("minecraft:rarity", string("uncommon")),
            (
                "minecraft:lore",
                Value::List(
                    [
                        "Enderitium Upgrade",
                        " ",
                        "Applies to:",
                        " Diamond Equipment",
                        "Ingredients:",
                        " Enderitium Ingot",
                    ]
                    .into_iter()
                    .map(string)
                    .collect(),
                ),
            ),
        ]),
    )
}

fn annihilator_template_components() -> Value {
    compound([
        ("minecraft:max_stack_size", Value::Int(64)),
        ("minecraft:rarity", string("uncommon")),
        (
            "minecraft:lore",
            Value::List(
                [
                    "Annihilator's Upgrade",
                    " ",
                    "Applies to:",
                    " Netherite Equipment",
                    "Ingredients:",
                    " Portal Shard",
                ]
                .into_iter()
                .map(string)
                .collect(),
            ),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn passive_armor_effects_follow_actual_released_class_checks() {
        assert_eq!(
            passive_effects(Some(SHULKER_HELMET), Some(MOSSY_CHESTPLATE)),
            [Some("minecraft:levitation"), Some("minecraft:poison")]
        );
        assert_eq!(
            passive_effects(None, Some(WITHERED_RIBCAGE)),
            [None, Some("minecraft:wither")]
        );
        assert_eq!(
            passive_effects(Some("legendary_monsters:chorus_mask"), None),
            [None, None]
        );
        assert_eq!(
            passive_effects(Some(MOSSY_CHESTPLATE), Some(SHULKER_HELMET)),
            [None, None]
        );
    }

    #[test]
    fn passive_armor_material_attributes_match_the_release() {
        for (kind, slot, expected, repair, fire_resistant) in [
            (
                ArmorKind::Shulker,
                "head",
                [3.0, 2.0, 0.0],
                "minecraft:shulker_shell",
                false,
            ),
            (
                ArmorKind::Chorus,
                "head",
                [3.0, 1.0, 0.0],
                "minecraft:chorus_fruit",
                false,
            ),
            (
                ArmorKind::Mossy,
                "chest",
                [8.0, 2.0, 0.5],
                "minecraft:iron_ingot",
                false,
            ),
            (
                ArmorKind::Withered,
                "chest",
                [7.0, 2.0, f64::from(0.1_f32)],
                "minecraft:bone_block",
                true,
            ),
        ] {
            let Value::Compound(c) = ordinary_armor_components(kind) else {
                panic!("armor components")
            };
            assert_eq!(
                c["minecraft:repairable"],
                compound([("items", string(repair))])
            );
            assert_eq!(c.contains_key("minecraft:damage_resistant"), fire_resistant);
            assert!(!c.contains_key("minecraft:max_damage"));
            let Value::List(modifiers) = &c["minecraft:attribute_modifiers"] else {
                panic!("modifiers")
            };
            for (modifier, amount) in modifiers.iter().zip(expected) {
                let Value::Compound(fields) = modifier else {
                    panic!("modifier")
                };
                assert_eq!(fields["slot"], string(slot));
                assert_eq!(fields["amount"], Value::Double(amount));
            }
        }
    }
    #[test]
    fn protective_armor_filters_exact_damage_types_and_slots() {
        let armor = [
            BLASTPROOF_HELMET,
            "minecraft:air",
            "minecraft:air",
            ATMOSPHERIC_BOOTS,
        ];
        assert_eq!(
            protective_damage(ATMOSPHERIC_BOOTS, armor, "minecraft:fall", 10.0),
            5.0
        );
        for damage in ["minecraft:explosion", "minecraft:player_explosion"] {
            assert_eq!(
                protective_damage(BLASTPROOF_HELMET, armor, damage, 10.0),
                6.5
            );
            assert_eq!(
                protective_damage(ATMOSPHERIC_BOOTS, armor, damage, 10.0),
                10.0
            );
        }
        for damage in [
            "minecraft:fall",
            "minecraft:fireball",
            "minecraft:bad_respawn_point",
            "minecraft:generic",
        ] {
            assert_eq!(
                protective_damage(BLASTPROOF_HELMET, armor, damage, 10.0),
                10.0
            );
        }
        let reversed = [
            ATMOSPHERIC_BOOTS,
            "minecraft:air",
            "minecraft:air",
            BLASTPROOF_HELMET,
        ];
        assert_eq!(
            protective_damage(ATMOSPHERIC_BOOTS, reversed, "minecraft:fall", 10.0),
            10.0
        );
        assert_eq!(
            protective_damage(BLASTPROOF_HELMET, reversed, "minecraft:explosion", 10.0),
            10.0
        );
    }

    #[test]
    fn protective_armor_components_match_materials() {
        for (atmospheric, slot, amounts) in [
            (true, "feet", [4.0, 4.0, 0.0]),
            (false, "head", [3.0, 2.0, f64::from(0.1_f32)]),
        ] {
            let Value::Compound(c) = protective_armor_components(atmospheric) else {
                panic!("armor components")
            };
            assert_eq!(c["minecraft:rarity"], string("epic"));
            assert_eq!(c["minecraft:max_stack_size"], Value::Int(1));
            assert_eq!(
                c["minecraft:enchantable"],
                compound([("value", Value::Int(25))])
            );
            assert_eq!(c.contains_key("minecraft:damage_resistant"), atmospheric);
            assert!(!c.contains_key("minecraft:max_damage"));
            let Value::List(modifiers) = &c["minecraft:attribute_modifiers"] else {
                panic!("modifiers")
            };
            for (modifier, amount) in modifiers.iter().zip(amounts) {
                let Value::Compound(fields) = modifier else {
                    panic!("modifier")
                };
                assert_eq!(fields["slot"], string(slot));
                assert_eq!(fields["amount"], Value::Double(amount));
            }
        }
    }
    #[test]
    fn annihilator_armor_uses_released_slot_defenses_and_never_wears() {
        let mut ids = std::collections::HashSet::new();
        for (slot, defense) in [("head", 6.0), ("chest", 12.0), ("legs", 8.0), ("feet", 5.0)] {
            let Value::Compound(components) = annihilator_armor_components(slot, defense) else {
                panic!("armor components");
            };
            assert_eq!(components["minecraft:unbreakable"], compound([]));
            assert_eq!(components["minecraft:rarity"], string("epic"));
            assert_eq!(
                components["minecraft:enchantable"],
                compound([("value", Value::Int(35))])
            );
            let Value::List(modifiers) = &components["minecraft:attribute_modifiers"] else {
                panic!("armor modifiers");
            };
            assert_eq!(modifiers.len(), 3);
            for (modifier, amount) in modifiers.iter().zip([defense, 4.0, 0.2]) {
                let Value::Compound(fields) = modifier else {
                    panic!("modifier");
                };
                assert_eq!(fields["slot"], string(slot));
                assert_eq!(fields["amount"], Value::Double(amount));
                let Value::String(id) = &fields["id"] else {
                    panic!("id");
                };
                assert!(ids.insert(id.clone()));
            }
        }
    }
    #[test]
    fn annihilator_template_uses_release_stack_and_lore() {
        let Value::Compound(components) = annihilator_template_components() else {
            panic!("components")
        };
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(64));
        assert_eq!(components["minecraft:rarity"], string("uncommon"));
        let Value::List(lore) = &components["minecraft:lore"] else {
            panic!("lore")
        };
        assert_eq!(lore.len(), 6);
        assert_eq!(lore[0], string("Annihilator's Upgrade"));
        assert_eq!(lore[3], string(" Netherite Equipment"));
        assert_eq!(lore[5], string(" Portal Shard"));
    }
    #[test]
    fn knight_sword_preserves_release_modifier_targets_and_config_bounds() {
        let config = WeaponMultipliers::parse("damage_multiplier=2\nspeed_multiplier=0.5").unwrap();
        assert_eq!(
            knight_sword_components(&config),
            compound([
                ("minecraft:max_damage", Value::Int(250)),
                (
                    "minecraft:attribute_modifiers",
                    Value::List(vec![
                        modifier("attack_damage", 10.0),
                        modifier_with_id("attack_damage", "attack_speed", -1.15)
                    ])
                ),
            ])
        );
        assert_eq!(
            WeaponMultipliers::parse(""),
            Some(WeaponMultipliers::default())
        );
        for invalid in [
            "speed_multiplier=NaN",
            "damage_multiplier=-1",
            "damage_multiplier=1001",
            "speed_multiplier=inf",
            "damage_multiplier=1\ndamage_multiplier=2",
            "unknown=1",
        ] {
            assert!(WeaponMultipliers::parse(invalid).is_none(), "{invalid}");
        }
    }
    #[test]
    fn somber_key_preserves_release_tier_repair_and_modifier_targets() {
        let config = WeaponMultipliers::parse("damage_multiplier=2\nspeed_multiplier=0.5").unwrap();
        let Value::Compound(components) = somber_key_components(&config) else {
            panic!("components");
        };
        assert_eq!(components["minecraft:max_damage"], Value::Int(350));
        assert_eq!(components["minecraft:rarity"], string("epic"));
        assert_eq!(
            components["minecraft:enchantable"],
            compound([("value", Value::Int(15))])
        );
        assert_eq!(
            components["minecraft:repairable"],
            compound([("items", string("minecraft:gold_block"))])
        );
        assert_eq!(
            components["minecraft:attribute_modifiers"],
            Value::List(vec![
                modifier("attack_damage", 13.0),
                modifier_with_id("attack_damage", "attack_speed", -1.25),
            ])
        );
    }
    #[test]
    fn anchor_handle_preserves_both_released_damage_modifiers() {
        let config = WeaponMultipliers::parse("damage_multiplier=2\nspeed_multiplier=0.5").unwrap();
        assert_eq!(
            anchor_handle_components(&config),
            compound([(
                "minecraft:attribute_modifiers",
                Value::List(vec![
                    modifier("attack_damage", 10.0),
                    modifier_with_id("attack_damage", "attack_speed", -1.5)
                ])
            )])
        );
    }
    #[test]
    fn tier_and_tool_properties_are_encoded() {
        let Value::Compound(sword) = tool_components("sword", 3.0, -2.4) else {
            panic!("components")
        };
        let Value::Compound(pick) = tool_components("pickaxe", 1.0, -2.8) else {
            panic!("components")
        };
        assert_eq!(sword["minecraft:max_damage"], Value::Int(2450));
        assert_eq!(
            pick["minecraft:repairable"],
            compound([("items", string(INGOT))])
        );
        let Value::List(attrs) = &sword["minecraft:attribute_modifiers"] else {
            panic!("attributes")
        };
        assert_eq!(attrs[0], modifier("attack_damage", 6.5));
        let Value::Compound(tool) = &pick["minecraft:tool"] else {
            panic!("tool")
        };
        let Value::List(rules) = &tool["rules"] else {
            panic!("rules")
        };
        assert_eq!(
            rules[0],
            compound([
                ("blocks", string("#minecraft:mineable/pickaxe")),
                ("speed", Value::Float(9.0)),
                ("correct_for_drops", Value::Byte(1))
            ])
        );
    }

    #[test]
    fn void_sword_follows_plain_java_sword_and_void_tier() {
        let Value::Compound(components) = void_sword_components() else {
            panic!("sword components")
        };
        assert_eq!(components["minecraft:rarity"], string("epic"));
        assert_eq!(components["minecraft:max_damage"], Value::Int(1100));
        assert_eq!(
            components["minecraft:enchantable"],
            compound([("value", Value::Int(25))])
        );
        assert_eq!(
            components["minecraft:repairable"],
            compound([("items", string(VOID_REPAIR))])
        );
        assert_eq!(
            components["minecraft:attribute_modifiers"],
            Value::List(vec![
                modifier("attack_damage", 5.0),
                modifier("attack_speed", -2.4)
            ])
        );
        let Value::Compound(tool) = &components["minecraft:tool"] else {
            panic!("tool")
        };
        let Value::List(rules) = &tool["rules"] else {
            panic!("tool rules")
        };
        assert_eq!(rules.len(), 2);
    }

    #[test]
    fn remaining_tools_keep_their_own_mining_tags_and_attack_attributes() {
        for (kind, damage, speed, expected_damage) in [
            ("axe", 5.0, -3.0, 8.5),
            ("shovel", 1.5, -3.0, 5.0),
            ("hoe", -3.0, 0.0, 0.5),
        ] {
            let Value::Compound(components) = tool_components(kind, damage, speed) else {
                panic!("components")
            };
            let Value::List(attrs) = &components["minecraft:attribute_modifiers"] else {
                panic!("attributes")
            };
            assert_eq!(attrs[0], modifier("attack_damage", expected_damage));
            assert_eq!(attrs[1], modifier("attack_speed", speed));
            let Value::Compound(tool) = &components["minecraft:tool"] else {
                panic!("tool")
            };
            let Value::List(rules) = &tool["rules"] else {
                panic!("rules")
            };
            assert_eq!(
                rules[0],
                compound([
                    ("blocks", string(&format!("#minecraft:mineable/{kind}"))),
                    ("speed", Value::Float(9.0)),
                    ("correct_for_drops", Value::Byte(1))
                ])
            );
        }
    }
}

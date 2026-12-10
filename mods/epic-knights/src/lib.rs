//! Independent implementation of the equipment stat rules in release 10.18.
mod catalog;
mod combat;
mod config;
mod heraldry;
mod loot;
mod mob_equipment;
mod pavise;
mod trades;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Content, ContentEvent, World},
    entities::{self, Entities, EntitiesExtension},
    items::{self, Item, ItemDefaultsWithRemovals, Items},
    player_transactions::{self, SlotEdit, Transactions},
};
use std::{collections::HashMap, sync::OnceLock};

static ITEMS: OnceLock<Items> = OnceLock::new();
static DEFAULTS: OnceLock<ItemDefaultsWithRemovals> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static EQUIPMENT: OnceLock<moddedmc_api::equipment::Equipment> = OnceLock::new();
static TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();

struct EpicKnights;

fn text(value: impl Into<String>) -> Value {
    Value::String(value.into())
}
fn map<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Compound(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}
fn modifier(id: &str, attribute: &str, amount: f32, slot: &str) -> Value {
    let modifier_id = match (slot, attribute) {
        ("mainhand", "attack_damage") => "minecraft:base_attack_damage".to_owned(),
        ("mainhand", "attack_speed") => "minecraft:base_attack_speed".to_owned(),
        ("mainhand", "entity_interaction_range") => {
            "magistuarmory:base_entity_interaction_range_id".to_owned()
        }
        _ => format!("{id}/{attribute}"),
    };
    map([
        ("id", text(modifier_id)),
        ("type", text(format!("minecraft:{attribute}"))),
        ("amount", Value::Double(f64::from(amount))),
        ("operation", text("add_value")),
        ("slot", text(slot)),
    ])
}
fn equipment_components(
    durability: i32,
    enchantability: i32,
    repair: &str,
    attributes: Vec<Value>,
) -> HashMap<String, Value> {
    let mut result = HashMap::from([
        ("minecraft:max_damage".into(), Value::Int(durability)),
        ("minecraft:max_stack_size".into(), Value::Int(1)),
        (
            "minecraft:enchantable".into(),
            map([("value", Value::Int(enchantability))]),
        ),
        (
            "minecraft:repairable".into(),
            map([("items", text(repair))]),
        ),
    ]);
    if !attributes.is_empty() {
        result.insert(
            "minecraft:attribute_modifiers".into(),
            Value::List(attributes),
        );
    }
    result
}
fn label(path: &str) -> String {
    path.split('_')
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn banner_pattern_name(pattern: &str) -> String {
    // en_us.json:568-585 distinguishes the two lion designs and the eagle.
    let motif = match pattern {
        "lion1" => "Lion on Hind Legs".to_owned(),
        "lion2" => "Lion on Four Legs".to_owned(),
        "two_headed_eagle" => "Two-Headed Eagle".to_owned(),
        _ => label(pattern),
    };
    format!("{motif} Banner Pattern")
}

fn armor_name(path: &str) -> String {
    // en_us.json:380-383 (10.18) names the rusted chainmail set explicitly.
    match path {
        // en_us.json:340-343 (10.18) names the jousting set.
        "stechhelm" => "Frog-Mouth Helm".into(),
        "jousting_chestplate" => "Jousting Armor".into(),
        "minicrown_decoration" => "Minicrown".into(),
        "rustedchainmail_helmet" => "Rusted Chainmail Helm".into(),
        "rustedchainmail_chestplate" => "Rusted Chainmail Armor".into(),
        "rustedchainmail_leggings" => "Rusted Chainmail Leggings".into(),
        "rustedchainmail_boots" => "Shabby Boots".into(),
        _ => label(path),
    }
}

// ModItems.java:227,230-231,233-235,238 registers these as plain ingredients.
// Stick and iron ingot carriers would supply vanilla fuel and trim components.
fn material_carrier(model: &str) -> &str {
    match model {
        "stick" | "iron_ingot" => "paper",
        _ => model,
    }
}

fn register_equipment(
    reg: &mut Registry<'_>,
    path: &str,
    name: &str,
    carrier: &str,
    components: HashMap<String, Value>,
) -> Result<(), RegistrationError> {
    register_equipment_with_model(reg, path, name, carrier, carrier, components)
}

fn register_equipment_with_model(
    reg: &mut Registry<'_>,
    path: &str,
    name: &str,
    carrier: &str,
    model_item: &str,
    components: HashMap<String, Value>,
) -> Result<(), RegistrationError> {
    let id = format!("magistuarmory:{path}");
    let model = format!("minecraft:item/{model_item}");
    let carrier = format!("minecraft:{carrier}");
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", text(&carrier)),
        ("count", Value::Int(1)),
        ("components", Value::Compound(components)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    DEFAULTS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: &id,
                display_name: name,
                carrier: &carrier,
                model: &model,
            },
            &bytes,
        )
}

// Use a neutral carrier so the vanilla netherite upgrade instructions do not
// appear alongside the custom smithing template's instructions.
// ModItems.java:239-252 and en_us.json:845-851 (10.18) define the descriptions.
fn smithing_template_components(path: &str) -> Option<HashMap<String, Value>> {
    let ingredient = match path {
        "darkening_template" => "Black Dye",
        "gilding_template" => "Golden and silver ingots",
        _ => return None,
    };
    let line = |value, color| {
        map([
            ("text", text(value)),
            ("color", text(color)),
            ("italic", Value::Byte(0)),
        ])
    };
    Some(HashMap::from([(
        "minecraft:lore".into(),
        Value::List(vec![
            line("Applies to:", "gray"),
            line("  Some types of armor from Epic Knights", "blue"),
            line("Ingredients:", "gray"),
            line(ingredient, "blue"),
        ]),
    )]))
}

// MedievalWeaponItem.java:46-48 and ItemsSupply.java:29 (10.18) create
// ordinary sword-like items; the release does not register them as fuel.
// Use a non-fuel sword carrier for wooden weapons while retaining their model.
fn weapon_carrier(tier: catalog::Tier) -> &'static str {
    if tier.id == "wood" {
        "stone_sword"
    } else {
        tier.sword
    }
}

fn register_enabled(reg: &mut Registry<'_>, id: &str) -> Result<bool, RegistrationError> {
    if config::item_enabled(id) {
        return Ok(true);
    }
    moddedmc_api::resources::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .disable_pack_item(reg, id)?;
    Ok(false)
}

fn weapon(
    reg: &mut Registry<'_>,
    path: &str,
    name: &str,
    tier: catalog::Tier,
    profile: catalog::Weapon,
) -> Result<(), RegistrationError> {
    let id = format!("magistuarmory:{path}");
    if !register_enabled(reg, &id)? {
        return Ok(());
    }
    let profile = config::weapon(profile);
    register_equipment_with_model(
        reg,
        path,
        name,
        weapon_carrier(tier),
        tier.sword,
        weapon_components(&id, profile, tier),
    )?;
    combat::register_weapon(reg, &id, profile, tier)
}

fn weapon_components(
    id: &str,
    profile: catalog::Weapon,
    tier: catalog::Tier,
) -> HashMap<String, Value> {
    let attributes = weapon_attributes(id, profile, tier, 0);
    let mut components = equipment_components(
        profile.durability(tier),
        tier.enchant,
        tier.repair,
        attributes,
    );
    if tier.id == "netherite" {
        components.insert(
            "minecraft:damage_resistant".into(),
            map([("types", text("#minecraft:is_fire"))]),
        );
    }
    if profile.id == "chivalrylance" && !config::general().disable_lance {
        // LanceItem.java:153-174 (10.18) handles impact wear separately.
        components.insert(
            "minecraft:weapon".into(),
            map([("item_damage_per_attack", Value::Int(0))]),
        );
    }
    if profile.can_block {
        components.insert("minecraft:blocks_attacks".into(), blocking_component());
        components.insert(
            "minecraft:break_sound".into(),
            text("minecraft:item.shield.break"),
        );
    }
    components.insert("minecraft:lore".into(), weapon_lore(profile, tier));
    components
}

fn equipment_lore_line(value: impl Into<String>, color: &str) -> Value {
    map([
        ("text", text(value)),
        ("color", text(color)),
        ("italic", Value::Byte(0)),
    ])
}

fn weapon_lore(profile: catalog::Weapon, tier: catalog::Tier) -> Value {
    let mut lines = Vec::new();
    // MedievalWeaponItem.java:129-152 (10.18): silver is green; the
    // remaining traits are blue and special abilities precede piercing.
    let mut line = |value: String, color: &str| {
        lines.push(equipment_lore_line(value, color));
    };
    // LanceItem.java:239-247 (10.18): lance instructions precede melee traits.
    if profile.id == "chivalrylance" {
        line("Used only when riding".into(), "blue");
        line(
            "Left-click before hitting to dismount target".into(),
            "blue",
        );
        line("Damage is based on mass and speed".into(), "blue");
    }
    if tier.id == "silver" {
        line(
            format!("+{} damage against undead", profile.silver_damage(tier)),
            "green",
        );
    }
    if profile.flamebladed {
        line("Reduces enemy's maximum health".into(), "blue");
    }
    if profile.halberd {
        line(
            "Has a chance to push the enemy off the horse".into(),
            "blue",
        );
    }
    if profile.armor_piercing > 0 {
        line(
            format!("{}% armor piercing", profile.armor_piercing),
            "blue",
        );
    }
    if profile.reach > 0.0 {
        line(format!("+{} reach distance", profile.reach), "blue");
    }
    if profile.two_handed == 1 {
        line("Two-Handed I".into(), "blue");
    } else if profile.two_handed == 2 {
        line("Two-Handed II".into(), "blue");
    }
    if profile.can_block {
        line(format!("{} max damage block", profile.block_limit), "blue");
    }
    line(format!("{}kg weight", profile.weight), "blue");
    Value::List(lines)
}

// The release does not assign a repair ingredient to either ranged weapon.
const RANGED_WEAPONS: &[(&str, &str, i32, i32, f32)] = &[
    ("longbow", "bow", 420, 36, 4.3),
    ("heavy_crossbow", "crossbow", 500, 50, 4.3),
];

fn ranged_components(durability: i32, pull_ticks: i32) -> HashMap<String, Value> {
    HashMap::from([
        ("minecraft:max_damage".into(), Value::Int(durability)),
        ("minecraft:max_stack_size".into(), Value::Int(1)),
        (
            "minecraft:custom_data".into(),
            map([("moddedmc:draw_ticks", Value::Int(pull_ticks))]),
        ),
        // ModItemsProvider.java:185,194 does not register either weapon as fuel.
        ("!minecraft:cooking_fuel".into(), map([])),
        (
            "minecraft:enchantable".into(),
            map([("value", Value::Int(1))]),
        ),
    ])
}
fn shield(
    reg: &mut Registry<'_>,
    path: &str,
    name: &str,
    tier: catalog::Tier,
    profile: catalog::Shield,
) -> Result<(), RegistrationError> {
    if !register_enabled(reg, &format!("magistuarmory:{path}"))? {
        return Ok(());
    }
    let profile = config::shield(profile);
    register_equipment(reg, path, name, "shield", shield_components(profile, tier))?;
    combat::register_shield(reg, &format!("magistuarmory:{path}"), profile, tier)
}

fn shield_components(profile: catalog::Shield, tier: catalog::Tier) -> HashMap<String, Value> {
    shield_components_with_repair(profile, tier, config::shield_repairable(profile.id))
}

fn shield_components_with_repair(
    profile: catalog::Shield,
    tier: catalog::Tier,
    repairable: bool,
) -> HashMap<String, Value> {
    // MedievalShieldItem.java:48 uses planks when the material repair flag is false.
    let repair = if repairable {
        tier.repair
    } else {
        "#minecraft:planks"
    };
    let mut components = equipment_components(profile.durability(tier), 1, repair, Vec::new());
    // MedievalShieldItem.java:46-48,63-71 (10.18) does not add enchantability.
    components.remove("minecraft:enchantable");
    components.insert("minecraft:blocks_attacks".into(), blocking_component());
    components.insert(
        "minecraft:break_sound".into(),
        text("minecraft:item.shield.break"),
    );
    if tier.id == "netherite" {
        components.insert(
            "minecraft:damage_resistant".into(),
            map([("types", text("#minecraft:is_fire"))]),
        );
    }
    components.insert("minecraft:lore".into(), shield_lore(profile, tier));
    components
}

// MedievalWeaponItem.java:46-48,188-191 and MedievalShieldItem.java:63-69
// (10.18): blocking weapons share the shield's native blocking properties.
fn blocking_component() -> Value {
    // The release uses a full native block and a separate overflow hit.
    let reduction = HashMap::from([
        ("horizontal_blocking_angle".into(), Value::Float(90.0)),
        ("base".into(), Value::Float(0.0)),
        ("factor".into(), Value::Float(1.0)),
    ]);
    map([
        ("block_delay_seconds", Value::Float(0.25)),
        ("disable_cooldown_scale", Value::Float(1.0)),
        (
            "damage_reductions",
            Value::List(vec![Value::Compound(reduction)]),
        ),
        (
            "item_damage",
            map([
                ("threshold", Value::Float(3.0)),
                ("base", Value::Float(1.0)),
                ("factor", Value::Float(1.0)),
            ]),
        ),
        ("bypassed_by", text("#minecraft:bypasses_shield")),
        ("block_sound", text("minecraft:item.shield.block")),
        ("disabled_sound", text("minecraft:item.shield.break")),
    ])
}
fn shield_lore(profile: catalog::Shield, tier: catalog::Tier) -> Value {
    // MedievalShieldItem.java:93-96 (10.18): block limit, weight, then warning.
    let blue = |line: String| equipment_lore_line(line, "blue");
    let mut lines = vec![
        blue(format!(
            "{} max damage block",
            profile.max_block_damage(tier)
        )),
        blue(format!("{}kg weight", profile.weight(tier))),
    ];
    if profile.weight(tier) >= 10.0 {
        lines.push(penalty_lore_line("Slow movement speed"));
    }
    if profile.id == "pavese" {
        lines.push(blue(
            "Press Shift+Right-click to place on the ground".into(),
        ));
    }
    Value::List(lines)
}

fn shield_profile(item: &str) -> Option<(catalog::Shield, catalog::Tier)> {
    let path = item.strip_prefix("magistuarmory:")?;
    if path == catalog::CORRUPTED.id {
        return Some((config::shield(catalog::CORRUPTED), catalog::TIERS[0]));
    }
    let (material, kind) = path.split_once('_')?;
    let tier = catalog::TIERS.iter().find(|tier| tier.id == material)?;
    let shield = catalog::SHIELDS.iter().find(|shield| shield.id == kind)?;
    Some((config::shield(*shield), *tier))
}

fn heavy_shield(item: &str) -> bool {
    shield_profile(item).is_some_and(|(profile, tier)| profile.weight(tier) >= 10.0)
}

fn holding_heavy_shield(main: Option<&str>, offhand: Option<&str>) -> bool {
    main.is_some_and(heavy_shield) || offhand.is_some_and(heavy_shield)
}

fn weapon_profile(item: &str) -> Option<(catalog::Weapon, catalog::Tier)> {
    let path = item.strip_prefix("magistuarmory:")?;
    catalog::SPECIAL_WEAPONS
        .iter()
        .find(|(weapon, _)| weapon.id == path)
        .map(|(weapon, tier)| (*weapon, catalog::TIERS[*tier]))
        .or_else(|| {
            let (material, kind) = path.split_once('_')?;
            let tier = catalog::TIERS.iter().find(|tier| tier.id == material)?;
            let weapon = catalog::WEAPONS.iter().find(|weapon| weapon.id == kind)?;
            Some((*weapon, *tier))
        })
        .map(|(weapon, tier)| (config::weapon(weapon), tier))
}

fn weapon_stats(weapon: catalog::Weapon, tier: catalog::Tier, level: u8) -> (f32, f32) {
    let damage = weapon.damage(tier);
    let speed = weapon.speed(tier);
    let level = f32::from(level);
    let damage = if level > 1.0 {
        14.0 * damage / (3.0 * level + 12.0)
    } else {
        damage
    };
    let speed = if level > 0.0 {
        14.0 * (speed + 4.0) / (5.0 * level + 10.0) - 4.0
    } else {
        speed
    };
    (damage, speed)
}

fn weapon_attributes(
    id: &str,
    weapon: catalog::Weapon,
    tier: catalog::Tier,
    level: u8,
) -> Vec<Value> {
    let (damage, speed) = weapon_stats(weapon, tier, level);
    // MedievalWeaponItem.java:70-76 (10.18) registers all three modifiers,
    // including an explicit zero bonus reach for short weapons.
    [
        ("attack_damage", damage),
        ("attack_speed", speed),
        ("entity_interaction_range", weapon.reach),
    ]
    .into_iter()
    .map(|(attribute, amount)| modifier(id, attribute, amount, "mainhand"))
    .collect()
}

#[cfg(test)]
fn two_handed_delta(item: &str, occupied_offhand: bool) -> (f64, f64) {
    let Some((weapon, tier)) = weapon_profile(item) else {
        return (0.0, 0.0);
    };
    let level = if occupied_offhand {
        weapon.two_handed
    } else {
        0
    };
    let (damage, speed) = weapon_stats(weapon, tier, level);
    (
        f64::from(damage - weapon.damage(tier)),
        f64::from(speed - weapon.speed(tier)),
    )
}

const PENALTY_KEY: &str = "magistuarmory:two_handed_penalty";
const PENALTY_LORE: [&str; 2] = [
    "Attack speed or/and damage reduced due to ",
    "single-handed use of two-handed weapon",
];

fn penalty_lore_line(line: &str) -> Value {
    equipment_lore_line(line, "red")
}

// Keep other lore intact. The persisted warning is recognized by its full
// component so clearing the penalty cannot remove unrelated custom lines.
fn sync_penalty_lore(components: &mut HashMap<String, Value>, active: bool) {
    let warnings = PENALTY_LORE.map(penalty_lore_line);
    let key = "minecraft:lore";
    let mut lines = match components.get(key) {
        None if active && !components.contains_key("!minecraft:lore") => Vec::new(),
        Some(Value::List(lines)) => lines.clone(),
        _ => return,
    };
    let old_len = lines.len();
    let old_warnings = [
        "Reduced attack speed and/or damage",
        "Two-handed weapon used with one hand",
    ]
    .map(penalty_lore_line);
    lines.retain(|line| !warnings.contains(line) && !old_warnings.contains(line));
    if active {
        if lines.len() > 254 {
            return;
        }
        // NBT lists are homogeneous. Normalize plain strings into equivalent
        // literal text components before appending styled warning lines.
        for line in &mut lines {
            match line {
                Value::String(s) => *line = map([("text", text(s.as_str()))]),
                Value::Compound(_) => {}
                _ => return,
            }
        }
        lines.extend(warnings);
    } else if old_len == lines.len() {
        return;
    }
    if lines.is_empty() {
        components.remove(key);
    } else {
        components.insert(key.into(), Value::List(lines));
    }
}

// Mirror the release's inventoryTick transition: update the weapon stack,
// not the owner. Only the penalty marker and attribute component are changed.
fn penalty_stack(before: &[u8], occupied_offhand: bool) -> Option<Vec<u8>> {
    let mut stack: HashMap<String, Value> = fastnbt::from_bytes(before).ok()?;
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    let id = id.clone();
    let (weapon, tier) = weapon_profile(&id)?;
    let level = if occupied_offhand {
        weapon.two_handed
    } else {
        0
    };
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let previous = match components.get("minecraft:custom_data") {
        None => 0,
        Some(Value::Compound(data)) => match data.get(PENALTY_KEY) {
            None => 0,
            Some(Value::Int(n)) if (0..=2).contains(n) => *n,
            _ => return None,
        },
        _ => return None,
    };
    if previous == i32::from(level) {
        return None;
    }
    components.remove("!minecraft:custom_data");
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    data.insert(PENALTY_KEY.into(), Value::Int(i32::from(level)));
    components.remove("!minecraft:attribute_modifiers");
    components.insert(
        "minecraft:attribute_modifiers".into(),
        Value::List(weapon_attributes(&id, weapon, tier, level)),
    );
    // MedievalWeaponItem.java:129-152 appends warnings after the normal traits.
    // A saved stack without a lore patch still inherits the registered lore.
    if level > 0 && !components.contains_key("!minecraft:lore") {
        components
            .entry("minecraft:lore".into())
            .or_insert_with(|| weapon_lore(weapon, tier));
    }
    sync_penalty_lore(components, level > 0);
    if level == 0 && components.get("minecraft:lore") == Some(&weapon_lore(weapon, tier)) {
        components.remove("minecraft:lore");
    }
    fastnbt::to_bytes(&stack).ok()
}

fn sync_penalties(world: World<'_>, player: entities::Entity<'_>) {
    let Some(transactions) = TRANSACTIONS.get() else {
        return;
    };
    let offhand = player.player_inventory_stack(40).unwrap_or_default();
    let occupied = !offhand.is_empty();
    let mut changes = Vec::new();
    for slot in 0..36 {
        if !player
            .player_inventory_item(slot)
            .is_some_and(|id| weapon_profile(&id).is_some())
        {
            continue;
        }
        let Some(before) = player.player_inventory_stack(slot) else {
            continue;
        };
        if let Some(after) = penalty_stack(&before, occupied) {
            changes.push((slot, before, after));
        }
    }
    let after = penalty_stack(&offhand, occupied);
    if changes.is_empty() && after.is_none() {
        return;
    }
    // The offhand snapshot is also the decision's preimage. A racing swap
    // rejects the whole batch instead of persisting a stale penalty.
    changes.push((40, offhand.clone(), after.unwrap_or(offhand)));
    let edits: Vec<_> = changes
        .iter()
        .map(|(slot, before, after)| SlotEdit {
            slot: *slot,
            expected: before,
            replacement: after,
        })
        .collect();
    transactions.compare(world, player, &edits, None);
}

fn mob_penalty_hands(main: Option<&str>, offhand: Option<&str>) -> [bool; 2] {
    [main, offhand].map(|item| item.is_some_and(|id| weapon_profile(id).is_some()))
}

fn sync_mob_penalties(
    equipment: moddedmc_api::equipment::Equipment,
    entity: entities::Entity<'_>,
    main: Option<&str>,
    offhand: Option<&str>,
) {
    use moddedmc_api::equipment::Slot;
    let occupied = offhand.is_some();
    for ((main_hand, slot), is_weapon) in [(true, Slot::MainHand), (false, Slot::OffHand)]
        .into_iter()
        .zip(mob_penalty_hands(main, offhand))
    {
        if is_weapon
            && let Some(before) = equipment.living_held_stack(entity, main_hand)
            && let Some(after) = penalty_stack(&before, occupied)
        {
            equipment.set_living_equipment(entity, slot, Some(&after), false);
        }
    }
}

fn jousting_armor(slot: u32, item: &str) -> bool {
    matches!(
        (slot, item),
        (36, "magistuarmory:jousting_boots")
            | (37, "magistuarmory:jousting_leggings")
            | (38, "magistuarmory:jousting_chestplate")
            | (39, "magistuarmory:stechhelm")
    )
}

fn wearing_jousting_armor(armor: &[String; 4]) -> bool {
    // The living armor query returns head, chest, legs and feet.
    [39, 38, 37, 36]
        .into_iter()
        .zip(armor)
        .any(|(slot, item)| jousting_armor(slot, item))
}

// ArmorTypes.java:73-80,89-92,99 and ModItems.java:121-123 (10.18).
// These sounds differ from the iron item that carries most of the armor.
fn armor_equip_sound(id: &str) -> Option<&'static str> {
    match id {
        "chainmail_boots"
        | "chainmail_leggings"
        | "chainmail_chestplate"
        | "chainmail_helmet"
        | "kettlehat"
        | "platemail_boots"
        | "platemail_leggings"
        | "platemail_chestplate"
        | "crusader_boots"
        | "crusader_leggings"
        | "crusader_chestplate"
        | "greathelm"
        | "rustedchainmail_boots"
        | "rustedchainmail_leggings"
        | "rustedchainmail_chestplate"
        | "rustedchainmail_helmet"
        | "rustedcrusader_boots"
        | "rustedcrusader_chestplate"
        | "rustedgreathelm"
        | "rustednorman_helmet"
        | "rustedkettlehat"
        | "lamellar_boots"
        | "lamellar_chestplate"
        | "face_helmet" => Some("minecraft:item.armor.equip_chain"),
        "brigandine_chestplate" => Some("minecraft:item.armor.equip_leather"),
        _ => None,
    }
}

// MedievalArmorItem.java:24-28 and ModItems.java:77-80,261 create custom
// armor, so avoid inheriting vanilla powder-snow movement and freeze immunity.
fn armor_carrier(armor: &catalog::Armor) -> &'static str {
    match armor.carrier {
        "leather_helmet" => "iron_helmet",
        "leather_chestplate" => "iron_chestplate",
        "leather_leggings" => "iron_leggings",
        "leather_boots" => "iron_boots",
        carrier => carrier,
    }
}

fn armor_asset(id: &str) -> &str {
    match id {
        "coif" | "pantyhose" => "gambeson",
        "face_helmet" => "lamellar",
        "maximilian_helmet" => id,
        "wingedhussar_chestplate" => "wingedhussarchestplate",
        _ => [
            "_boots",
            "_leggings",
            "_chestplate",
            "_helmet",
            "_decoration",
        ]
        .into_iter()
        .find_map(|suffix| id.strip_suffix(suffix))
        .unwrap_or(id),
    }
}

fn horse_armor_components(path: &str) -> Option<HashMap<String, Value>> {
    if !matches!(path, "barding" | "chainmail_horse_armor") {
        return None;
    }
    Some(HashMap::from([(
        "minecraft:equippable".into(),
        map([
            ("slot", text("body")),
            ("equip_sound", text("minecraft:entity.horse.armor")),
            ("asset_id", text(format!("magistuarmory:{path}"))),
            ("allowed_entities", text("#minecraft:can_wear_horse_armor")),
            ("damage_on_hurt", Value::Byte(0)),
            ("can_be_sheared", Value::Byte(1)),
            ("shearing_sound", text("minecraft:item.horse_armor.unequip")),
        ]),
    )]))
}

fn armor_components(armor: &catalog::Armor) -> HashMap<String, Value> {
    let id = format!("magistuarmory:{}", armor.id);
    // MedievalArmorItem.java:24-28 delegates to vanilla humanoidArmor.
    let modifier_id = match armor.slot {
        "head" => "minecraft:armor.helmet",
        "chest" => "minecraft:armor.chestplate",
        "legs" => "minecraft:armor.leggings",
        "feet" => "minecraft:armor.boots",
        _ => unreachable!("unknown catalog armor slot"),
    };
    let attributes = [
        ("armor", armor.defense),
        ("armor_toughness", armor.toughness),
        ("knockback_resistance", armor.knockback),
    ]
    .into_iter()
    .filter(|(_, amount)| *amount != 0.0)
    .map(|(attribute, amount)| {
        map([
            ("id", text(modifier_id)),
            ("type", text(format!("minecraft:{attribute}"))),
            ("amount", Value::Double(f64::from(amount))),
            ("operation", text("add_value")),
            ("slot", text(armor.slot)),
        ])
    })
    .collect();
    let mut components =
        equipment_components(armor.durability, armor.enchant, armor.repair, attributes);
    let sound = if armor.carrier.starts_with("leather_") {
        "minecraft:item.armor.equip_leather"
    } else if armor.carrier.starts_with("golden_") {
        "minecraft:item.armor.equip_gold"
    } else {
        armor_equip_sound(armor.id).unwrap_or("minecraft:item.armor.equip_iron")
    };
    components.insert(
        "minecraft:equippable".into(),
        map([
            ("slot", text(armor.slot)),
            ("equip_sound", text(sound)),
            (
                "asset_id",
                text(format!("magistuarmory:{}", armor_asset(armor.id))),
            ),
        ]),
    );
    let dye_color = armor_color(armor.id);
    if let Some(color) = dye_color {
        components.insert("minecraft:dyed_color".into(), Value::Int(color));
    }
    // JoustingItem.java:38-41 overrides the dyeable armor tooltip entirely.
    if (36..=39).any(|slot| jousting_armor(slot, &id)) {
        components.insert(
            "minecraft:lore".into(),
            Value::List(vec![penalty_lore_line("Slow movement speed")]),
        );
    } else if dye_color.is_some() {
        // DyeableMedievalArmorItem.java:38-41; en_us.json:424 (10.18).
        let mut lore = vec![map([
            ("text", text("Can be dyed in any color")),
            ("color", text("blue")),
            ("italic", Value::Byte(1)),
        ])];
        // DyeableWearableArmorDecorationItem.java:61-65 appends the slot hint
        // after the inherited dyeability hint; ModItems.java:260-261 selects helmets.
        if matches!(armor.id, "crown_decoration" | "flowercrown_decoration") {
            lore.push(map([
                ("text", text("Used for attaching to a helmet")),
                ("color", text("blue")),
                ("italic", Value::Byte(1)),
            ]));
        }
        components.insert("minecraft:lore".into(), Value::List(lore));
    }
    components
}

fn standalone_decoration_components(path: &str) -> HashMap<String, Value> {
    let mut components = HashMap::from([("minecraft:max_stack_size".into(), Value::Int(1))]);
    if let Some(color) = heraldry::decoration_default_color(path) {
        components.insert("minecraft:dyed_color".into(), Value::Int(color & 0xffffff));
    }
    // ArmorDecorationItem.java:99-104 and en_us.json:425-426 (10.18).
    let hint = match heraldry::decoration_slot(path) {
        Some("head") => "Used for attaching to a helmet",
        Some("chest") => "Used for attaching to a chestplate",
        _ => return components,
    };
    components.insert(
        "minecraft:lore".into(),
        Value::List(vec![map([
            ("text", text(hint)),
            ("color", text("blue")),
            ("italic", Value::Byte(1)),
        ])]),
    );
    components
}

fn bag_components() -> HashMap<String, Value> {
    // MedievalBagItem.java:23-26,43-48; en_us.json:414 (10.18).
    HashMap::from([
        ("minecraft:max_stack_size".into(), Value::Int(1)),
        ("minecraft:container".into(), Value::List(Vec::new())),
        (
            "minecraft:lore".into(),
            Value::List(vec![map([
                ("text", text("Right-click to get contents")),
                ("color", text("blue")),
                ("italic", Value::Byte(1)),
            ])]),
        ),
    ])
}

fn armor_color(path: &str) -> Option<i32> {
    Some(match path {
        "stechhelm" | "jousting_boots" | "jousting_leggings" | "jousting_chestplate" => 0xf5f5f5,
        "greathelm" => 0xd3d3d3,
        "crusader_chestplate" | "crusader_boots" | "flowercrown_decoration" => 0xffffff,
        "coif" | "gambeson_chestplate" | "gambeson_boots" => -4280691,
        "pantyhose" => 0x22462c,
        "brigandine_chestplate" => 10511680,
        "norman_helmet" => 0xf1f1f1,
        "cuirassier_chestplate" | "cuirassier_leggings" => -5465480,
        "crown_decoration" => 5013401,
        _ => return None,
    })
}

fn tick(world: World<'_>, _now: u64, events: &[ContentEvent]) {
    pavise::tick(world, events);
    combat::expire_lance_clicks(world);
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            let main = player
                .player_selected_slot()
                .and_then(|slot| player.player_inventory_item(slot));
            let offhand = player.player_inventory_item(40);
            let heavy = holding_heavy_shield(main.as_deref(), offhand.as_deref());
            sync_penalties(world, player);
            combat::sync_lance(world, player);
            let jousting = (36..=39).any(|slot| {
                player
                    .player_inventory_item(slot)
                    .is_some_and(|item| jousting_armor(slot, &item))
            });
            if heavy {
                player.add_effect("minecraft:slowness", 40, 0, false, false);
            }
            if jousting {
                player.add_effect("minecraft:slowness", 40, 1, false, false);
            }
        });
    }
    // MedievalShieldItem.java:102-108 and JoustingItem.java:29-34 also apply to mobs.
    // Their inventory ticks refresh effects and equipment on every tick.
    if let Some(&equipment) = EQUIPMENT.get() {
        for id in entities.entities_matching(
            world,
            [-30_000_001.0; 3],
            [30_000_001.0; 3],
            -1,
            moddedmc_api::abi::ENTITY_HANGING | moddedmc_api::abi::ENTITY_PUSH_IGNORED,
        ) {
            entities.with_entity(world, id, |entity| {
                if entity.view().is_some_and(|view| {
                    view.kind & moddedmc_api::abi::ENTITY_LIVING != 0
                        && view.kind & moddedmc_api::abi::ENTITY_PLAYER == 0
                }) {
                    let main = equipment.living_held_item(entity, true);
                    let offhand = equipment.living_held_item(entity, false);
                    sync_mob_penalties(equipment, entity, main.as_deref(), offhand.as_deref());
                    if holding_heavy_shield(main.as_deref(), offhand.as_deref()) {
                        entity.add_effect("minecraft:slowness", 40, 0, false, false);
                    }
                    if equipment
                        .living_armor(entity)
                        .as_ref()
                        .is_some_and(wearing_jousting_armor)
                    {
                        entity.add_effect("minecraft:slowness", 40, 1, false, false);
                    }
                }
            });
        }
    }
}
impl Mod for EpicKnights {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        config::load();
        moddedmc_api::stacks::require()?;
        moddedmc_api::resources::require()?.require_pack_item_filter()?;
        let equipment = moddedmc_api::equipment::require()?;
        equipment.require_living_armor()?;
        equipment.require_living_hands()?;
        equipment.require_living_actions()?;
        moddedmc_api::villager_trades::require()?;
        moddedmc_api::wandering_trades::require()?;
        moddedmc_api::container_loot::require()?.require_tables()?;
        let items = items::require()?;
        items.require_ranged_profile()?;
        let _ = ITEMS.set(items);
        let _ = DEFAULTS.set(items::require_defaults_with_removals()?);
        let _ = TRANSACTIONS.set(player_transactions::require()?);
        let entities = entities::require()?;
        for extension in [
            EntitiesExtension::Movement,
            EntitiesExtension::Players,
            EntitiesExtension::PlayerInventory,
            EntitiesExtension::PlayerFlight,
        ] {
            entities.require_extension(extension)?;
        }
        let _ = ENTITIES.set(entities);
        if let Ok(equipment) = moddedmc_api::equipment::require() {
            let _ = EQUIPMENT.set(equipment);
        }
        let _ = CONTENT.set(content::require()?);
        combat::start()?;
        mob_equipment::start()?;
        pavise::start()?;
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        combat::register(reg)?;
        mob_equipment::register(reg)?;
        moddedmc_api::crafting::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .finish_recipes(
                reg,
                &[
                    heraldry::RECIPE,
                    heraldry::DECORATION_RECIPE,
                    heraldry::REMOVE_RECIPE,
                ],
                heraldry::finish,
            )?;
        moddedmc_api::container_loot::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register_tables(reg, loot::tables)?;
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_tick(reg, tick)?;
        let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (path, carrier) in catalog::MATERIALS {
            if !register_enabled(reg, &format!("magistuarmory:{path}"))? {
                continue;
            }
            if let Some(components) = smithing_template_components(path) {
                register_equipment_with_model(
                    reg,
                    path,
                    &label(path),
                    "paper",
                    carrier,
                    components,
                )?;
                continue;
            }
            if let Some(components) = horse_armor_components(path) {
                register_equipment(reg, path, &label(path), carrier, components)?;
                continue;
            }
            items.add_item(
                reg,
                &Item {
                    id: &format!("magistuarmory:{path}"),
                    display_name: &label(path),
                    carrier: &format!("minecraft:{}", material_carrier(carrier)),
                    model: &catalog::material_model(path, carrier),
                },
            )?;
        }
        for tier in catalog::TIERS {
            for profile in catalog::WEAPONS {
                weapon(
                    reg,
                    &format!("{}_{}", tier.id, profile.id),
                    &format!("{} {}", label(tier.id), profile.name),
                    *tier,
                    *profile,
                )?;
            }
            for profile in catalog::SHIELDS {
                shield(
                    reg,
                    &format!("{}_{}", tier.id, profile.id),
                    &format!("{} {}", label(tier.id), profile.name),
                    *tier,
                    *profile,
                )?;
            }
        }
        for (profile, tier_index) in catalog::SPECIAL_WEAPONS {
            weapon(
                reg,
                profile.id,
                profile.name,
                catalog::TIERS[*tier_index],
                *profile,
            )?;
        }
        shield(
            reg,
            "corruptedroundshield",
            "Corrupted Round Shield",
            catalog::TIERS[0],
            catalog::CORRUPTED,
        )?;
        for armor in catalog::ARMOR {
            if !register_enabled(reg, &format!("magistuarmory:{}", armor.id))? {
                continue;
            }
            register_equipment_with_model(
                reg,
                armor.id,
                &armor_name(armor.id),
                armor_carrier(armor),
                armor.carrier,
                armor_components(&config::armor(*armor)),
            )?;
        }
        for path in catalog::DECORATIONS {
            if !register_enabled(reg, &format!("magistuarmory:{path}"))? {
                continue;
            }
            register_equipment(
                reg,
                path,
                &label(path),
                "paper",
                standalone_decoration_components(path),
            )?;
        }
        for path in heraldry::PATTERN_ITEMS {
            if !register_enabled(reg, &format!("magistuarmory:{path}"))? {
                continue;
            }
            let pattern = path
                .strip_suffix("_pattern")
                .ok_or(RegistrationError::InvalidDefinition)?;
            register_equipment_with_model(
                reg,
                path,
                &banner_pattern_name(pattern),
                "flower_banner_pattern",
                "flower_banner_pattern",
                HashMap::from([
                    ("minecraft:max_stack_size".into(), Value::Int(1)),
                    (
                        "minecraft:provides_banner_patterns".into(),
                        text(format!("#magistuarmory:pattern_item/{pattern}")),
                    ),
                ]),
            )?;
        }
        register_equipment(
            reg,
            "medieval_bag",
            "Bag Full of Stuff",
            "rabbit_hide",
            bag_components(),
        )?;
        // Native ranged profiles keep the release's timing and projectile speed.
        for &(path, carrier, durability, pull_ticks, speed) in RANGED_WEAPONS {
            if !register_enabled(reg, &format!("magistuarmory:{path}"))? {
                continue;
            }
            let (durability, pull_ticks, speed) =
                config::ranged(path, durability, pull_ticks, speed);
            register_equipment(
                reg,
                path,
                &label(path),
                carrier,
                ranged_components(durability, pull_ticks),
            )?;
            items.ranged_profile(reg, &format!("magistuarmory:{path}"), pull_ticks, speed)?;
        }
        pavise::register(reg)?;
        trades::register(reg)
    }
}

moddedmc_api::export_mod!(EpicKnights);

#[cfg(test)]
mod armor_release_tests;
#[cfg(test)]
mod shield_release_tests;
#[cfg(test)]
mod weapon_release_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ranged_defaults_publish_configured_draw_ticks() {
        let components = ranged_components(500, 65);
        let Value::Compound(data) = &components["minecraft:custom_data"] else {
            panic!("missing draw profile");
        };
        assert_eq!(data.get("moddedmc:draw_ticks"), Some(&Value::Int(65)));
    }

    #[test]
    fn jousting_armor_has_release_display_names() {
        for (id, name) in [
            ("stechhelm", "Frog-Mouth Helm"),
            ("jousting_chestplate", "Jousting Armor"),
            ("jousting_leggings", "Jousting Leggings"),
            ("jousting_boots", "Jousting Boots"),
        ] {
            assert!(catalog::ARMOR.iter().any(|armor| armor.id == id));
            assert_eq!(armor_name(id), name);
        }
    }

    #[test]
    fn rusted_chainmail_has_release_display_names() {
        for (id, name) in [
            ("rustedchainmail_helmet", "Rusted Chainmail Helm"),
            ("rustedchainmail_chestplate", "Rusted Chainmail Armor"),
            ("rustedchainmail_leggings", "Rusted Chainmail Leggings"),
            ("rustedchainmail_boots", "Shabby Boots"),
            ("knight_boots", "Knight Boots"),
        ] {
            assert!(catalog::ARMOR.iter().any(|armor| armor.id == id));
            assert_eq!(armor_name(id), name);
        }
    }

    #[test]
    fn wooden_weapons_do_not_inherit_vanilla_sword_fuel() {
        for &tier in catalog::TIERS {
            if tier.id == "wood" {
                assert_eq!(weapon_carrier(tier), "stone_sword");
                assert_eq!(tier.sword, "wooden_sword");
            } else {
                assert_eq!(weapon_carrier(tier), tier.sword, "{}", tier.id);
            }
        }
    }

    #[test]
    fn standalone_decorations_display_release_attachment_hint() {
        for path in catalog::DECORATIONS {
            let hint = match *path {
                "hood_decoration" | "ecranche_decoration" | "rondel_decoration" => {
                    "Used for attaching to a chestplate"
                }
                _ => "Used for attaching to a helmet",
            };
            let components = standalone_decoration_components(path);
            assert_eq!(
                components["minecraft:lore"],
                Value::List(vec![map([
                    ("text", text(hint)),
                    ("color", text("blue")),
                    ("italic", Value::Byte(1)),
                ])])
            );
            assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        }
    }

    #[test]
    fn medieval_bag_has_release_opening_hint() {
        let components = bag_components();
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        assert_eq!(components["minecraft:container"], Value::List(Vec::new()));
        assert_eq!(
            components["minecraft:lore"],
            Value::List(vec![map([
                ("text", text("Right-click to get contents")),
                ("color", text("blue")),
                ("italic", Value::Byte(1)),
            ])])
        );
    }

    #[test]
    fn plain_hilt_and_pole_do_not_inherit_stick_fuel() {
        for (path, model) in catalog::MATERIALS {
            match *path {
                "hilt" | "pole" => {
                    assert_eq!(*model, "stick");
                    assert_eq!(material_carrier(model), "paper");
                }
                _ if *model == "iron_ingot" => {}
                _ => assert_eq!(material_carrier(model), *model),
            }
        }
    }

    #[test]
    fn plain_steel_ingredients_do_not_inherit_iron_trim_material() {
        let mut affected = 0;
        for (path, model) in catalog::MATERIALS {
            if *model == "iron_ingot" {
                assert_eq!(material_carrier(model), "paper", "{path}");
                assert_eq!(
                    catalog::material_model(path, model),
                    "minecraft:item/iron_ingot"
                );
                affected += 1;
            }
        }
        assert_eq!(affected, 5);
    }

    #[test]
    fn banner_patterns_have_release_display_names() {
        let expected = [
            "Apostolic Cross",
            "Bowl",
            "Bull",
            "Chess",
            "Crusader Cross",
            "Dragon",
            "Eagle",
            "Horse",
            "Lily",
            "Lion on Hind Legs",
            "Lion on Four Legs",
            "Orthodox Cross",
            "Snake",
            "Sun",
            "Swords",
            "Tower",
            "Tree",
            "Two-Headed Eagle",
        ];
        assert_eq!(heraldry::PATTERN_ITEMS.len(), expected.len());
        for (path, motif) in heraldry::PATTERN_ITEMS.iter().zip(expected) {
            let pattern = path.strip_suffix("_pattern").unwrap();
            assert_eq!(
                banner_pattern_name(pattern),
                format!("{motif} Banner Pattern")
            );
        }
    }

    #[test]
    fn smithing_templates_describe_their_own_ingredients() {
        for (path, ingredient) in [
            ("darkening_template", "Black Dye"),
            ("gilding_template", "Golden and silver ingots"),
        ] {
            let components = smithing_template_components(path).unwrap();
            let Value::List(lines) = &components["minecraft:lore"] else {
                panic!("expected template lore");
            };
            assert_eq!(lines.len(), 4);
            assert_eq!(
                lines[1],
                map([
                    ("text", text("  Some types of armor from Epic Knights")),
                    ("color", text("blue")),
                    ("italic", Value::Byte(0)),
                ])
            );
            assert_eq!(
                lines[3],
                map([
                    ("text", text(ingredient)),
                    ("color", text("blue")),
                    ("italic", Value::Byte(0)),
                ])
            );
        }
        assert!(smithing_template_components("steel_ingot").is_none());
    }

    #[test]
    fn smithing_template_lore_headings_are_not_italic() {
        for path in ["darkening_template", "gilding_template"] {
            let components = smithing_template_components(path).unwrap();
            let Value::List(lines) = &components["minecraft:lore"] else {
                panic!("expected template lore");
            };
            for (index, heading) in [(0, "Applies to:"), (2, "Ingredients:")] {
                assert_eq!(
                    lines[index],
                    map([
                        ("text", text(heading)),
                        ("color", text("gray")),
                        ("italic", Value::Byte(0)),
                    ])
                );
            }
        }
    }

    #[test]
    fn release_stats() {
        let steel = catalog::TIERS.iter().find(|t| t.id == "steel").unwrap();
        let pike = catalog::WEAPONS.iter().find(|w| w.id == "pike").unwrap();
        assert!((pike.damage(*steel) - 6.418803).abs() < 0.00001);
        assert!((pike.speed(*steel) + 2.83).abs() < 0.00001);
        assert_eq!(pike.reach, 3.0);
        assert_eq!(pike.durability(*steel), 400);
        let shield = catalog::SHIELDS
            .iter()
            .find(|s| s.id == "rondache")
            .unwrap();
        assert_eq!(shield.durability(*steel), 900);
        let chest = catalog::ARMOR
            .iter()
            .find(|a| a.id == "knight_chestplate")
            .unwrap();
        assert_eq!(
            (chest.slot, chest.defense, chest.toughness, chest.durability),
            ("chest", 8.0, 1.25, 335)
        );
    }

    #[test]
    fn woolen_fabric_uses_inert_carrier_with_string_model() {
        let &(path, carrier) = catalog::MATERIALS
            .iter()
            .find(|(path, _)| *path == "woolen_fabric")
            .unwrap();
        assert_eq!(carrier, "paper");
        assert_eq!(
            catalog::material_model(path, carrier),
            "minecraft:item/string"
        );
        assert_eq!(
            catalog::material_model("steel_ingot", "iron_ingot"),
            "minecraft:item/iron_ingot"
        );
    }

    #[test]
    fn unique_equipment_ids() {
        let mut ids = HashSet::new();
        for tier in catalog::TIERS {
            for weapon in catalog::WEAPONS {
                assert!(ids.insert(format!("{}_{}", tier.id, weapon.id)));
            }
            for shield in catalog::SHIELDS {
                assert!(ids.insert(format!("{}_{}", tier.id, shield.id)));
            }
        }
        for armor in catalog::ARMOR {
            assert!(ids.insert(armor.id.to_owned()));
        }
        for (weapon, _) in catalog::SPECIAL_WEAPONS {
            assert!(ids.insert(weapon.id.to_owned()));
        }
        for (id, _) in catalog::MATERIALS {
            assert!(ids.insert((*id).to_owned()));
        }
        for id in catalog::DECORATIONS {
            assert!(ids.insert((*id).to_owned()));
        }
        for id in heraldry::PATTERN_ITEMS {
            assert!(ids.insert((*id).to_owned()));
        }
        for id in [
            "corruptedroundshield",
            "longbow",
            "heavy_crossbow",
            "medieval_bag",
        ] {
            assert!(ids.insert(id.to_owned()));
        }
    }

    #[test]
    fn melee_modifiers_use_release_ids_even_with_two_handed_penalty() {
        let id = "magistuarmory:iron_pike";
        let (weapon, tier) = weapon_profile(id).unwrap();
        for level in [0, weapon.two_handed] {
            let attributes = weapon_attributes(id, weapon, tier, level);
            let ids: Vec<_> = attributes
                .iter()
                .map(|attribute| {
                    let Value::Compound(fields) = attribute else {
                        panic!("attribute modifier");
                    };
                    fields["id"].clone()
                })
                .collect();
            assert_eq!(
                ids,
                vec![
                    text("minecraft:base_attack_damage"),
                    text("minecraft:base_attack_speed"),
                    text("magistuarmory:base_entity_interaction_range_id"),
                ]
            );
        }
    }

    #[test]
    fn zero_reach_modifier_survives_two_handed_penalty() {
        let id = "magistuarmory:iron_bastardsword";
        let (weapon, tier) = weapon_profile(id).unwrap();
        let expected = map([
            ("id", text("magistuarmory:base_entity_interaction_range_id")),
            ("type", text("minecraft:entity_interaction_range")),
            ("amount", Value::Double(0.0)),
            ("operation", text("add_value")),
            ("slot", text("mainhand")),
        ]);
        for level in [0, weapon.two_handed] {
            let attributes = weapon_attributes(id, weapon, tier, level);
            assert_eq!(attributes.len(), 3);
            assert!(attributes.contains(&expected));
        }
    }

    #[test]
    fn only_lances_replace_native_melee_wear() {
        let id = "magistuarmory:iron_chivalrylance";
        let (weapon, tier) = weapon_profile(id).unwrap();
        assert_eq!(
            weapon_components(id, weapon, tier)["minecraft:weapon"],
            map([("item_damage_per_attack", Value::Int(0))])
        );
        let id = "magistuarmory:iron_stylet";
        let (weapon, tier) = weapon_profile(id).unwrap();
        assert!(!weapon_components(id, weapon, tier).contains_key("minecraft:weapon"));
    }

    #[test]
    fn source_weight_threshold() {
        assert!(heavy_shield("magistuarmory:wood_pavese"));
        assert!(heavy_shield("magistuarmory:netherite_rondache"));
        assert!(!heavy_shield("magistuarmory:diamond_rondache"));
        assert!(!heavy_shield("magistuarmory:netherite_kiteshield"));
        assert!(!heavy_shield("other:wood_pavese"));
    }

    #[test]
    fn blocking_weapons_use_shield_break_sound() {
        let iron = catalog::TIERS[2];
        for profile in catalog::WEAPONS
            .iter()
            .chain(catalog::SPECIAL_WEAPONS.iter().map(|(profile, _)| profile))
        {
            let components = weapon_components(profile.id, *profile, iron);
            if profile.can_block {
                assert_eq!(
                    components.get("minecraft:break_sound"),
                    Some(&text("minecraft:item.shield.break")),
                    "{}",
                    profile.id
                );
            } else {
                assert!(
                    !components.contains_key("minecraft:break_sound"),
                    "{}",
                    profile.id
                );
            }
        }
    }

    #[test]
    fn shield_profiles_preserve_fractional_material_bonus_and_weight() {
        let (shield, tier) = shield_profile("magistuarmory:steel_rondache").unwrap();
        assert_eq!(shield.weight(tier), 8.5);
        assert_eq!(shield.max_block_damage(tier), 15.5);
        let (shield, tier) = shield_profile("magistuarmory:netherite_pavese").unwrap();
        assert_eq!(
            (shield.weight(tier), shield.max_block_damage(tier)),
            (14.0, 21.0)
        );
        assert!(heavy_shield("magistuarmory:netherite_pavese"));
        let (shield, tier) = shield_profile("magistuarmory:corruptedroundshield").unwrap();
        assert_eq!(
            (shield.weight(tier), shield.max_block_damage(tier)),
            (2.0, 4.0)
        );
        assert!(shield_profile("magistuarmory:fake_rondache").is_none());
    }

    #[test]
    fn shield_lore_orders_stats_and_marks_heavy_warning() {
        for (id, limit, weight, heavy) in [
            ("steel_rondache", "15.5", "8.5", false),
            ("wood_pavese", "17", "10", true),
        ] {
            let (shield, tier) = shield_profile(&format!("magistuarmory:{id}")).unwrap();
            let mut expected = vec![
                map([
                    ("text", text(format!("{limit} max damage block"))),
                    ("color", text("blue")),
                    ("italic", Value::Byte(0)),
                ]),
                map([
                    ("text", text(format!("{weight}kg weight"))),
                    ("color", text("blue")),
                    ("italic", Value::Byte(0)),
                ]),
            ];
            if heavy {
                expected.push(map([
                    ("text", text("Slow movement speed")),
                    ("color", text("red")),
                    ("italic", Value::Byte(0)),
                ]));
            }
            if id.ends_with("_pavese") {
                expected.push(map([
                    (
                        "text",
                        text("Press Shift+Right-click to place on the ground"),
                    ),
                    ("color", text("blue")),
                    ("italic", Value::Byte(0)),
                ]));
            }
            assert_eq!(
                shield_components(shield, tier)["minecraft:lore"],
                Value::List(expected)
            );
        }
    }

    #[test]
    fn occupied_offhand_applies_release_penalties_only_to_registered_weapons() {
        let (damage, speed) = two_handed_delta("magistuarmory:steel_pike", true);
        assert!((damage - (6.418803 * 14.0 / 18.0 - 6.418803)).abs() < 0.00001);
        assert!((speed - (1.17 * 14.0 / 20.0 - 1.17)).abs() < 0.00001);
        let (damage, speed) = two_handed_delta("magistuarmory:iron_bastardsword", true);
        assert_eq!(damage, 0.0);
        assert!(speed < 0.0);
        assert!(two_handed_delta("magistuarmory:club", true).1 < 0.0);
        assert_eq!(
            two_handed_delta("magistuarmory:steel_pike", false),
            (0.0, 0.0)
        );
        assert_eq!(
            two_handed_delta("magistuarmory:steel_stylet", true),
            (0.0, 0.0)
        );
        assert_eq!(
            two_handed_delta("magistuarmory:fake_pike", true),
            (0.0, 0.0)
        );
        assert_eq!(two_handed_delta("other:steel_pike", true), (0.0, 0.0));
    }

    #[test]
    fn weapon_stack_penalty_survives_save_and_restores_source_attributes() {
        let original = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "magistuarmory:steel_pike",
            "count": 1i32,
            "components": {
                "minecraft:damage": 13i32,
                "minecraft:custom_data": {"other_mod": "keep me"},
                "minecraft:custom_name": {"text": "Pike"},
                "minecraft:lore": [{"text": "Custom trait"}]
            }
        }))
        .unwrap();
        assert!(penalty_stack(&original, false).is_none());
        let penalized = penalty_stack(&original, true).unwrap();
        assert!(penalty_stack(&penalized, true).is_none());
        let restored = penalty_stack(&penalized, false).unwrap();
        assert!(penalty_stack(&restored, false).is_none());
        for (bytes, level) in [(&penalized, 2u8), (&restored, 0u8)] {
            let fields: HashMap<String, Value> = fastnbt::from_bytes(bytes).unwrap();
            let Value::Compound(components) = &fields["components"] else {
                panic!("components")
            };
            let Value::Compound(data) = &components["minecraft:custom_data"] else {
                panic!("data")
            };
            assert_eq!(data[PENALTY_KEY], Value::Int(i32::from(level)));
            assert_eq!(data["other_mod"], text("keep me"));
            assert_eq!(components["minecraft:damage"], Value::Int(13));
            assert_eq!(
                components["minecraft:custom_name"],
                map([("text", text("Pike"))])
            );
            let id = "magistuarmory:steel_pike";
            let (weapon, tier) = weapon_profile(id).unwrap();
            assert_eq!(
                components["minecraft:attribute_modifiers"],
                Value::List(weapon_attributes(id, weapon, tier, level))
            );
            let mut expected = vec![map([("text", text("Custom trait"))])];
            if level > 0 {
                expected.extend(PENALTY_LORE.map(penalty_lore_line));
            }
            assert_eq!(components["minecraft:lore"], Value::List(expected));
        }
    }

    #[test]
    fn penalty_preserves_inherited_weapon_lore() {
        let id = "magistuarmory:steel_pike";
        let original = fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1i32})).unwrap();
        let penalized = penalty_stack(&original, true).unwrap();
        let (weapon, tier) = weapon_profile(id).unwrap();
        let Value::List(mut expected) = weapon_lore(weapon, tier) else {
            panic!("weapon lore must be a list")
        };
        expected.extend(PENALTY_LORE.map(penalty_lore_line));
        let stack: HashMap<String, Value> = fastnbt::from_bytes(&penalized).unwrap();
        let Value::Compound(components) = &stack["components"] else {
            panic!("components")
        };
        assert_eq!(components["minecraft:lore"], Value::List(expected));

        let restored = penalty_stack(&penalized, false).unwrap();
        let stack: HashMap<String, Value> = fastnbt::from_bytes(&restored).unwrap();
        let Value::Compound(components) = &stack["components"] else {
            panic!("components")
        };
        assert!(!components.contains_key("minecraft:lore"));
    }

    #[test]
    fn penalty_lore_preserves_custom_lines_and_does_not_duplicate_warnings() {
        let custom = map([("text", text("My pike")), ("color", text("gold"))]);
        let mut components =
            HashMap::from([("minecraft:lore".into(), Value::List(vec![custom.clone()]))]);
        sync_penalty_lore(&mut components, true);
        let active = components.clone();
        sync_penalty_lore(&mut components, true);
        assert_eq!(components, active);
        sync_penalty_lore(&mut components, false);
        assert_eq!(components["minecraft:lore"], Value::List(vec![custom]));
        let mut plain =
            HashMap::from([("minecraft:lore".into(), Value::List(vec![text("plain")]))]);
        sync_penalty_lore(&mut plain, true);
        sync_penalty_lore(&mut plain, false);
        assert_eq!(
            plain["minecraft:lore"],
            Value::List(vec![map([("text", text("plain"))])])
        );
    }

    #[test]
    fn penalty_stack_ignores_unrelated_items_and_malformed_markers() {
        for id in [
            "minecraft:iron_sword",
            "magistuarmory:steel_stylet",
            "magistuarmory:fake_pike",
        ] {
            let bytes = fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1i32})).unwrap();
            assert!(penalty_stack(&bytes, true).is_none());
        }
        let malformed = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "magistuarmory:steel_pike",
            "count": 1i32,
            "components": {"minecraft:custom_data": {"magistuarmory:two_handed_penalty": "broken"}}
        }))
        .unwrap();
        assert!(penalty_stack(&malformed, true).is_none());
    }

    #[test]
    fn mob_penalty_scan_updates_only_actual_held_medieval_weapons() {
        let pike = Some("magistuarmory:steel_pike");
        let shield = Some("magistuarmory:iron_buckler");
        assert_eq!(mob_penalty_hands(pike, shield), [true, false]);
        assert_eq!(mob_penalty_hands(pike, pike), [true, true]);
        assert_eq!(mob_penalty_hands(None, pike), [false, true]);
        assert_eq!(
            mob_penalty_hands(Some("minecraft:iron_sword"), shield),
            [false, false]
        );
    }

    #[test]
    fn jousting_effect_requires_correct_equipment_slot() {
        assert!(jousting_armor(39, "magistuarmory:stechhelm"));
        assert!(jousting_armor(36, "magistuarmory:jousting_boots"));
        assert!(!jousting_armor(0, "magistuarmory:jousting_boots"));
        assert!(!jousting_armor(38, "magistuarmory:knight_chestplate"));
        assert!(!jousting_armor(39, "other:stechhelm"));
    }

    #[test]
    fn heavy_shield_penalty_checks_either_actual_hand() {
        let heavy = "magistuarmory:wood_pavese";
        let light = "magistuarmory:diamond_rondache";
        assert!(holding_heavy_shield(Some(heavy), None));
        assert!(holding_heavy_shield(None, Some(heavy)));
        assert!(holding_heavy_shield(Some(light), Some(heavy)));
        assert!(!holding_heavy_shield(Some(light), Some("minecraft:shield")));
        assert!(!holding_heavy_shield(None, None));
    }

    #[test]
    fn living_jousting_armor_uses_the_actual_worn_slot() {
        let empty = "minecraft:air";
        for (index, item) in [
            "magistuarmory:stechhelm",
            "magistuarmory:jousting_chestplate",
            "magistuarmory:jousting_leggings",
            "magistuarmory:jousting_boots",
        ]
        .into_iter()
        .enumerate()
        {
            let mut armor = [empty; 4];
            armor[index] = item;
            assert!(wearing_jousting_armor(&armor.map(str::to_owned)));
            armor.swap(index, (index + 1) % 4);
            assert!(!wearing_jousting_armor(&armor.map(str::to_owned)));
        }
        assert!(!wearing_jousting_armor(&[empty; 4].map(str::to_owned)));
    }

    #[test]
    fn armor_equip_sounds_and_assets_match_release() {
        // ArmorTypes.java assigns chain sound to both chainmail sets, but
        // distinguishes normal and rusted Norman helmets.
        let mut chain = 0;
        let mut leather = 0;
        for armor in catalog::ARMOR {
            if armor.carrier.starts_with("leather_") {
                continue;
            }
            let components = armor_components(armor);
            if let Some(Value::Compound(equip)) = components.get("minecraft:equippable") {
                assert_eq!(equip["slot"], text(armor.slot));
                assert_eq!(
                    equip["asset_id"],
                    text(format!("magistuarmory:{}", armor_asset(armor.id)))
                );
                match &equip["equip_sound"] {
                    Value::String(sound) if sound == "minecraft:item.armor.equip_chain" => {
                        chain += 1
                    }
                    Value::String(sound) if sound == "minecraft:item.armor.equip_leather" => {
                        leather += 1
                    }
                    Value::String(sound)
                        if matches!(
                            sound.as_str(),
                            "minecraft:item.armor.equip_iron" | "minecraft:item.armor.equip_gold"
                        ) => {}
                    other => panic!("unexpected sound: {other:?}"),
                }
            }
        }
        assert_eq!((chain, leather), (24, 1));
        for (id, expected) in [
            ("chainmail_helmet", Some("minecraft:item.armor.equip_chain")),
            (
                "rustedchainmail_helmet",
                Some("minecraft:item.armor.equip_chain"),
            ),
            ("norman_helmet", None),
            (
                "rustednorman_helmet",
                Some("minecraft:item.armor.equip_chain"),
            ),
            ("face_helmet", Some("minecraft:item.armor.equip_chain")),
            (
                "brigandine_chestplate",
                Some("minecraft:item.armor.equip_leather"),
            ),
            ("gambeson_chestplate", None),
            ("crown_decoration", None),
        ] {
            assert_eq!(armor_equip_sound(id), expected, "{id}");
        }
    }

    #[test]
    fn rusted_chainmail_uses_release_chain_equip_sound_in_every_slot() {
        for (id, slot) in [
            ("rustedchainmail_helmet", "head"),
            ("rustedchainmail_chestplate", "chest"),
            ("rustedchainmail_leggings", "legs"),
            ("rustedchainmail_boots", "feet"),
        ] {
            let armor = catalog::ARMOR.iter().find(|armor| armor.id == id).unwrap();
            let components = armor_components(armor);
            assert_eq!(
                components["minecraft:equippable"],
                map([
                    ("slot", text(slot)),
                    ("equip_sound", text("minecraft:item.armor.equip_chain")),
                    ("asset_id", text("magistuarmory:rustedchainmail")),
                ]),
                "{id}"
            );
        }
    }

    #[test]
    fn leather_model_armor_does_not_inherit_vanilla_cold_protection() {
        let mut changed = 0;
        for armor in catalog::ARMOR {
            if armor.carrier.starts_with("leather_") {
                changed += 1;
                assert_eq!(
                    armor_carrier(armor),
                    armor.carrier.replace("leather_", "iron_")
                );
                let components = armor_components(armor);
                assert_eq!(
                    components["minecraft:equippable"],
                    map([
                        ("slot", text(armor.slot)),
                        ("equip_sound", text("minecraft:item.armor.equip_leather")),
                        (
                            "asset_id",
                            text(format!("magistuarmory:{}", armor_asset(armor.id)))
                        ),
                    ])
                );
                assert!(components.contains_key("minecraft:dyed_color"));
            } else {
                assert_eq!(armor_carrier(armor), armor.carrier);
            }
        }
        assert_eq!(changed, 5);
    }

    #[test]
    fn only_source_dyeable_armor_has_default_color() {
        assert_eq!(armor_color("coif"), Some(-4280691));
        assert_eq!(armor_color("stechhelm"), Some(0xf5f5f5));
        assert_eq!(armor_color("crown_decoration"), Some(5013401));
        assert_eq!(armor_color("armet"), None);
        assert_eq!(armor_color("knight_boots"), None);
    }
}

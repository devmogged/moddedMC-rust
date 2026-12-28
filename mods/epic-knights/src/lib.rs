//! Independent implementation of the equipment stat rules in release 10.18.
mod catalog;
mod combat;
mod config;
mod heraldry;
mod loot;
mod mob_equipment;
mod pavise;
mod release_tool_properties;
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
    match path {
        "wood" => return "Wooden".into(),
        "gold" => return "Golden".into(),
        _ => {}
    }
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
    // Release 10.18 en_us.json uses set names and piece names independent of the IDs.
    match path {
        "stechhelm" => "Frog-Mouth Helm".into(),
        "minicrown_decoration" => "Minicrown".into(),
        "ceremonialarmet" => "Ceremonial Armet".into(),
        "chainmail_boots" => "Boots".into(),
        "chainmail_helmet" => "Chainmail Helm".into(),
        "maximilian_helmet" => "Maximilian Helm".into(),
        "rustedchainmail_helmet" => "Rusted Chainmail Helm".into(),
        "coif" => "Quilted Coif".into(),
        "cuirassier_chestplate" => "Cuirass".into(),
        "cuirassier_helmet" => "Burgonet".into(),
        "cuirassier_leggings" => "Cuirassier Pantyhose".into(),
        "gambeson_chestplate" => "Gambeson".into(),
        "brigandine_chestplate" => "Brigandine".into(),
        "halfarmor_chestplate" => "Half-Armor".into(),
        "kettlehat" => "Kettle Hat".into(),
        "rustedbarbute" => "Rusted Barbute".into(),
        "rustedchainmail_boots" => "Shabby Boots".into(),
        "rustedcrusader_boots" => "Shabby Crusader Boots".into(),
        "rustedgreathelm" => "Rusted Greathelm".into(),
        "rustedhalfarmor_chestplate" => "Rusted Half-Armor".into(),
        "rustedkettlehat" => "Rusted Kettle Hat".into(),
        "rustednorman_helmet" => "Rusted Norman Helmet".into(),
        _ => {
            let Some((set, part)) = path.rsplit_once('_') else {
                return label(path);
            };
            let set = match set {
                "ceremonial" => "Ceremonial Knight".into(),
                "kastenbrust" => "Kasten-brust".into(),
                "platemail" => "Reinforced Chainmail".into(),
                "rustedchainmail" => "Rusted Chainmail".into(),
                "rustedcrusader" => "Rusted Crusader".into(),
                "wingedhussar" => "Winged Hussar".into(),
                "xivcenturyknight" => "XIV Century Knight".into(),
                _ => label(set),
            };
            let piece = match part {
                "chestplate" => "Armor".into(),
                _ => label(part),
            };
            format!("{set} {piece}")
        }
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
    mut components: HashMap<String, Value>,
) -> Result<(), RegistrationError> {
    let id = format!("magistuarmory:{path}");
    let model = format!("minecraft:item/{model_item}");
    let carrier = format!("minecraft:{carrier}");
    components.insert(
        "minecraft:item_name".into(),
        map([("translate", text(format!("item.magistuarmory.{path}")))]),
    );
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
    if !matches!(path, "darkening_template" | "gilding_template") {
        return None;
    }
    let detail = |key| {
        map([
            ("text", text(" ")),
            ("color", text("blue")),
            ("italic", Value::Byte(0)),
            (
                "extra",
                Value::List(vec![map([(
                    "translate",
                    text(format!("magistuarmory.{path}.{key}")),
                )])]),
            ),
        ])
    };
    let heading = |key| {
        map([
            ("translate", text(key)),
            ("color", text("gray")),
            ("italic", Value::Byte(0)),
        ])
    };
    Some(HashMap::from([(
        "minecraft:lore".into(),
        Value::List(vec![
            heading("item.minecraft.smithing_template"),
            equipment_lore_line("", "gray"),
            heading("item.minecraft.smithing_template.applies_to"),
            detail("applies_to"),
            heading("item.minecraft.smithing_template.ingredients"),
            detail("ingredients"),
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

fn translated_lore(key: &str, color: &str, italic: bool, argument: Option<String>) -> Value {
    let mut fields = HashMap::from([
        ("translate".into(), text(format!("magistuarmory.{key}"))),
        ("color".into(), text(color)),
        ("italic".into(), Value::Byte(i8::from(italic))),
    ]);
    if let Some(value) = argument {
        fields.insert(
            "with".into(),
            Value::List(vec![map([("text", text(value))])]),
        );
    }
    Value::Compound(fields)
}

fn blue_trait(key: &str, value: Option<String>) -> Value {
    translated_lore(key, "blue", false, value)
}

// The release passes Float arguments to translatable components, including
// the trailing decimal on whole values.
fn tooltip_number(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

fn weapon_lore(profile: catalog::Weapon, tier: catalog::Tier) -> Value {
    let mut lines = Vec::new();
    // MedievalWeaponItem.java:129-152 (10.18): silver is green; the
    // remaining traits are blue and special abilities precede piercing.
    // LanceItem.java:239-247 (10.18): lance instructions precede melee traits.
    if profile.id == "chivalrylance" {
        for key in ["lance.rideronly", "lance.leftclick", "lance.bonusdamage"] {
            lines.push(blue_trait(key, None));
        }
    }
    if tier.id == "silver" {
        lines.push(translated_lore(
            "silvertools.hurt",
            "green",
            false,
            Some(tooltip_number(profile.silver_damage(tier))),
        ));
    }
    if profile.flamebladed {
        lines.push(blue_trait("flamebladed.hurt", None));
    }
    if profile.halberd {
        lines.push(blue_trait("halberd.hurt", None));
    }
    if profile.armor_piercing > 0 {
        lines.push(blue_trait(
            "armorpiercing",
            Some(profile.armor_piercing.to_string()),
        ));
    }
    if config::general().targeting_bonus(profile) > 0.0 {
        lines.push(blue_trait(
            "bonusattackreach",
            Some(tooltip_number(profile.reach)),
        ));
    }
    if profile.two_handed == 1 {
        lines.push(blue_trait("twohandedi", None));
    } else if profile.two_handed == 2 {
        lines.push(blue_trait("twohandedii", None));
    }
    if profile.can_block {
        lines.push(blue_trait(
            "maxdamageblock",
            Some(tooltip_number(profile.block_limit)),
        ));
    }
    lines.push(blue_trait("kgweight", Some(tooltip_number(profile.weight))));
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
    let mut lines = vec![
        blue_trait(
            "maxdamageblock",
            Some(tooltip_number(profile.max_block_damage(tier))),
        ),
        blue_trait("kgweight", Some(tooltip_number(profile.weight(tier)))),
    ];
    if profile.weight(tier) >= 10.0 {
        lines.push(penalty_lore_line("slowmovementspeed"));
    }
    if profile.id == "pavese" {
        lines.push(blue_trait("canbeplacedonground", None));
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

const PENALTY_KEY: &str = "magistuarmory:two_handed_penalty";
const PENALTY_LORE: [&str; 2] = ["twohandedpenalty_1", "twohandedpenalty_2"];

fn penalty_lore_line(key: &str) -> Value {
    translated_lore(key, "red", false, None)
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
        "Attack speed or/and damage reduced due to ",
        "single-handed use of two-handed weapon",
        "Reduced attack speed and/or damage",
        "Two-handed weapon used with one hand",
    ]
    .map(|line| equipment_lore_line(line, "red"));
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
fn contains_penalty_key(bytes: &[u8]) -> bool {
    let needle = PENALTY_KEY.as_bytes();
    bytes.windows(needle.len()).any(|w| w == needle)
}

fn penalty_stack(before: &[u8], occupied_offhand: bool) -> Option<Vec<u8>> {
    // Fast-path: when offhand is empty (target penalty level 0) and the raw NBT
    // does not even mention PENALTY_KEY, the stack already has penalty 0.
    if !occupied_offhand && !contains_penalty_key(before) {
        return None;
    }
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

fn sync_penalties(
    world: World<'_>,
    player: entities::Entity<'_>,
    selected_slot: Option<u32>,
    main_id: Option<&str>,
    offhand_id: Option<&str>,
) {
    let Some(transactions) = TRANSACTIONS.get() else {
        return;
    };
    let occupied = offhand_id.is_some();
    let mut changes = Vec::new();
    for slot in 0..36 {
        let weapon = if Some(slot) == selected_slot {
            main_id.and_then(weapon_profile)
        } else {
            player
                .player_inventory_item(slot)
                .and_then(|id| weapon_profile(&id))
        };
        let Some((weapon, _)) = weapon else {
            continue;
        };
        let Some(before) = player.player_inventory_stack(slot) else {
            continue;
        };
        if weapon.two_handed == 0 && !contains_penalty_key(&before) {
            continue;
        }
        if let Some(after) = penalty_stack(&before, occupied) {
            changes.push((slot, before, after));
        }
    }
    let offhand_is_weapon = offhand_id.is_some_and(|id| weapon_profile(id).is_some());
    if changes.is_empty() && !offhand_is_weapon {
        return;
    }
    let offhand = player.player_inventory_stack(40).unwrap_or_default();
    let after = offhand_is_weapon
        .then(|| penalty_stack(&offhand, occupied))
        .flatten();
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
    let mut components = crate::release_tool_properties::native_armor_components(
        [
            &id,
            armor.slot,
            armor.equip_sound,
            &format!("magistuarmory:{}", armor_asset(armor.id)),
        ],
        [
            f64::from(armor.defense),
            f64::from(armor.toughness),
            f64::from(armor.knockback),
        ],
        [armor.durability, armor.enchant],
        Vec::new(),
        |attribute, amount, modifier| {
            if attribute == "knockback_resistance" {
                // The 26.1.2 tooltip shows a percentage. Preserve the original
                // additive modifier while overriding only its 26.3 display text.
                let percent = format!("{:.2}", (amount as f32) * 100.0);
                let value = map([
                    ("translate", text("attribute.modifier.plus.1")),
                    ("color", text("blue")),
                    (
                        "with",
                        Value::List(vec![
                            map([(
                                "text",
                                text(percent.trim_end_matches('0').trim_end_matches('.')),
                            )]),
                            map([("translate", text("attribute.name.knockback_resistance"))]),
                        ]),
                    ),
                ]);
                modifier.insert(
                    "display".into(),
                    map([("type", text("override")), ("value", value)]),
                );
            }
        },
    );
    components.insert(
        "minecraft:repairable".into(),
        map([("items", text(armor.repair))]),
    );
    let dye_color = armor_color(armor.id);
    if let Some(color) = dye_color {
        components.insert("minecraft:dyed_color".into(), Value::Int(color));
        // 10.18 adds the equipment hints before vanilla's dye information.
        components.insert(
            "minecraft:custom_data".into(),
            map([("moddedmc:lore_before_dye", Value::Byte(1))]),
        );
    }
    // JoustingItem.java:38-41 overrides the dyeable armor tooltip entirely.
    if (36..=39).any(|slot| jousting_armor(slot, &id)) {
        components.insert(
            "minecraft:lore".into(),
            Value::List(vec![penalty_lore_line("slowmovementspeed")]),
        );
    } else if dye_color.is_some() {
        // DyeableMedievalArmorItem.java:38-41; en_us.json:424 (10.18).
        let mut lore = vec![translated_lore(
            "dyeable_armor.description",
            "blue",
            true,
            None,
        )];
        // DyeableWearableArmorDecorationItem.java:61-65 appends the slot hint
        // after the inherited dyeability hint; ModItems.java:260-261 selects helmets.
        if matches!(armor.id, "crown_decoration" | "flowercrown_decoration") {
            lore.push(translated_lore(
                "armor_decoration.helmet.description",
                "blue",
                true,
                None,
            ));
        }
        components.insert("minecraft:lore".into(), Value::List(lore));
    }
    components
}

fn standalone_decoration_components(path: &str) -> HashMap<String, Value> {
    let mut components = HashMap::from([("minecraft:max_stack_size".into(), Value::Int(1))]);
    // DyeableArmorDecorationItem only writes a component after dyeing.
    // The item model supplies its original color while the stack is untouched.
    // ArmorDecorationItem.java:99-104 and en_us.json:425-426 (10.18).
    let hint = match heraldry::decoration_slot(path) {
        Some("head") => "armor_decoration.helmet.description",
        Some("chest") => "armor_decoration.chestplate.description",
        _ => return components,
    };
    components.insert(
        "minecraft:lore".into(),
        Value::List(vec![translated_lore(hint, "blue", true, None)]),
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
            Value::List(vec![translated_lore(
                "medieval_bag.rightclick",
                "blue",
                true,
                None,
            )]),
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

static HAS_ACTIVE_ITEM_PLAYERS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static ACTIVE_ITEM_PLAYERS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<(usize, i32)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

fn sync_active_item_player(world: World<'_>, id: i32, has_mod_item: bool) -> bool {
    if !has_mod_item && !HAS_ACTIVE_ITEM_PLAYERS.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    let key = (world.id(), id);
    let mut active = ACTIVE_ITEM_PLAYERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if has_mod_item {
        active.insert(key);
        HAS_ACTIVE_ITEM_PLAYERS.store(true, std::sync::atomic::Ordering::Relaxed);
        true
    } else {
        let was_active = active.remove(&key);
        if active.is_empty() {
            HAS_ACTIVE_ITEM_PLAYERS.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        was_active
    }
}

fn tick(world: World<'_>, _now: u64, events: &[ContentEvent]) {
    pavise::tick(world, events);
    combat::expire_lance_clicks(world);
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            let has_mod_item = player.player_has_item_prefix("magistuarmory:") != Some(false);
            if !sync_active_item_player(world, id, has_mod_item) {
                return;
            }
            let selected_slot = player.player_selected_slot();
            let main = selected_slot.and_then(|slot| player.player_inventory_item(slot));
            let offhand = player.player_inventory_item(40);
            let heavy = holding_heavy_shield(main.as_deref(), offhand.as_deref());
            sync_penalties(
                world,
                player,
                selected_slot,
                main.as_deref(),
                offhand.as_deref(),
            );
            combat::sync_lance(world, player, selected_slot, main.as_deref());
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
            moddedmc_api::abi::ENTITY_HANGING
                | moddedmc_api::abi::ENTITY_PUSH_IGNORED
                | moddedmc_api::abi::ENTITY_NON_LIVING
                | moddedmc_api::abi::ENTITY_IS_PLAYER
                | moddedmc_api::abi::ENTITY_NO_MOD_EQUIPMENT,
        ) {
            entities.with_entity(world, id, |entity| {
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
            });
        }
    }
}
impl Mod for EpicKnights {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let resources = moddedmc_api::resources::require()?;
        resources.require_pack_item_filter()?;
        resources.require_packaged_mod_presence()?;
        config::load(
            ["bettercombat", "epicfight"]
                .iter()
                .any(|id| resources.packaged_mod_present(id) == Some(true)),
        );
        moddedmc_api::stacks::require()?
            .require_extension(moddedmc_api::stacks::StacksExtension::Component)?;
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
            register_equipment_with_model(
                reg,
                path,
                &label(path),
                material_carrier(carrier),
                catalog::material_model(path, carrier),
                HashMap::new(),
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
mod tests {
    use super::*;

    #[test]
    fn penalty_translates_old_warnings_without_touching_custom_lore() {
        let custom = equipment_lore_line("Two-handed weapon used with one hand", "gold");
        let key = "minecraft:lore";
        let mut components = HashMap::from([(
            key.into(),
            Value::List(vec![
                custom.clone(),
                equipment_lore_line("Attack speed or/and damage reduced due to ", "red"),
                equipment_lore_line("single-handed use of two-handed weapon", "red"),
            ]),
        )]);
        sync_penalty_lore(&mut components, true);
        sync_penalty_lore(&mut components, true);
        assert_eq!(
            components[key],
            Value::List(vec![
                custom.clone(),
                penalty_lore_line("twohandedpenalty_1"),
                penalty_lore_line("twohandedpenalty_2"),
            ])
        );
        sync_penalty_lore(&mut components, false);
        assert_eq!(components[key], Value::List(vec![custom]));
    }
}

#[cfg(test)]
mod native_armor_tests {
    use super::*;

    fn previous_components(armor: &catalog::Armor) -> HashMap<String, Value> {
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
            let mut modifier = HashMap::from([
                ("id".into(), text(modifier_id)),
                ("type".into(), text(format!("minecraft:{attribute}"))),
                ("amount".into(), Value::Double(f64::from(amount))),
                ("operation".into(), text("add_value")),
                ("slot".into(), text(armor.slot)),
            ]);
            if attribute == "knockback_resistance" {
                // The 26.1.2 tooltip shows a percentage. Preserve the original
                // additive modifier while overriding only its 26.3 display text.
                let percent = format!("{:.2}", amount * 100.0);
                let value = map([
                    ("translate", text("attribute.modifier.plus.1")),
                    ("color", text("blue")),
                    (
                        "with",
                        Value::List(vec![
                            map([(
                                "text",
                                text(percent.trim_end_matches('0').trim_end_matches('.')),
                            )]),
                            map([("translate", text("attribute.name.knockback_resistance"))]),
                        ]),
                    ),
                ]);
                modifier.insert(
                    "display".into(),
                    map([("type", text("override")), ("value", value)]),
                );
            }
            Value::Compound(modifier)
        })
        .collect();
        let mut components =
            equipment_components(armor.durability, armor.enchant, armor.repair, attributes);
        components.insert(
            "minecraft:equippable".into(),
            map([
                ("slot", text(armor.slot)),
                // The released material cue is independent of the vanilla carrier.
                ("equip_sound", text(armor.equip_sound)),
                (
                    "asset_id",
                    text(format!("magistuarmory:{}", armor_asset(armor.id))),
                ),
            ]),
        );
        let dye_color = armor_color(armor.id);
        if let Some(color) = dye_color {
            components.insert("minecraft:dyed_color".into(), Value::Int(color));
            // 10.18 adds the equipment hints before vanilla's dye information.
            components.insert(
                "minecraft:custom_data".into(),
                map([("moddedmc:lore_before_dye", Value::Byte(1))]),
            );
        }
        // JoustingItem.java:38-41 overrides the dyeable armor tooltip entirely.
        if (36..=39).any(|slot| jousting_armor(slot, &id)) {
            components.insert(
                "minecraft:lore".into(),
                Value::List(vec![penalty_lore_line("slowmovementspeed")]),
            );
        } else if dye_color.is_some() {
            // DyeableMedievalArmorItem.java:38-41; en_us.json:424 (10.18).
            let mut lore = vec![translated_lore(
                "dyeable_armor.description",
                "blue",
                true,
                None,
            )];
            // DyeableWearableArmorDecorationItem.java:61-65 appends the slot hint
            // after the inherited dyeability hint; ModItems.java:260-261 selects helmets.
            if matches!(armor.id, "crown_decoration" | "flowercrown_decoration") {
                lore.push(translated_lore(
                    "armor_decoration.helmet.description",
                    "blue",
                    true,
                    None,
                ));
            }
            components.insert("minecraft:lore".into(), Value::List(lore));
        }
        components
    }

    #[test]
    fn generated_native_armor_components_preserve_epic_piece_defaults_and_configured_overrides() {
        for armor in catalog::ARMOR {
            let configured = config::armor(*armor);
            for profile in [
                configured,
                catalog::Armor {
                    defense: 0.0,
                    toughness: 0.0,
                    knockback: 0.0,
                    ..configured
                },
                catalog::Armor {
                    durability: 479,
                    defense: 7.25,
                    toughness: 0.6,
                    knockback: 0.13,
                    enchant: 14,
                    ..configured
                },
            ] {
                let actual = armor_components(&profile);
                let previous = previous_components(&profile);
                let actual = fastnbt::to_bytes(&Value::Compound(actual)).unwrap();
                let previous = fastnbt::to_bytes(&Value::Compound(previous)).unwrap();
                assert_eq!(
                    fastnbt::from_bytes::<Value>(&actual).unwrap(),
                    fastnbt::from_bytes::<Value>(&previous).unwrap(),
                    "{}",
                    armor.id,
                );
            }
        }
        let invalid = catalog::Armor {
            slot: "unknown",
            defense: 0.0,
            toughness: 0.0,
            knockback: 0.0,
            ..catalog::ARMOR[0]
        };
        assert!(std::panic::catch_unwind(|| armor_components(&invalid)).is_err());
        assert!(std::panic::catch_unwind(|| previous_components(&invalid)).is_err());
    }
}

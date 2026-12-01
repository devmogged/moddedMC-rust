//! Independent implementation of the equipment stat rules in release 10.18.
mod catalog;
mod loot;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Content, ContentEvent, World},
    entities::{self, Entities, EntitiesExtension},
    items::{self, Item, ItemDefaults, Items},
    mobs::{self, AttributeModifiers, AttributeOperation},
};
use std::{collections::HashMap, sync::OnceLock};

static ITEMS: OnceLock<Items> = OnceLock::new();
static DEFAULTS: OnceLock<ItemDefaults> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static ATTRIBUTES: OnceLock<AttributeModifiers> = OnceLock::new();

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
    map([
        ("id", text(format!("{id}/{attribute}"))),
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
fn register_equipment(
    reg: &mut Registry<'_>,
    path: &str,
    name: &str,
    carrier: &str,
    components: HashMap<String, Value>,
) -> Result<(), RegistrationError> {
    let id = format!("magistuarmory:{path}");
    let model = format!("minecraft:item/{carrier}");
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
fn weapon(
    reg: &mut Registry<'_>,
    path: &str,
    name: &str,
    tier: catalog::Tier,
    profile: catalog::Weapon,
) -> Result<(), RegistrationError> {
    let id = format!("magistuarmory:{path}");
    let attributes = [
        ("attack_damage", profile.damage(tier)),
        ("attack_speed", profile.speed(tier)),
        ("entity_interaction_range", profile.reach),
    ]
    .into_iter()
    .filter(|(_, amount)| *amount != 0.0)
    .map(|(attribute, amount)| modifier(&id, attribute, amount, "mainhand"))
    .collect();
    let components = equipment_components(
        profile.durability(tier),
        tier.enchant,
        tier.repair,
        attributes,
    );
    register_equipment(reg, path, name, tier.sword, components)
}
fn shield(
    reg: &mut Registry<'_>,
    path: &str,
    name: &str,
    tier: catalog::Tier,
    profile: catalog::Shield,
) -> Result<(), RegistrationError> {
    // Stock shield blocking is retained; source-specific overflow and durability-on-block
    // need host combat callbacks with the blocked damage and held stack.
    let components = equipment_components(profile.durability(tier), 1, tier.repair, Vec::new());
    register_equipment(reg, path, name, "shield", components)
}
fn heavy_shield(item: &str) -> bool {
    let Some(path) = item.strip_prefix("magistuarmory:") else {
        return false;
    };
    let Some((tier, kind)) = path.split_once('_') else {
        return false;
    };
    // Source weight = shield family weight + material attack bonus. Every pavise
    // starts at 10, and the netherite rondache is the only other family reaching 10.
    catalog::TIERS.iter().any(|t| t.id == tier)
        && (kind == "pavese" || (tier == "netherite" && kind == "rondache"))
}

// Release 10.18 distinguishes the speed-only penalty (level 1) from
// the damage and speed penalty (level 2).
fn two_handed_level(kind: &str) -> u8 {
    match kind {
        "pike" | "ahlspiess" | "claymore" | "zweihander" | "flamebladedsword"
        | "concavehalberd" => 2,
        "ranseur"
        | "bastardsword"
        | "estoc"
        | "lochaberaxe"
        | "lucernhammer"
        | "guisarme"
        | "noble_sword"
        | "rusted_bastardsword"
        | "club" => 1,
        _ => 0,
    }
}

fn two_handed_delta(item: &str, occupied_offhand: bool) -> (f64, f64) {
    if !occupied_offhand {
        return (0.0, 0.0);
    }
    let Some(path) = item.strip_prefix("magistuarmory:") else {
        return (0.0, 0.0);
    };
    let profile = catalog::SPECIAL_WEAPONS
        .iter()
        .find(|(weapon, _)| weapon.id == path)
        .map(|(weapon, tier)| (*weapon, catalog::TIERS[*tier]))
        .or_else(|| {
            let (material, kind) = path.split_once('_')?;
            let tier = catalog::TIERS.iter().find(|tier| tier.id == material)?;
            let weapon = catalog::WEAPONS.iter().find(|weapon| weapon.id == kind)?;
            Some((*weapon, *tier))
        });
    let Some((weapon, tier)) = profile else {
        return (0.0, 0.0);
    };
    let level = two_handed_level(weapon.id);
    if level == 0 {
        return (0.0, 0.0);
    }
    let damage = weapon.damage(tier);
    let speed = weapon.speed(tier);
    let level = f32::from(level);
    let damage_delta = if level > 1.0 {
        14.0 * damage / (3.0 * level + 12.0) - damage
    } else {
        0.0
    };
    let speed_delta = 14.0 * (speed + 4.0) / (5.0 * level + 10.0) - 4.0 - speed;
    (f64::from(damage_delta), f64::from(speed_delta))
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

fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let Some(entities) = ENTITIES.get() else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            let main = player
                .player_selected_slot()
                .and_then(|slot| player.player_inventory_item(slot));
            let offhand = player.player_inventory_item(40);
            let heavy = main.as_deref().is_some_and(heavy_shield)
                || offhand.as_deref().is_some_and(heavy_shield);
            if let Some(attributes) = ATTRIBUTES.get() {
                let (damage, speed) =
                    two_handed_delta(main.as_deref().unwrap_or(""), offhand.is_some());
                for (attribute, id, delta) in [
                    (
                        "minecraft:attack_damage",
                        "magistuarmory:two_handed_damage",
                        damage,
                    ),
                    (
                        "minecraft:attack_speed",
                        "magistuarmory:two_handed_speed",
                        speed,
                    ),
                ] {
                    if delta == 0.0 {
                        attributes.remove(player, attribute, id);
                    } else {
                        attributes.set(
                            player,
                            attribute,
                            id,
                            delta,
                            AttributeOperation::AddValue,
                            false,
                        );
                    }
                }
            }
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
}
impl Mod for EpicKnights {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        moddedmc_api::container_loot::require()?.require_tables()?;
        let _ = ITEMS.set(items::require()?);
        let _ = DEFAULTS.set(items::require_defaults()?);
        let _ = ATTRIBUTES.set(mobs::require_attribute_modifiers()?);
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
        let _ = CONTENT.set(content::require()?);
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        moddedmc_api::container_loot::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register_tables(reg, loot::tables)?;
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_tick(reg, tick)?;
        let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (path, carrier) in catalog::MATERIALS {
            items.add_item(
                reg,
                &Item {
                    id: &format!("magistuarmory:{path}"),
                    display_name: &label(path),
                    carrier: &format!("minecraft:{carrier}"),
                    model: &format!("minecraft:item/{carrier}"),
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
            let id = format!("magistuarmory:{}", armor.id);
            let attributes = [
                ("armor", armor.defense),
                ("armor_toughness", armor.toughness),
                ("knockback_resistance", armor.knockback),
            ]
            .into_iter()
            .filter(|(_, amount)| *amount != 0.0)
            .map(|(attribute, amount)| modifier(&id, attribute, amount, armor.slot))
            .collect();
            let mut components =
                equipment_components(armor.durability, armor.enchant, armor.repair, attributes);
            if let Some(color) = armor_color(armor.id) {
                components.insert("minecraft:dyed_color".into(), Value::Int(color));
            }
            register_equipment(reg, armor.id, &label(armor.id), armor.carrier, components)?;
        }
        for path in catalog::DECORATIONS {
            register_equipment(
                reg,
                path,
                &label(path),
                "paper",
                HashMap::from([("minecraft:max_stack_size".into(), Value::Int(1))]),
            )?;
        }
        // Range charging/speed and lance collision remain vanilla until the appropriate generic hooks exist.
        for (path, carrier, durability) in
            [("longbow", "bow", 420), ("heavy_crossbow", "crossbow", 500)]
        {
            let mut components =
                equipment_components(durability, 1, "minecraft:string", Vec::new());
            components.remove("minecraft:repairable");
            register_equipment(reg, path, &label(path), carrier, components)?;
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(EpicKnights);

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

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
        for id in ["corruptedroundshield", "longbow", "heavy_crossbow"] {
            assert!(ids.insert(id.to_owned()));
        }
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
    fn jousting_effect_requires_correct_equipment_slot() {
        assert!(jousting_armor(39, "magistuarmory:stechhelm"));
        assert!(jousting_armor(36, "magistuarmory:jousting_boots"));
        assert!(!jousting_armor(0, "magistuarmory:jousting_boots"));
        assert!(!jousting_armor(38, "magistuarmory:knight_chestplate"));
        assert!(!jousting_armor(39, "other:stechhelm"));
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

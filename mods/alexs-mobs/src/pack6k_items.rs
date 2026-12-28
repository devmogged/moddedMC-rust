//! Equipment from Alex's Mobs 1.22.9. Food, bones and buckets are registered elsewhere.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, World},
    entities::{self, Entity, EntityChange},
    equipment,
    items::{self, Item},
    mobs,
};
use serde::{Deserialize, Serialize};

const BOOTS: &str = "alexsmobs:flying_fish_boots";
const HAT: &str = "alexsmobs:novelty_hat";
const SWORD: &str = "alexsmobs:skelewag_sword";
const BOOST: &str = "alexsmobs:flying_fish_boost";
const LEGGINGS: &str = "alexsmobs:centipede_leggings";

fn text(s: impl Into<String>) -> Value {
    Value::String(s.into())
}
fn map(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn modifier(attribute: &str, id: &str, amount: f64, slot: &str) -> Value {
    map([
        ("type", text(attribute)),
        ("id", text(id)),
        ("amount", Value::Double(amount)),
        ("operation", text("add_value")),
        ("slot", text(slot)),
    ])
}

fn armor(boots: bool) -> Value {
    let (damage, defense, enchant, repair, slot, id) = if boots {
        (
            11 * 9,
            1.,
            8,
            "#alexsmobs:flying_fish_repair",
            "feet",
            "alexsmobs:flying_fish_boots/armor",
        )
    } else {
        (
            13 * 10,
            2.,
            30,
            "minecraft:bone",
            "head",
            "alexsmobs:novelty_hat/armor",
        )
    };
    let mut modifiers = vec![modifier("minecraft:armor", id, defense, slot)];
    // ItemModArmor.java:89–95,133–138: +0.5 Forge swim speed.
    // Native water movement efficiency approximates the swim benefit.
    if boots {
        modifiers.push(modifier(
            "minecraft:water_movement_efficiency",
            "alexsmobs:flying_fish_boots/water_movement_efficiency",
            0.5,
            "feet",
        ));
    }
    map([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(damage)),
        ("minecraft:damage", Value::Int(0)),
        (
            "minecraft:enchantable",
            map([("value", Value::Int(enchant))]),
        ),
        ("minecraft:repairable", map([("items", text(repair))])),
        ("minecraft:attribute_modifiers", Value::List(modifiers)),
        (
            "minecraft:equippable",
            map([
                ("slot", text(slot)),
                ("equip_sound", text("minecraft:item.armor.equip_leather")),
                ("asset_id", text("minecraft:leather")),
            ]),
        ),
    ])
}

fn centipede_armor() -> Value {
    // AMItemRegistry.java:41,92,326; AMArmorMaterial.java:10.
    map([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(16 * 20)),
        ("minecraft:damage", Value::Int(0)),
        ("minecraft:enchantable", map([("value", Value::Int(22))])),
        (
            "minecraft:repairable",
            map([("items", text("#alexsmobs:centipede_leg_repair"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                modifier(
                    "minecraft:armor",
                    "alexsmobs:centipede_leggings/armor",
                    6.,
                    "legs",
                ),
                modifier(
                    "minecraft:armor_toughness",
                    "alexsmobs:centipede_leggings/toughness",
                    0.5,
                    "legs",
                ),
            ]),
        ),
        (
            "minecraft:equippable",
            map([
                ("slot", text("legs")),
                ("equip_sound", text("minecraft:item.armor.equip_turtle")),
                (
                    "asset_id",
                    text(if cfg!(feature = "release-armor") {
                        "alexsmobs:centipede"
                    } else {
                        "minecraft:iron"
                    }),
                ),
            ]),
        ),
    ])
}

#[test]
fn release_armor_durability_uses_the_registered_type() {
    for (item, expected) in [
        (armor(true), 99),
        (armor(false), 130),
        (centipede_armor(), 320),
    ] {
        let Value::Compound(data) = item else {
            panic!("missing item components")
        };
        assert_eq!(data["minecraft:max_damage"], Value::Int(expected));
    }
}

// ServerEvents.java:668–677. Only wall contact outside water enables climbing.
fn climb_motion(
    worn: bool,
    collision: bool,
    wet: bool,
    sneaking: bool,
    motion: [f64; 3],
) -> Option<[f64; 3]> {
    let limit = f64::from(0.15_f32);
    (worn && collision && !wet).then(|| {
        [
            motion[0].clamp(-limit, limit),
            if sneaking { 0. } else { 0.1 },
            motion[2].clamp(-limit, limit),
        ]
    })
}

fn sword() -> Value {
    map([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(430)),
        ("minecraft:damage", Value::Int(0)),
        ("minecraft:enchantable", map([("value", Value::Int(14))])),
        (
            "minecraft:repairable",
            map([("items", text("minecraft:bone"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![
                modifier(
                    "minecraft:attack_damage",
                    "minecraft:base_attack_damage",
                    3.5,
                    "mainhand",
                ),
                modifier(
                    "minecraft:attack_speed",
                    "minecraft:base_attack_speed",
                    0.,
                    "mainhand",
                ),
            ]),
        ),
        (
            "minecraft:weapon",
            map([("item_damage_per_attack", Value::Int(1))]),
        ),
        (
            "minecraft:blocks_attacks",
            map([
                ("block_delay_seconds", Value::Float(0.25)),
                ("disable_cooldown_scale", Value::Float(1.)),
                (
                    "damage_reductions",
                    Value::List(vec![map([
                        ("horizontal_blocking_angle", Value::Float(90.)),
                        ("base", Value::Float(0.)),
                        ("factor", Value::Float(1.)),
                    ])]),
                ),
                (
                    "item_damage",
                    map([
                        ("threshold", Value::Float(3.)),
                        ("base", Value::Float(1.)),
                        ("factor", Value::Float(1.)),
                    ]),
                ),
                ("bypassed_by", text("#minecraft:bypasses_shield")),
                ("block_sound", text("minecraft:item.shield.block")),
                ("disabled_sound", text("minecraft:item.shield.break")),
            ]),
        ),
    ])
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let defaults = items::require_defaults().map_err(missing)?;
    for (id, name, carrier, model, components) in [
        (
            LEGGINGS,
            "Centipede Leggings",
            "minecraft:iron_leggings",
            "minecraft:item/iron_leggings",
            centipede_armor(),
        ),
        (
            BOOTS,
            "Flying Fish Boots",
            "minecraft:leather_boots",
            "minecraft:item/leather_boots",
            armor(true),
        ),
        (
            HAT,
            "Novelty Hat",
            "minecraft:leather_helmet",
            "minecraft:item/leather_helmet",
            armor(false),
        ),
        (
            SWORD,
            "Skelewag Sword",
            "minecraft:iron_sword",
            "minecraft:item/iron_sword",
            sword(),
        ),
    ] {
        let bytes = fastnbt::to_bytes(&super::MobNbt::from([
            ("id".into(), text(carrier)),
            ("components".into(), components),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.add_item(
            reg,
            &Item {
                id,
                display_name: name,
                carrier,
                model,
            },
            &bytes,
        )?;
    }
    // These IDs are renderer-only in Java; the original assets and creative-tab
    // exclusion are unavailable. Register the IDs using the vanilla placeholder.
    for id in [
        "alexsmobs:skelewag_sword_inventory",
        "alexsmobs:skelewag_sword_hand",
    ] {
        items::require().map_err(missing)?.add_item(
            reg,
            &Item {
                id,
                display_name: "Skelewag Sword",
                carrier: "minecraft:paper",
                model: "minecraft:item/iron_sword",
            },
        )?;
    }
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
struct Boost {
    ticks: u8,
    glide: bool,
}

fn launch(motion: [f64; 3], pitch: f32, yaw: f32, forward: f64, lift: f64) -> [f64; 3] {
    let pitch = f64::from(pitch).to_radians();
    let yaw = f64::from(yaw).to_radians();
    [
        motion[0] - yaw.sin() * pitch.cos() * forward,
        lift,
        motion[2] + yaw.cos() * pitch.cos() * forward,
    ]
}

fn can_launch(
    ticks: u8,
    wet: bool,
    grounded: bool,
    jumping: bool,
    flying: bool,
    depth: f64,
) -> bool {
    ticks <= 15 && wet && !grounded && jumping && !flying && depth < f64::from(0.4_f32)
}

// The SDK exposes fluid IDs and block states, not the native fluid height.
// Approximate the depth from vanilla water levels across the player's feet;
// unknown or waterlogged shapes are conservatively treated as full blocks.
fn water_height(state: &str) -> f64 {
    if let Some(level) = state
        .strip_prefix("minecraft:water[level=")
        .and_then(|s| s.split([',', ']']).next())
        .and_then(|s| s.parse::<u8>().ok())
    {
        return if level >= 8 {
            8. / 9.
        } else {
            f64::from(8 - level) / 9.
        };
    }
    1.
}

fn depth(world: World<'_>, player: Entity<'_>) -> Option<f64> {
    let body = player.body()?;
    let content = content::require().ok()?;
    let y = body.min[1].floor() as i32;
    let mut depth: f64 = 0.;
    for x in (body.min[0] + 0.001).floor() as i32..=(body.max[0] - 0.001).floor() as i32 {
        for z in (body.min[2] + 0.001).floor() as i32..=(body.max[2] - 0.001).floor() as i32 {
            let pos = Pos { x, y, z };
            let is_water = |pos| {
                world
                    .fluid_id(pos)
                    .map(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
            };
            if is_water(Pos { y: y + 1, ..pos })? {
                return Some(1.);
            }
            if is_water(pos)? {
                let mut state = [0];
                if !world.read(&[pos], &mut state) {
                    return None;
                }
                let height = water_height(&content.describe_state(state[0])?);
                depth = depth.max(f64::from(y) + height - body.min[1]);
            }
        }
    }
    Some(depth)
}

pub(super) fn tick(world: World<'_>, es: entities::Entities, players: &[i32]) {
    let (Ok(eq), Ok(m)) = (equipment::require(), mobs::require()) else {
        return;
    };
    for &id in players {
        es.with_entity(world, id, |player| {
            let Some(armor) = eq.living_armor(player) else {
                return;
            };
            let wearing_leggings = armor[2] == LEGGINGS;
            let wearing_boots = armor[3] == BOOTS;
            if !wearing_leggings && !wearing_boots {
                if let Some(bytes) = player.data(BOOST)
                    && let Ok(boost) = fastnbt::from_bytes::<Boost>(&bytes)
                {
                    if boost.glide {
                        player.set_player_fall_flying(false);
                    }
                    if boost.ticks != 0 || boost.glide {
                        player.set_data(BOOST, &[]);
                    }
                }
                return;
            }
            let mut boost: Boost = player
                .data(BOOST)
                .and_then(|b| fastnbt::from_bytes(&b).ok())
                .unwrap_or_default();
            let Some(mut view) = player.view() else {
                return;
            };
            let Some((wet, _, _)) = player.water_contact() else {
                return;
            };
            if let Some(motion) = climb_motion(
                armor[2] == LEGGINGS,
                armor[2] == LEGGINGS && player.horizontal_collision() == Some(true),
                wet,
                player.flags() & entities::ENTITY_SNEAKING != 0,
                view.motion,
            ) {
                player.reset_fall_distance();
                player.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
                view.motion = motion;
            }
            if armor[3] != BOOTS {
                if boost.glide {
                    player.set_player_fall_flying(false);
                }
                if boost.ticks != 0 || boost.glide {
                    player.set_data(BOOST, &[]);
                }
                return;
            }
            let jumping = m
                .player_input(player)
                .is_some_and(|input| input & mobs::PLAYER_INPUT_JUMP != 0);
            let flying = player.flags() & entities::ENTITY_FLYING != 0;
            if can_launch(
                boost.ticks,
                wet,
                view.on_ground,
                jumping,
                flying,
                if wet && jumping && boost.ticks <= 15 {
                    depth(world, player).unwrap_or(1.)
                } else {
                    1.
                },
            ) {
                boost.ticks = 35;
                let roll = || super::random(1 << 24) as f64 / f64::from(1 << 24);
                player.change(&EntityChange {
                    mask: entities::SET_MOTION | entities::SET_YAW,
                    motion: launch(
                        view.motion,
                        view.pitch,
                        view.head_yaw,
                        0.5 + roll() * 1.2,
                        0.3 + roll() * 0.3,
                    ),
                    yaw: view.head_yaw,
                    ..Default::default()
                });
            }
            if boost.ticks > 0 {
                if !wet && !view.on_ground {
                    if view.motion[1] < 0. {
                        player.change(&EntityChange {
                            mask: entities::SET_MOTION,
                            motion: [view.motion[0], view.motion[1] * 0.75, view.motion[2]],
                            ..Default::default()
                        });
                    }
                    if player.player_fall_flying() == Some(false) {
                        boost.glide = player.set_player_fall_flying(true);
                    }
                } else if boost.glide {
                    player.set_player_fall_flying(false);
                    boost.glide = false;
                }
                boost.ticks -= 1;
                if let Ok(bytes) = fastnbt::to_bytes(&boost) {
                    player.set_data(BOOST, &bytes);
                }
            } else if boost.glide {
                player.set_player_fall_flying(false);
                player.set_data(BOOST, &[]);
            }
        });
    }
}

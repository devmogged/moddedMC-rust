//! Released equipment defaults and worn effects.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, InteractionExtension, UseItem, UseResult},
    items::{self, Item},
    mobs::{self, AttributeOperation},
    tags,
};
use std::collections::HashMap;

const BOOTS: &str = "alexsmobs:roadrunner_boots";
const SPEED_ATTRIBUTE: &str = "minecraft:movement_speed";
const SAND_SPEED_MODIFIER: &str = "alexsmobs:roadrunner_speed_bonus";
const FRONTIER_CAP: &str = "alexsmobs:frontier_cap";
const SNEAK_SPEED_MODIFIER: &str = "alexsmobs:frontier_cap_speed_bonus";
const CARRIER: &str = "minecraft:iron_boots";
const MARACA: &str = "alexsmobs:maraca";
const SHELL: &str = "alexsmobs:spiked_turtle_shell";
const SHELL_CARRIER: &str = "minecraft:turtle_helmet";
const FROST_HELMET: &str = "alexsmobs:froststalker_helmet";
const MOOSE_HEADGEAR: &str = "alexsmobs:moose_headgear";
const ROCKY: &str = "alexsmobs:rocky_chestplate";
const ROLL_DATA: &str = "alexsmobs:rocky_roll";

pub fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::equipment::require()?;
    mobs::require_attribute_modifiers()?;
    content::require()?.require_extension(WorldExtension::DescribeState)?;
    tags::require()?;
    interaction::require()?.require_extension(InteractionExtension::ImmediateItemUse)?;
    interaction::require()?.require_extension(InteractionExtension::PreActions)?;
    effects::require()?.require_effect_flags()?;
    effects::require()?.require_game_events()?;
    let entities = moddedmc_api::entities::require()?;
    for extension in [
        moddedmc_api::entities::EntitiesExtension::Players,
        moddedmc_api::entities::EntitiesExtension::CombatEffects,
        moddedmc_api::entities::EntitiesExtension::WaterContact,
        moddedmc_api::entities::EntitiesExtension::PlayerActivity,
        moddedmc_api::entities::EntitiesExtension::Data,
    ] {
        entities.require_extension(extension)?;
    }
    let equipment = moddedmc_api::equipment::require()?;
    equipment.require_living_armor()?;
    equipment.require_powder_snow_boot_marker()?;
    Ok(())
}

const FLOAT_ROLLS: u64 = 1 << 24;

fn emu_dodge(projectile: bool, roll: u64, chance: f64) -> bool {
    projectile && (roll as f64 / FLOAT_ROLLS as f64) < chance
}

pub fn worn_hurt(
    world: moddedmc_api::content::World<'_>,
    item: &str,
    wearer: moddedmc_api::entities::Entity<'_>,
    armor: [&str; 4],
    damage: &str,
    amount: f32,
    _: f32,
) -> f32 {
    // shortcut: the host exposes player worn damage before final mitigation;
    // move this to a player accepted-damage hook when available.
    if item == SHELL && armor[0] == item && damage != "minecraft:thorns" && amount > 0. {
        retaliate(world, wearer);
    }
    if item == "alexsmobs:emu_leggings"
        && armor[2] == item
        && emu_dodge(
            moddedmc_api::tags::require()
                .is_ok_and(|tags| tags.contains("damage_type", "minecraft:is_projectile", damage)),
            super::random(FLOAT_ROLLS),
            super::config::emu_pants_dodge_chance(),
        )
    {
        -1.
    } else {
        amount
    }
}

// ServerEvents.java:543-549 applies strength one before normal weapon damage.
fn moose_attack_motion(
    head: &str,
    living: bool,
    motion: [f64; 3],
    yaw: f32,
    resistance: f64,
    grounded: bool,
) -> Option<[f64; 3]> {
    if head != MOOSE_HEADGEAR || !living {
        return None;
    }
    Some(super::pack3::kangaroo_knockback(
        motion, yaw, 1., resistance, grounded,
    ))
}

fn pre_attack(world: World<'_>, player: Entity<'_>, target: Entity<'_>) {
    super::tiger::rally(world, player, target);
    let (Ok(equipment), Some(attacker), Some(victim)) = (
        moddedmc_api::equipment::require(),
        player.view(),
        target.view(),
    ) else {
        return;
    };
    let Some(armor) = equipment.living_armor(player) else {
        return;
    };
    if let Some(motion) = moose_attack_motion(
        &armor[0],
        victim.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0,
        victim.motion,
        attacker.yaw,
        target
            .attribute_value("minecraft:knockback_resistance")
            .unwrap_or(0.),
        victim.on_ground,
    ) {
        target.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
}

fn in_reach(a: [f64; 3], b: [f64; 3], widths: f64) -> bool {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        < (widths + 0.5).powi(2)
}

fn retaliate(world: moddedmc_api::content::World<'_>, wearer: moddedmc_api::entities::Entity<'_>) {
    use moddedmc_api::{abi, entities, mob_ai};
    let (Ok(entities), Some((attacker, _)), Some(player), Some(body)) = (
        entities::require(),
        mob_ai::require().ok().and_then(|ai| ai.damage_source()),
        wearer.view(),
        wearer.body(),
    ) else {
        return;
    };
    if attacker == wearer.id() || attacker < 0 {
        return;
    }
    entities.with_entity(world, attacker, |target| {
        let (Some(view), Some(target_body)) = (target.view(), target.body()) else {
            return;
        };
        if view.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) == 0
            || !in_reach(
                player.position,
                view.position,
                body.max[0] - body.min[0] + target_body.max[0] - target_body.min[0],
            )
        {
            return;
        }
        target.hurt_by(wearer.id(), "minecraft:thorns", 1.);
        if let Some(view) = target.view() {
            target.change(&abi::EntityChange {
                mask: abi::SET_MOTION,
                motion: super::pack3::kangaroo_knockback(
                    view.motion,
                    view.yaw + 180.,
                    0.5,
                    target
                        .attribute_value("minecraft:knockback_resistance")
                        .unwrap_or(0.),
                    view.on_ground,
                ),
                ..Default::default()
            });
        }
    });
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize, PartialEq, Debug)]
struct Roll {
    remaining: i32,
    started: i64,
}

impl Roll {
    fn ready(self, now: i64) -> bool {
        now.saturating_sub(self.started) >= 20 || now.abs_diff(self.started) > 100
    }

    // The activation tick does not move the wearer. Once the counter
    // reaches one, continued sprinting sustains the roll.
    fn step(
        &mut self,
        now: i64,
        sprinting: bool,
        sneaking: bool,
        flying: bool,
        riding: bool,
    ) -> bool {
        if self.remaining == 0 {
            if sprinting && !sneaking && !flying && !riding && self.ready(now) {
                self.remaining = 30;
                self.started = now;
            }
            return false;
        }
        if self.remaining > 1 || !sprinting {
            self.remaining -= 1;
        }
        if (sneaking || flying) && self.ready(now) {
            self.remaining = 0;
        }
        true
    }
}

fn roll_motion(
    mut motion: [f64; 3],
    yaw: f32,
    on_ground: bool,
    water: bool,
    sneaking: bool,
    first: bool,
) -> [f64; 3] {
    if water {
        motion[1] -= f64::from(0.015_f32);
    }
    let drag = if on_ground { 1. } else { 0.9 };
    let speed = f64::from(if water { 0.05_f32 } else { 0.15_f32 });
    let yaw = f64::from(yaw).to_radians();
    [
        motion[0] * drag - yaw.sin() * speed,
        if water || sneaking {
            f64::from(-0.1_f32)
        } else if first {
            0.27
        } else {
            motion[1]
        },
        motion[2] * drag + yaw.cos() * speed,
    ]
}

fn tick_rocky(world: World<'_>, player: Entity<'_>, worn: bool, now: i64) {
    // The release does not tick or clear the roll counter while unequipped.
    if !worn {
        return;
    }
    let mut state = player
        .data(ROLL_DATA)
        .and_then(|raw| fastnbt::from_bytes::<Roll>(&raw).ok())
        .unwrap_or_default();
    let (Some(view), Some(activity), Some((water, _, _))) = (
        player.view(),
        player.player_activity(),
        player.water_contact(),
    ) else {
        return;
    };
    let flags = player.flags();
    let sneaking = flags & entities::ENTITY_SNEAKING != 0;
    let flying = flags & entities::ENTITY_FLYING != 0;
    let before = state;
    let rolling = state.step(
        now,
        activity.sprinting,
        sneaking,
        flying,
        player.vehicle().is_some(),
    );
    if rolling {
        player.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: roll_motion(
                view.motion,
                view.yaw,
                view.on_ground,
                water,
                sneaking,
                before.remaining == 30,
            ),
            ..Default::default()
        });
        if let (Ok(es), Ok(m), Some(body)) = (
            entities::require(),
            moddedmc_api::mobs::require(),
            player.body(),
        ) {
            for id in es.entities_matching(
                world,
                body.min.map(|x| x - 1.),
                body.max.map(|x| x + 1.),
                player.id(),
                moddedmc_api::abi::ENTITY_NON_LIVING,
            ) {
                es.with_entity(world, id, |other| {
                    if other.view().is_some_and(|v| {
                        v.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER) != 0
                    }) && other.flags() & entities::ENTITY_ALIVE != 0
                        && !m.allied(player, other)
                        && !m.allied(other, player)
                    {
                        other.hurt_by(
                            player.id(),
                            "minecraft:mob_attack",
                            2. + super::random(1 << 24) as f32 / (1 << 24) as f32,
                        );
                    }
                });
            }
        }
        // shortcut: native forced swimming pose and incremental fall-distance
        // writes are not exposed by the player API.
    } else if water {
        let mut motion = view.motion;
        motion[1] -= f64::from(0.015_f32);
        player.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if state != before
        && let Ok(raw) = fastnbt::to_bytes(&state)
    {
        player.set_data(ROLL_DATA, &raw);
    }
}

// ServerEvents.getDownPos: descend through at most three air blocks.
fn sand_below(
    mut pos: Pos,
    mut block: impl FnMut(Pos) -> Option<String>,
    sand: impl Fn(&str) -> bool,
) -> Option<bool> {
    for depth in 0..=3 {
        let state = block(pos)?;
        let id = state.split('[').next().unwrap_or(&state);
        if depth == 3
            || !matches!(
                id,
                "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
            )
        {
            return Some(sand(id));
        }
        pos.y -= 1;
    }
    unreachable!()
}

// ServerEvents expires the bonus on this player's own tick counter.
fn boots_expiry_due(age: Option<i32>) -> bool {
    age.is_some_and(|age| age.rem_euclid(25) == 0)
}

fn tick_boots(world: World<'_>, player: Entity<'_>, worn: bool) {
    let (Ok(modifiers), Ok(content), Ok(tags)) = (
        mobs::require_attribute_modifiers(),
        content::require(),
        tags::require(),
    ) else {
        return;
    };
    if worn {
        let Some(view) = player.view() else {
            return;
        };
        let [x, y, z] = view.position.map(|n| n.floor() as i32);
        let sand = sand_below(
            Pos { x, y, z },
            |pos| {
                let mut state = [content::UNLOADED_STATE];
                world
                    .read(&[pos], &mut state)
                    .then(|| content.describe_state(state[0]))
                    .flatten()
            },
            |id| tags.contains("block", "minecraft:sand", id),
        );
        match sand {
            Some(true) => {
                modifiers.set(
                    player,
                    SPEED_ATTRIBUTE,
                    SAND_SPEED_MODIFIER,
                    f64::from(0.1_f32),
                    AttributeOperation::AddValue,
                    true,
                );
                return;
            }
            None => return,
            Some(false) => {}
        }
    }
    if boots_expiry_due(player.age()) {
        modifiers.remove(player, SPEED_ATTRIBUTE, SAND_SPEED_MODIFIER);
    }
}

// ServerEvents.java:108,637–646: a permanent additive bonus only while
// the player sneaks with the cap in the head slot. Remove immediately otherwise.
fn frontier_speed(head: &str, flags: u32) -> Option<f64> {
    (head == FRONTIER_CAP && flags & entities::ENTITY_SNEAKING != 0).then_some(f64::from(0.1_f32))
}

fn tick_frontier_cap(player: Entity<'_>, head: &str) {
    let Ok(modifiers) = mobs::require_attribute_modifiers() else {
        return;
    };
    if let Some(amount) = frontier_speed(head, player.flags()) {
        modifiers.set(
            player,
            SPEED_ATTRIBUTE,
            SNEAK_SPEED_MODIFIER,
            amount,
            AttributeOperation::AddValue,
            true,
        );
    } else {
        modifiers.remove(player, SPEED_ATTRIBUTE, SNEAK_SPEED_MODIFIER);
    }
}

pub fn tick_shells(
    world: World<'_>,
    entities: moddedmc_api::entities::Entities,
    players: &[i32],
    now: u64,
) {
    let (Ok(equipment), Ok(effects)) = (moddedmc_api::equipment::require(), effects::require())
    else {
        return;
    };
    for &id in players {
        entities.with_entity(world, id, |player| {
            let Some(armor) = equipment.living_armor(player) else {
                return;
            };
            tick_boots(world, player, armor[3] == BOOTS);
            tick_frontier_cap(player, &armor[0]);
            tick_rocky(world, player, armor[1] == ROCKY, now as i64);
            if armor[0] == SHELL
                && player
                    .water_contact()
                    .is_some_and(|(_, underwater, _)| !underwater)
            {
                effects.add_effect_with_flags(
                    player,
                    "minecraft:water_breathing",
                    310,
                    0,
                    false,
                    false,
                    true,
                );
            }
        });
    }
}

fn compound(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Compound(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn string(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn components() -> Value {
    // AMItemRegistry: durability factor 18, defense 3, enchantability 20,
    // turtle equip sound, zero toughness/knockback, feather repair ingredient.
    // AMArmorMaterial indexes by ArmorItem.Type ordinal: helmet, chestplate, leggings, boots.
    compound([
        ("minecraft:max_damage", Value::Int(11 * 18)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(20))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string("#alexsmobs:roadrunner_feather_repair"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(vec![compound([
                ("type", string("minecraft:armor")),
                ("id", string("alexsmobs:roadrunner_boots/armor")),
                ("amount", Value::Double(3.)),
                ("operation", string("add_value")),
                ("slot", string("feet")),
            ])]),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("feet")),
                ("equip_sound", string("minecraft:item.armor.equip_turtle")),
                (
                    "asset_id",
                    string(if cfg!(feature = "release-armor") {
                        BOOTS
                    } else {
                        "minecraft:iron"
                    }),
                ),
            ]),
        ),
    ])
}

fn shell_components() -> Value {
    let attributes = [
        ("minecraft:armor", "alexsmobs:spiked_turtle_shell/armor", 3.),
        (
            "minecraft:armor_toughness",
            "alexsmobs:spiked_turtle_shell/toughness",
            1.,
        ),
        (
            "minecraft:knockback_resistance",
            "alexsmobs:spiked_turtle_shell/knockback",
            f64::from(0.2_f32),
        ),
    ]
    .map(|(kind, id, amount)| {
        compound([
            ("type", string(kind)),
            ("id", string(id)),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string("head")),
        ])
    });
    compound([
        ("minecraft:max_damage", Value::Int(13 * 35)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(30))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string("#alexsmobs:spiked_scute_repair"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(attributes.into()),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("head")),
                ("equip_sound", string("minecraft:item.armor.equip_turtle")),
                (
                    "asset_id",
                    string(if cfg!(feature = "release-armor") {
                        "alexsmobs:spiked_turtle_shell"
                    } else {
                        "minecraft:turtle_scute"
                    }),
                ),
            ]),
        ),
    ])
}

fn frost_helmet_components() -> Value {
    let attributes = [
        ("minecraft:armor", "alexsmobs:froststalker_helmet/armor", 3.),
        (
            "minecraft:armor_toughness",
            "alexsmobs:froststalker_helmet/toughness",
            0.5,
        ),
    ]
    .map(|(kind, id, amount)| {
        compound([
            ("type", string(kind)),
            ("id", string(id)),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string("head")),
        ])
    });
    compound([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(13 * 9)),
        ("minecraft:damage", Value::Int(0)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(15))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(attributes.into()),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("head")),
                ("equip_sound", string("minecraft:item.armor.equip_leather")),
                (
                    "asset_id",
                    string(if cfg!(feature = "release-armor") {
                        "alexsmobs:froststalker_helmet"
                    } else {
                        "minecraft:iron"
                    }),
                ),
            ]),
        ),
    ])
}

fn moose_headgear_components() -> Value {
    // AMItemRegistry.java:42,95,327; AMArmorMaterial.java:10,42-48.
    // ItemModArmor.java:98-108,127-132 adds two attack knockback.
    let attributes = [
        ("minecraft:armor", "alexsmobs:moose_headgear/armor", 3.),
        (
            "minecraft:armor_toughness",
            "alexsmobs:moose_headgear/toughness",
            0.5,
        ),
        (
            "minecraft:attack_knockback",
            "alexsmobs:moose_headgear/knockback",
            2.,
        ),
    ]
    .map(|(kind, id, amount)| {
        compound([
            ("type", string(kind)),
            ("id", string(id)),
            ("amount", Value::Double(amount)),
            ("operation", string("add_value")),
            ("slot", string("head")),
        ])
    });
    compound([
        ("minecraft:max_stack_size", Value::Int(1)),
        ("minecraft:max_damage", Value::Int(13 * 19)),
        ("minecraft:damage", Value::Int(0)),
        (
            "minecraft:enchantable",
            compound([("value", Value::Int(21))]),
        ),
        (
            "minecraft:repairable",
            compound([("items", string("#alexsmobs:moose_antler_repair"))]),
        ),
        (
            "minecraft:attribute_modifiers",
            Value::List(attributes.into()),
        ),
        (
            "minecraft:equippable",
            compound([
                ("slot", string("head")),
                ("equip_sound", string("minecraft:item.armor.equip_turtle")),
                (
                    "asset_id",
                    string(if cfg!(feature = "release-armor") {
                        "alexsmobs:moose_headgear"
                    } else {
                        "minecraft:iron"
                    }),
                ),
            ]),
        ),
    ])
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    moddedmc_api::equipment::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .powder_snow_boot_marker(reg, super::special_recipes::BISON_FUR_MARKER)?;
    let moose = fastnbt::to_bytes(&HashMap::from([
        ("id", string("minecraft:paper")),
        ("components", moose_headgear_components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: MOOSE_HEADGEAR,
                display_name: "Moose Headgear",
                carrier: "minecraft:paper",
                model: "minecraft:item/iron_helmet",
            },
            &moose,
        )?;
    let frost = fastnbt::to_bytes(&HashMap::from([
        ("id", string("minecraft:paper")),
        ("components", frost_helmet_components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: FROST_HELMET,
                display_name: "Froststalker Helmet",
                carrier: "minecraft:paper",
                model: "minecraft:item/iron_helmet",
            },
            &frost,
        )?;
    let shell = fastnbt::to_bytes(&HashMap::from([
        ("id", string(SHELL_CARRIER)),
        ("components", shell_components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: SHELL,
                display_name: "Spiked Turtle Shell",
                carrier: SHELL_CARRIER,
                model: "minecraft:item/turtle_helmet",
            },
            &shell,
        )?;
    moddedmc_api::equipment::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_worn_hurt(reg, SHELL, worn_hurt)?;
    let bytes = fastnbt::to_bytes(&HashMap::from([
        ("id", string(CARRIER)),
        ("components", components()),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: BOOTS,
                display_name: "Roadrunner Boots",
                carrier: CARRIER,
                model: "minecraft:item/iron_boots",
            },
            &bytes,
        )?;
    items::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: MARACA,
                display_name: "Maraca",
                carrier: "minecraft:paper",
                model: "minecraft:item/stick",
            },
        )?;
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_pre_attack(reg, pre_attack)?;
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_use_item(reg, use_maraca)
}

fn use_maraca(context: &mut UseItem<'_>) -> UseResult {
    if context.item == super::pack6j_items::LOCATOR {
        return super::pack6j_items::use_locator(context);
    }
    if context.item == super::enderiophage_rocket::ITEM {
        return super::enderiophage_rocket::use_item(context);
    }
    if context.item == super::pack6f_extras::ENDOLOCATOR {
        return super::pack6f_extras::use_endolocator(context);
    }
    if context.item == super::pack6n_items::DICTIONARY {
        return super::pack6n_items::use_item(context);
    }
    if context.item != MARACA {
        return super::pack2::use_item(context);
    }
    let (Some(player), Some(view), Ok(effects)) = (
        context.player,
        context.player.and_then(|player| player.view()),
        effects::require(),
    ) else {
        return UseResult::Fail;
    };
    // ItemMaraca.use: non-consuming, 0.5 volume, pitch [0.8, 1.2),
    // players sound category and a three-tick item cooldown.
    effects.emit_game_event(
        context.world,
        "minecraft:item_interact_start",
        view.position,
        Some(player.id()),
    );
    effects.play_sound(
        context.world,
        view.position,
        "alexsmobs:maraca",
        effects::SOUND_PLAYERS,
        0.5,
        0.8 + super::random(10000) as f32 * 0.00004,
    );
    context.cooldown(3);
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::boots_expiry_due;

    #[test]
    fn release_materials_use_type_ordinals_instead_of_equipment_slots() {
        use super::{
            Value, components, frost_helmet_components, moose_headgear_components, shell_components,
        };
        for (item, duration) in [
            (components(), 198),
            (shell_components(), 455),
            (frost_helmet_components(), 117),
            (moose_headgear_components(), 247),
        ] {
            let Value::Compound(fields) = item else {
                panic!("missing armor components");
            };
            assert_eq!(fields["minecraft:max_damage"], Value::Int(duration));
        }
    }

    #[test]
    fn boots_use_the_worn_mesh_only_in_the_release_pack() {
        use super::{BOOTS, Value, components, string};
        let Value::Compound(fields) = components() else {
            panic!()
        };
        let Value::Compound(eq) = &fields["minecraft:equippable"] else {
            panic!()
        };
        assert_eq!(eq["slot"], string("feet"));
        let asset = if cfg!(feature = "release-armor") {
            BOOTS
        } else {
            "minecraft:iron"
        };
        assert_eq!(eq["asset_id"], string(asset));
    }

    #[test]
    fn headgear_uses_the_packaged_equipment_layers_only_when_available() {
        use super::{Value, frost_helmet_components, moose_headgear_components, shell_components};
        for (item, asset, fallback) in [
            (
                shell_components(),
                "alexsmobs:spiked_turtle_shell",
                "minecraft:turtle_scute",
            ),
            (
                frost_helmet_components(),
                "alexsmobs:froststalker_helmet",
                "minecraft:iron",
            ),
            (
                moose_headgear_components(),
                "alexsmobs:moose_headgear",
                "minecraft:iron",
            ),
        ] {
            let Value::Compound(fields) = item else {
                panic!()
            };
            let Value::Compound(eq) = &fields["minecraft:equippable"] else {
                panic!()
            };
            assert_eq!(eq["slot"], super::string("head"));
            let expected = if cfg!(feature = "release-armor") {
                asset
            } else {
                fallback
            };
            assert_eq!(eq["asset_id"], super::string(expected));
        }
    }

    #[test]
    fn roadrunner_bonus_expires_on_each_wearers_age() {
        // Both ages can be observed on a single world tick, but the
        // release checks each wearer's own clock.
        assert_eq!([Some(35), Some(15)].map(boots_expiry_due), [false, false]);
        assert_eq!([Some(25), Some(5)].map(boots_expiry_due), [true, false]);
        assert_eq!([Some(45), Some(25)].map(boots_expiry_due), [false, true]);
        assert!(!boots_expiry_due(Some(24)));
        assert!(!boots_expiry_due(Some(26)));
        assert!(boots_expiry_due(Some(50)));
        assert!(!boots_expiry_due(None));
    }
}

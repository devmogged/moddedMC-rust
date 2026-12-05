use std::{
    collections::HashMap,
    sync::atomic::{AtomicU32, Ordering},
};

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    effects::{self, EffectCategory},
    entities::{self, EntitiesExtension},
    items::{self, Item},
    stacks,
};

const INFECTION: &str = "abi_consume_effects:infection";
const NEVER: &str = "abi_consume_effects:never";
static BEFORE: AtomicU32 = AtomicU32::new(20);

fn compound<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Compound(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect::<HashMap<_, _>>(),
    )
}

fn instance(id: &str, duration: i32) -> Value {
    compound([
        ("id", Value::String(id.into())),
        ("duration", Value::Int(duration)),
        ("amplifier", Value::Int(0)),
        ("ambient", Value::Byte(0)),
        ("show_particles", Value::Byte(1)),
        ("show_icon", Value::Byte(1)),
    ])
}

fn group(probability: f32, effects: Vec<Value>) -> Value {
    compound([
        ("type", Value::String("apply_effects".into())),
        ("probability", Value::Float(probability)),
        ("effects", Value::List(effects)),
    ])
}

fn defaults(duration: i32) -> Vec<u8> {
    fastnbt::to_bytes(&compound([
        ("id", Value::String("minecraft:paper".into())),
        ("count", Value::Int(1)),
        (
            "components",
            compound([
                (
                    "minecraft:food",
                    compound([
                        ("nutrition", Value::Int(5)),
                        ("saturation", Value::Float(2.0)),
                        ("can_always_eat", Value::Byte(1)),
                    ]),
                ),
                (
                    "minecraft:consumable",
                    compound([
                        ("consume_seconds", Value::Float(1.6)),
                        ("animation", Value::String("eat".into())),
                        ("has_consume_particles", Value::Byte(1)),
                        (
                            "on_consume_effects",
                            Value::List(vec![
                                group(
                                    1.0,
                                    vec![
                                        instance(INFECTION, duration),
                                        instance("minecraft:night_vision", duration),
                                    ],
                                ),
                                group(0.0, vec![instance(NEVER, duration)]),
                            ]),
                        ),
                    ]),
                ),
            ]),
        ),
    ]))
    .unwrap()
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        effects::require()?.require_custom_effects()?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        items::require_defaults()?;
        stacks::require_inspection()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        for id in [INFECTION, NEVER] {
            effects::require().unwrap().register_custom_effect(
                reg,
                id,
                EffectCategory::Harmful,
                0x48f542,
                &[],
                |_, _, _| true,
            )?;
        }
        for (id, duration) in [
            ("abi_consume_effects:fruit", 160),
            ("abi_consume_effects:persistent_fruit", 1200),
        ] {
            items::require_defaults().unwrap().add_item(
                reg,
                &Item {
                    id,
                    display_name: "Infection fruit",
                    carrier: "minecraft:paper",
                    model: "minecraft:item/apple",
                },
                &defaults(duration),
            )?;
        }
        reg.add_command("abi_consume_before", "Record hunger and clear effects", 0)?;
        reg.add_command("abi_consume_absent", "Check interrupted consumption", 1)?;
        reg.add_command("abi_consume_short", "Check normal consumption", 2)?;
        reg.add_command("abi_consume_long", "Check persistent consumption", 3)?;
        reg.add_command("abi_consume_cured", "Check effect removal", 4)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .and_then(|player| {
                player.with_entity_context(|_, entity| {
                    let effects = effects::require().unwrap();
                    let Some(hunger) = stacks::require_inspection().unwrap().hunger(entity) else {
                        return false;
                    };
                    let get = |id| effects.effect_instance(entity, id);
                    let absent = || {
                        get(INFECTION).is_none()
                            && get(NEVER).is_none()
                            && get("minecraft:night_vision").is_none()
                    };
                    let active = |max| {
                        get(INFECTION).is_some_and(|e| {
                            e.amplifier == 0 && e.duration > 0 && e.duration <= max
                        }) && get("minecraft:night_vision")
                            .is_some_and(|e| e.duration > 0 && e.duration <= max)
                            && get(NEVER).is_none()
                    };
                    let before = BEFORE.load(Ordering::Relaxed);
                    match tag {
                        0 => {
                            for id in [INFECTION, NEVER, "minecraft:night_vision"] {
                                if get(id).is_some() {
                                    entity.remove_effect(id);
                                }
                            }
                            BEFORE.store(u32::from(hunger.food), Ordering::Relaxed);
                            absent()
                        }
                        1 => absent() && u32::from(hunger.food) == before,
                        2 => active(160) && u32::from(hunger.food) == (before + 5).min(20),
                        3 => active(1200),
                        4 => absent(),
                        _ => false,
                    }
                })
            })
            .unwrap_or(false);
        moddedmc_api::info(&format!("abi consume tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_consume_effects");

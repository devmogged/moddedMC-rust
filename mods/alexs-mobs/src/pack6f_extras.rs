//! Additional items from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects,
    entities::Entity,
    equipment,
    items::{self, Item},
    mobs,
};

pub const GLOVE: &str = "alexsmobs:falconry_glove";
pub const WORM: &str = "alexsmobs:mysterious_worm";
pub const ENDOLOCATOR: &str = "alexsmobs:endolocator";
pub(super) const CARVER: &str = "alexsmobs:dimensional_carver";
pub(super) const SHATTERED: &str = "alexsmobs:shattered_dimensional_carver";
const SHIELD: &str = "alexsmobs:shield_of_the_deep";

fn shield_defaults() -> Result<Vec<u8>, RegistrationError> {
    let mut components: super::MobNbt = durable(400, "uncommon").into_iter().collect();
    components.insert(
        "minecraft:repairable".into(),
        Value::Compound(super::MobNbt::from([(
            "items".into(),
            Value::String("#alexsmobs:serrated_shark_tooth_repair".into()),
        )])),
    );
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:shield".into())),
        ("components".into(), Value::Compound(components)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let equipment = equipment::require()?;
    equipment.require_blocking_hurt()?;
    equipment.require_blocking_use_duration()?;
    effects::require()?.require_effect_flags()?;
    Ok(())
}

fn shield_bleeds(distance_squared: f64, already_bleeding: bool) -> bool {
    distance_squared <= 16. && !already_bleeding
}

fn shield_air(air: i32) -> i32 {
    air.saturating_add(150).min(300)
}

// ServerEvents.java:740?757. The native hurt hook identifies the active hand
// and applies extra wear through the same durability path as normal blocking.
fn shield_hurt(
    _: World<'_>,
    _: &str,
    defender: Entity<'_>,
    attacker: Option<Entity<'_>>,
    _: bool,
    _: &str,
    _: f32,
) -> i32 {
    let (Some(attacker), Ok(mobs), Ok(effects)) = (attacker, mobs::require(), effects::require())
    else {
        return 0;
    };
    if mobs.health(attacker).is_none() {
        return 0;
    }
    let bleed = attacker.view().zip(defender.view()).is_some_and(|(a, d)| {
        let distance_squared = a
            .position
            .into_iter()
            .zip(d.position)
            .map(|(a, d)| (a - d).powi(2))
            .sum();
        shield_bleeds(
            distance_squared,
            effects.has_effect(attacker, super::frilled_shark::BLEED) != Some(false),
        ) && attacker.add_effect(super::frilled_shark::BLEED, 60, 2, false, true)
    });
    let air = defender.water_contact().is_some_and(|(body, _, _)| body)
        && defender
            .air_supply()
            .is_some_and(|air| defender.set_air_supply(shield_air(air)));
    i32::from(bleed || air)
}

fn register_shield(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: SHIELD,
                display_name: "Shield Of The Deep",
                carrier: "minecraft:shield",
                model: "minecraft:item/shield",
            },
            &shield_defaults()?,
        )?;
    let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    equipment.blocking_use_duration(reg, SHIELD, 72000)?;
    equipment.on_blocking_hurt(reg, SHIELD, shield_hurt)
}

fn durable(max: i32, rarity: &str) -> [(String, Value); 4] {
    [
        ("minecraft:max_stack_size".into(), Value::Int(1)),
        ("minecraft:max_damage".into(), Value::Int(max)),
        ("minecraft:damage".into(), Value::Int(0)),
        ("minecraft:rarity".into(), Value::String(rarity.into())),
    ]
}

fn register_carvers(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    // shortcut: opening a linked portal needs respawn location, world border,
    // ticketed cross-dimension entity teleport and portal cooldown operations.
    for (id, display_name, max, rarity) in [
        (CARVER, "Dimensional Carver", 20, "epic"),
        (SHATTERED, "Shattered Dimensional Carver", 4, "rare"),
    ] {
        items::require_defaults().map_err(missing)?.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model: "minecraft:item/ender_eye",
            },
            &defaults(durable(max, rarity))?,
        )?;
    }
    for index in 0..=10 {
        // shortcut: these are inventory-only render pieces in Java; the host
        // does not support excluding a registered item from the creative tab.
        let id = format!("alexsmobs:dimensional_carver_shard_{index}");
        items::require().map_err(missing)?.add_item(
            reg,
            &Item {
                id: &id,
                display_name: "Dimensional Carver Shard",
                carrier: "minecraft:paper",
                model: "minecraft:item/amethyst_shard",
            },
        )?;
    }
    Ok(())
}

fn defaults(
    components: impl IntoIterator<Item = (String, Value)>,
) -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(components.into_iter().collect()),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    super::enderiophage_rocket::register(reg)?;
    register_carvers(reg)?;
    register_shield(reg)?;
    let missing = |_| RegistrationError::InvalidDefinition;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: GLOVE,
            display_name: "Falconry Glove",
            carrier: "minecraft:paper",
            model: "minecraft:item/leather",
        },
        &defaults([("minecraft:max_stack_size".into(), Value::Int(1))])?,
    )?;
    // shortcut: the original hand/inventory models and creative-tab exclusion
    // need client asset and creative tab support.
    for id in [
        "alexsmobs:falconry_glove_inventory",
        "alexsmobs:falconry_glove_hand",
    ] {
        items::require().map_err(missing)?.add_item(
            reg,
            &Item {
                id,
                display_name: "This is not a Falconry Glove",
                carrier: "minecraft:paper",
                model: "minecraft:item/leather",
            },
        )?;
    }
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: WORM,
            display_name: "Mysterious Worm",
            carrier: "minecraft:paper",
            model: "minecraft:item/fermented_spider_eye",
        },
        &defaults([("minecraft:rarity".into(), Value::String("rare".into()))])?,
    )?;
    moddedmc_api::stacks::require_ground_entities()
        .map_err(missing)?
        .on_item_tick(
            reg,
            WORM,
            super::void_worm::SUMMON_BELOW_Y,
            super::void_worm::summon_from_item,
        )?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: ENDOLOCATOR,
            display_name: "Endolocator",
            carrier: "minecraft:paper",
            model: "minecraft:item/ender_eye",
        },
        &defaults([
            ("minecraft:max_stack_size".into(), Value::Int(1)),
            ("minecraft:max_damage".into(), Value::Int(25)),
            ("minecraft:damage".into(), Value::Int(0)),
        ])?,
    )?;
    Ok(())
}

fn commit_locator_use(creative: bool, damage: impl FnOnce() -> bool) -> bool {
    creative || damage()
}

pub fn use_endolocator(
    ctx: &mut moddedmc_api::interaction::UseItem<'_>,
) -> moddedmc_api::interaction::UseResult {
    use moddedmc_api::{
        effects,
        interaction::UseResult,
        mobs, stacks,
        worldgen_lookup::{self, Lookup},
    };
    ctx.cooldown(5);
    let (Some(player), Ok(structures), Ok(fx), Ok(stacks), Ok(m)) = (
        ctx.player,
        worldgen_lookup::require_structures(),
        effects::require(),
        stacks::require(),
        mobs::require(),
    ) else {
        return UseResult::Success;
    };
    let Some(view) = player.view() else {
        return UseResult::Success;
    };
    let [x, _, z] = view.position;
    let cx = (x.floor() as i32).div_euclid(16);
    let cz = (z.floor() as i32).div_euclid(16);
    let mut candidates = Vec::new();
    let target = "minecraft:stronghold";
    for (placement, spacing) in structures.placements(ctx.world, target).unwrap_or_default() {
        if spacing != 0 {
            continue;
        }
        if let Lookup::Found(chunks) = structures.ring_chunks(ctx.world, placement) {
            for chunk in chunks {
                let dx = i64::from(chunk.x) - i64::from(cx);
                let dz = i64::from(chunk.z) - i64::from(cz);
                if dx.abs() <= 100 && dz.abs() <= 100 {
                    candidates.push((dx * dx + dz * dz, placement, chunk));
                }
            }
        }
    }
    candidates.sort_by_key(|c| c.0);
    // shortcut: no portal-frame POI lookup or travelling echo actor yet;
    // direct the player toward the nearest confirmed stronghold using particles.
    for (_, placement, chunk) in candidates {
        match structures.structure_start(ctx.world, placement, target, chunk.x, chunk.z) {
            Lookup::Found(pos) => {
                if !commit_locator_use(m.game_mode(player) == Some(1), || {
                    ctx.stack
                        .read()
                        .and_then(|raw| stacks.damage(&raw, 1))
                        .is_some_and(|damaged| ctx.stack.write(&damaged))
                }) {
                    return UseResult::Fail;
                }
                let delta = [
                    f64::from(pos.x) + 0.5 - x,
                    f64::from(pos.y) + 0.5 - view.position[1],
                    f64::from(pos.z) + 0.5 - z,
                ];
                let len = delta.iter().map(|v| v * v).sum::<f64>().sqrt();
                if len > 0. {
                    for step in 1..=8 {
                        let at = std::array::from_fn(|i| {
                            view.position[i] + delta[i] / len * f64::from(step)
                        });
                        fx.particles(ctx.world, "minecraft:portal", at, [0.; 3], 0., 1);
                    }
                }
                fx.play_sound(
                    ctx.world,
                    view.position,
                    "alexsmobs:cachalot_whale_click",
                    effects::SOUND_PLAYERS,
                    1.,
                    1.,
                );
                fx.emit_game_event(
                    ctx.world,
                    "minecraft:item_interact_start",
                    view.position,
                    Some(player.id()),
                );
                break;
            }
            Lookup::Pending => break,
            _ => {}
        }
    }
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endolocator_only_wears_survival_stacks() {
        assert!(commit_locator_use(true, || panic!(
            "creative must not wear"
        )));
        assert!(commit_locator_use(false, || true));
        assert!(!commit_locator_use(false, || false));
    }

    #[test]
    fn shield_retaliation_checks_range_and_preserves_existing_bleed() {
        assert!(shield_bleeds(16., false));
        assert!(!shield_bleeds(16.01, false));
        assert!(!shield_bleeds(1., true));
        assert_eq!(shield_air(-10), 140);
        assert_eq!(shield_air(149), 299);
        assert_eq!(shield_air(151), 300);
        assert_eq!(shield_air(300), 300);
    }

    #[test]
    fn shield_has_source_durability_and_repair_ingredient() {
        let nbt: super::super::MobNbt = fastnbt::from_bytes(&shield_defaults().unwrap()).unwrap();
        assert_eq!(nbt["id"], Value::String("minecraft:shield".into()));
        let Value::Compound(c) = &nbt["components"] else {
            panic!("components")
        };
        assert_eq!(c["minecraft:max_damage"], Value::Int(400));
        crate::tests::assert_custom_repair_tag(&c["minecraft:repairable"], "serrated_shark_tooth");
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/shield_of_the_deep.json"
        ))
        .unwrap();
        assert_eq!(recipe["result"]["id"], SHIELD);
        assert_eq!(recipe["pattern"], serde_json::json!(["SSS", "PHP", "TPT"]));
    }

    #[test]
    fn carver_durability_and_recipe() {
        for (max, rarity) in [(20, "epic"), (4, "rare")] {
            let data = defaults(durable(max, rarity)).unwrap();
            let nbt: super::super::MobNbt = fastnbt::from_bytes(&data).unwrap();
            let Value::Compound(c) = &nbt["components"] else {
                panic!("components")
            };
            assert_eq!(c["minecraft:max_damage"], Value::Int(max));
            assert_eq!(c["minecraft:max_stack_size"], Value::Int(1));
            assert_eq!(c["minecraft:rarity"], Value::String(rarity.into()));
        }
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/dimensional_carver.json"
        ))
        .unwrap();
        assert_eq!(recipe["result"]["id"], CARVER);
        assert_eq!(recipe["pattern"], serde_json::json!(["MEM", " X ", " X "]));
    }
    #[test]
    fn glove_recipe_matches_release() {
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/falconry_glove.json"
        ))
        .unwrap();
        assert_eq!(recipe["result"]["id"], super::GLOVE);
        assert_eq!(recipe["key"]["H"]["item"], "alexsmobs:bear_fur");
        assert_eq!(recipe["key"]["L"]["item"], "minecraft:leather");
        assert_eq!(recipe["pattern"], serde_json::json!([" L ", "LLL", " H "]));
    }
}

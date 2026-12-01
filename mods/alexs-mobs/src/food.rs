//! Released gazelle/roadrunner TemptGoal and its item tags.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs, tags,
};
use std::collections::HashMap;

pub const TEMPT: u64 = 6;
const COOLDOWN: &str = "alexsmobs:tempt";

pub fn require() -> Result<(), InterfaceUnavailable> {
    items::require_defaults()?;
    tags::require()?;
    let entities = entities::require()?;
    for extension in [
        EntitiesExtension::Players,
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::PlayerFlight,
        EntitiesExtension::Data,
    ] {
        entities.require_extension(extension)?;
    }
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let items = items::require().map_err(missing)?;
    for (id, display_name, model) in [
        (
            "alexsmobs:acacia_blossom",
            "Acacia Blossom",
            "minecraft:item/acacia_sapling",
        ),
        (
            "alexsmobs:mosquito_larva",
            "Mosquito Larva",
            "minecraft:item/string",
        ),
        (
            "alexsmobs:leafcutter_ant_pupa",
            "Leafcutter Ant Pupa",
            "minecraft:item/cocoa_beans",
        ),
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    // AMItemRegistry: nutrition 1, saturation modifier 0.2; regular eating time.
    let food = Value::Compound(HashMap::from([
        ("nutrition".into(), Value::Int(1)),
        ("saturation".into(), Value::Float(0.4)),
    ]));
    let consumable = Value::Compound(HashMap::from([
        ("consume_seconds".into(), Value::Float(1.6)),
        ("animation".into(), Value::String("eat".into())),
        ("has_consume_particles".into(), Value::Byte(1)),
    ]));
    let stack = HashMap::from([
        ("id".to_owned(), Value::String("minecraft:paper".into())),
        (
            "components".to_owned(),
            Value::Compound(HashMap::from([
                ("minecraft:food".into(), food),
                ("minecraft:consumable".into(), consumable),
            ])),
        ),
    ]);
    let bytes = fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: "alexsmobs:maggot",
            display_name: "Maggot",
            carrier: "minecraft:paper",
            model: "minecraft:item/wheat_seeds",
        },
        &bytes,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    for kind in [super::GAZELLE, super::desert::ROADRUNNER] {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: TEMPT,
                priority: 4,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    Ok(())
}

fn food_tag(kind: &str) -> Option<&'static str> {
    match kind {
        super::GAZELLE => Some("alexsmobs:gazelle_breedables"),
        super::desert::ROADRUNNER => Some("alexsmobs:roadrunner_breedables"),
        _ => None,
    }
}

fn nearest(world: World<'_>, mob: Entity<'_>) -> Option<(f64, [f64; 3], [f64; 3])> {
    let (entities, mobs, tags) = (
        entities::require().ok()?,
        mobs::require().ok()?,
        tags::require().ok()?,
    );
    let tag = food_tag(mobs.kind(mob)?)?;
    let origin = mob.view()?.position;
    entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |player| {
                    if player.flags() & entities::ENTITY_ALIVE == 0
                        || mobs.game_mode(player) == Some(3)
                    {
                        return None;
                    }
                    let position = player.view()?.position;
                    let distance = origin
                        .into_iter()
                        .zip(position)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f64>();
                    if distance > 100. {
                        return None;
                    }
                    let held = [player.player_selected_slot(), Some(40)]
                        .into_iter()
                        .flatten()
                        .any(|slot| {
                            player
                                .player_inventory_item(slot)
                                .is_some_and(|item| tags.contains("item", tag, &item))
                        });
                    let mut eyes = position;
                    eyes[1] += player.eye_height().unwrap_or(1.62);
                    held.then_some((distance, position, eyes))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(now)) = (mob_ai::require(), world.game_time()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        let state = HashMap::from([("Next".to_owned(), Value::Long(now + 100))]);
        if let Ok(bytes) = fastnbt::to_bytes(&state) {
            mob.set_data(COOLDOWN, &bytes);
        }
        return false;
    }
    if phase == goal_phase::CAN_START
        && mob
            .data(COOLDOWN)
            .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
            .is_some_and(
                |state| matches!(state.get("Next"), Some(Value::Long(next)) if *next > now),
            )
    {
        return false;
    }
    let Some((distance, position, eyes)) = nearest(world, mob) else {
        return false;
    };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::TICK => {
            ai.look_at(mob, eyes);
            if distance < 6.25 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, position, 1.1);
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_released_tempt_goals_use_food_tags() {
        assert_eq!(
            food_tag(super::super::GAZELLE),
            Some("alexsmobs:gazelle_breedables")
        );
        assert_eq!(
            food_tag(super::super::desert::ROADRUNNER),
            Some("alexsmobs:roadrunner_breedables")
        );
        assert_eq!(food_tag(super::super::desert::RATTLESNAKE), None);
    }
}

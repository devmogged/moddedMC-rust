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
const STATE: &str = "alexsmobs:tempt";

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
            "alexsmobs:mosquito_proboscis",
            "Mosquito Proboscis",
            "minecraft:item/stick",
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
    // AMItemRegistry: saturation is nutrition * modifier * 2.
    for (id, name, model, nutrition, saturation) in [
        (
            "alexsmobs:maggot",
            "Maggot",
            "minecraft:item/wheat_seeds",
            1,
            0.4,
        ),
        (
            "alexsmobs:gongylidia",
            "Gongylidia",
            "minecraft:item/brown_mushroom",
            3,
            7.2,
        ),
    ] {
        let food = Value::Compound(HashMap::from([
            ("nutrition".into(), Value::Int(nutrition)),
            ("saturation".into(), Value::Float(saturation)),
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
                id,
                display_name: name,
                carrier: "minecraft:paper",
                model,
            },
            &bytes,
        )?;
    }
    let ai = mob_ai::require().map_err(missing)?;
    for (kind, priority) in [
        (super::GAZELLE, 4),
        (super::desert::ROADRUNNER, 4),
        ("alexsmobs:hummingbird", 2),
        ("alexsmobs:fly", 2),
        ("alexsmobs:cockroach", 3),
        ("alexsmobs:leafcutter_ant", 3),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind,
                key: TEMPT,
                priority,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    Ok(())
}

fn food_tags(kind: &str) -> &'static [&'static str] {
    match kind {
        super::GAZELLE => &["alexsmobs:gazelle_breedables"],
        super::desert::ROADRUNNER => &["alexsmobs:roadrunner_breedables"],
        "alexsmobs:hummingbird" => &["alexsmobs:hummingbird_breedables"],
        "alexsmobs:fly" => &["alexsmobs:fly_breedables", "alexsmobs:fly_foodstuffs"],
        "alexsmobs:cockroach" => &["alexsmobs:cockroach_foodstuffs"],
        "alexsmobs:leafcutter_ant" => &["alexsmobs:leafcutter_ant_foodstuffs"],
        _ => &[],
    }
}

fn speed(kind: &str) -> f64 {
    match kind {
        "alexsmobs:hummingbird" | "alexsmobs:cockroach" => 1.,
        "alexsmobs:fly" => 1.25,
        _ => 1.1,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    id: i32,
    uuid: [u8; 16],
}

impl Target {
    fn encode(self) -> super::MobNbt {
        HashMap::from([
            ("Target".into(), Value::Int(self.id)),
            (
                "Uuid".into(),
                Value::ByteArray(fastnbt::ByteArray::new(
                    self.uuid.into_iter().map(|b| b as i8).collect(),
                )),
            ),
        ])
    }

    fn decode(state: &super::MobNbt) -> Option<Self> {
        let (Some(Value::Int(id)), Some(Value::ByteArray(uuid))) =
            (state.get("Target"), state.get("Uuid"))
        else {
            return None;
        };
        let uuid: [i8; 16] = uuid[..].try_into().ok()?;
        Some(Self {
            id: *id,
            uuid: uuid.map(|b| b as u8),
        })
    }
}

fn distance_squared(origin: [f64; 3], position: [f64; 3]) -> f64 {
    origin
        .into_iter()
        .zip(position)
        .map(|(a, b)| (a - b).powi(2))
        .sum()
}

fn nearest(world: World<'_>, mob: Entity<'_>) -> Option<Target> {
    let (entities, mobs, tags) = (
        entities::require().ok()?,
        mobs::require().ok()?,
        tags::require().ok()?,
    );
    let food = food_tags(mobs.kind(mob)?);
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
                    let distance = distance_squared(origin, position);
                    if distance > 100. {
                        return None;
                    }
                    let held = [player.player_selected_slot(), Some(40)]
                        .into_iter()
                        .flatten()
                        .any(|slot| {
                            player.player_inventory_item(slot).is_some_and(|item| {
                                food.iter().any(|tag| tags.contains("item", tag, &item))
                            })
                        });
                    if !held {
                        return None;
                    }
                    Some((
                        distance,
                        Target {
                            id,
                            uuid: mobs.uuid(player)?,
                        },
                    ))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, target)| target)
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(now)) = (mob_ai::require(), world.game_time()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        let state = HashMap::from([("Next".to_owned(), Value::Long(now + 100))]);
        if let Ok(bytes) = fastnbt::to_bytes(&state) {
            mob.set_data(STATE, &bytes);
        }
        return false;
    }
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            let state = mob
                .data(STATE)
                .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok());
            if phase == goal_phase::CAN_START
                && state.as_ref().is_some_and(
                    |state| matches!(state.get("Next"), Some(Value::Long(next)) if *next > now),
                )
            {
                return false;
            }
            // TemptGoal.canContinueToUse calls canUse again when canScare is false.
            // Re-select here, but movement ticks must use the selected player.
            let Some(target) = nearest(world, mob) else {
                return false;
            };
            if state.as_ref().and_then(Target::decode) == Some(target) {
                return true;
            }
            fastnbt::to_bytes(&target.encode()).is_ok_and(|bytes| mob.set_data(STATE, &bytes))
        }
        goal_phase::TICK => {
            let selected = mob
                .data(STATE)
                .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
                .and_then(|state| Target::decode(&state));
            let (Some(target), Ok(entities), Ok(mobs), Some(view)) =
                (selected, entities::require(), mobs::require(), mob.view())
            else {
                ai.stop(mob);
                return false;
            };
            let reached = entities.with_entity(world, target.id, |player| {
                if mobs.uuid(player) != Some(target.uuid)
                    || player.flags() & entities::ENTITY_ALIVE == 0
                {
                    return false;
                }
                let Some(position) = player.view().map(|view| view.position) else {
                    return false;
                };
                let mut eyes = position;
                eyes[1] += player.eye_height().unwrap_or(1.62);
                ai.look_at(mob, eyes);
                if distance_squared(view.position, position) < 6.25 {
                    ai.stop(mob);
                } else {
                    ai.walk_to(mob, position, speed(mobs.kind(mob).unwrap_or_default()));
                }
                true
            });
            if reached != Some(true) {
                ai.stop(mob);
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
    fn released_tempt_goals_use_species_food_tags_and_speed() {
        assert_eq!(
            food_tags(super::super::GAZELLE),
            ["alexsmobs:gazelle_breedables"]
        );
        assert_eq!(
            food_tags(super::super::desert::ROADRUNNER),
            ["alexsmobs:roadrunner_breedables"]
        );
        assert!(food_tags(super::super::desert::RATTLESNAKE).is_empty());
        assert_eq!(
            food_tags("alexsmobs:fly"),
            ["alexsmobs:fly_breedables", "alexsmobs:fly_foodstuffs"]
        );
        assert_eq!(speed("alexsmobs:fly"), 1.25);
        assert_eq!(speed("alexsmobs:cockroach"), 1.);
    }

    #[test]
    fn selected_player_round_trips_and_rejects_cooldown_or_bad_uuid() {
        let target = Target {
            id: 42,
            uuid: [0xff; 16],
        };
        let bytes = fastnbt::to_bytes(&target.encode()).unwrap();
        let state = fastnbt::from_bytes::<super::super::MobNbt>(&bytes).unwrap();
        assert_eq!(Target::decode(&state), Some(target));
        assert_eq!(
            Target::decode(&HashMap::from([("Next".into(), Value::Long(100))])),
            None
        );
        let mut malformed = state;
        malformed.insert(
            "Uuid".into(),
            Value::ByteArray(fastnbt::ByteArray::new(vec![0; 15])),
        );
        assert_eq!(Target::decode(&malformed), None);
    }
}

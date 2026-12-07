//! Released TemptGoal variants and their item tags.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    container_loot::{self, LootContext, LootPool},
    content::World,
    entities::{self, EntitiesExtension, Entity},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs, tags,
    wandering_trades::{self, Pool, Trade},
};
use std::collections::HashMap;

pub const TEMPT: u64 = 6;
const STATE: &str = "alexsmobs:tempt";
// AMItemRegistry.java:408–409; the two banana entries live in pack3.
const COMPOSTABLES: &[(&str, f32)] = &[
    ("alexsmobs:acacia_blossom", 0.65),
    ("alexsmobs:gongylidia", 0.9),
];

fn leaf_item_pools(
    item: &str,
    context: LootContext<'_>,
    enabled: bool,
    chance: u32,
) -> Vec<LootPool> {
    if !enabled || context.silk_touch > 0 || context.tool_id == Some("minecraft:shears") {
        return Vec::new();
    }
    // BlossomLootModifier.java uses a floored float tenth of the configured chance.
    let step = (chance as f32 * 0.1).floor() as i64;
    let denominator = (i64::from(chance) - i64::from(context.fortune) * step).max(1);
    vec![LootPool {
        item: item.into(),
        count: 1,
        chance: 1. / denominator as f64,
    }]
}

fn leaf_loot(key: &str, context: LootContext<'_>) -> Vec<LootPool> {
    let (item, (enabled, chance)) = match key {
        "minecraft:blocks/acacia_leaves" => {
            ("alexsmobs:acacia_blossom", super::config::acacia_blossoms())
        }
        "minecraft:blocks/jungle_leaves" => ("alexsmobs:banana", super::config::bananas()),
        "minecraft:gameplay/piglin_bartering" => {
            let chance = super::config::pigshoes_barter_chance();
            return (chance > 0.)
                .then(|| LootPool {
                    item: "alexsmobs:pigshoes".into(),
                    count: 1,
                    chance,
                })
                .into_iter()
                .collect();
        }
        _ => return Vec::new(),
    };
    leaf_item_pools(item, context, enabled, chance)
}

// ServerEvents.onWanderingTradeSetup: unconditional offers. The banana peel
// offer is registered by pack3; spawn-weight-gated offers need the host's
// effective spawn configuration (and the blobfish bucket is not yet ported).
fn wandering_offers(enabled: bool) -> impl Iterator<Item = Trade<'static>> {
    [
        (Pool::Common, "alexsmobs:animal_dictionary", 4, 1, 2, 1),
        (Pool::Common, "alexsmobs:acacia_blossom", 3, 2, 2, 1),
        (Pool::Common, "alexsmobs:bear_fur", 1, 1, 2, 1),
        (Pool::Common, "alexsmobs:crocodile_scute", 5, 1, 2, 1),
        (Pool::Common, "alexsmobs:roadrunner_feather", 1, 2, 2, 2),
        (Pool::Common, "alexsmobs:mosquito_larva", 1, 3, 5, 1),
        (Pool::Uncommon, "alexsmobs:sombrero", 20, 1, 1, 1),
        (Pool::Uncommon, "alexsmobs:blood_sac", 5, 2, 3, 1),
    ]
    .into_iter()
    .filter(move |_| enabled)
    .map(
        |(pool, result, cost_count, result_count, max_uses, xp)| Trade {
            pool,
            cost: "minecraft:emerald",
            cost_count,
            result,
            result_count,
            max_uses,
            xp,
            price_multiplier: 0.05,
        },
    )
}

pub fn register_wandering_offers(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let trades = wandering_trades::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for offer in wandering_offers(super::config::wandering_trader_offers()) {
        trades.register(reg, &offer)?;
    }
    Ok(())
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    items::require_defaults()?;
    container_loot::require()?.require_context_pools()?;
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
    let compost = items::require_compostability().map_err(missing)?;
    for &(item, chance) in COMPOSTABLES {
        compost.register(reg, item, chance)?;
    }
    container_loot::require()
        .map_err(missing)?
        .register_context_pools(reg, leaf_loot)?;
    let ai = mob_ai::require().map_err(missing)?;
    for (kind, priority) in [
        (super::bison::KIND, 4),
        (super::moose::KIND, 7),
        (super::GAZELLE, 4),
        (super::desert::ROADRUNNER, 4),
        ("alexsmobs:elephant", 4),
        ("alexsmobs:gorilla", 4),
        ("alexsmobs:kangaroo", 4),
        ("alexsmobs:emu", 4),
        ("alexsmobs:capuchin_monkey", 4),
        ("alexsmobs:hummingbird", 2),
        ("alexsmobs:fly", 2),
        ("alexsmobs:cockroach", 3),
        ("alexsmobs:leafcutter_ant", 3),
        (super::pack6a::ENDERGRADE, 3),
        (super::shoebill::KIND, 5),
        (super::pack5::ANACONDA, 4),
        (super::pack5::KOMODO, 5),
        (super::pack5::TOAD, 4),
        (super::pack5::HAWK, 7),
        (super::gelada_monkey::KIND, 6),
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
        super::anteater::KIND => &["alexsmobs:anteater_foodstuffs"],
        super::bison::KIND => &["alexsmobs:bison_breedables"],
        super::moose::KIND => &["alexsmobs:moose_breedables"],
        super::GAZELLE => &["alexsmobs:gazelle_breedables"],
        super::desert::ROADRUNNER => &["alexsmobs:roadrunner_breedables"],
        "alexsmobs:hummingbird" => &["alexsmobs:hummingbird_breedables"],
        "alexsmobs:fly" => &["alexsmobs:fly_breedables", "alexsmobs:fly_foodstuffs"],
        "alexsmobs:cockroach" => &["alexsmobs:cockroach_foodstuffs"],
        "alexsmobs:leafcutter_ant" => &["alexsmobs:leafcutter_ant_foodstuffs"],
        "alexsmobs:elephant" => &["alexsmobs:elephant_tameables"],
        "alexsmobs:gorilla" => &["alexsmobs:gorilla_tameables"],
        "alexsmobs:kangaroo" => &["alexsmobs:kangaroo_tameables"],
        "alexsmobs:emu" => &["alexsmobs:emu_breedables"],
        "alexsmobs:capuchin_monkey" => &["alexsmobs:capuchin_monkey_tameables"],
        super::pack6a::ENDERGRADE => &["alexsmobs:endergrade_breedables"],
        super::shoebill::KIND => &["alexsmobs:shoebill_foodstuffs"],
        super::pack5::ANACONDA => &["alexsmobs:anaconda_foodstuffs"],
        super::pack5::KOMODO => &["alexsmobs:komodo_dragon_tameables"],
        super::pack5::TOAD => &["alexsmobs:warped_toad_foodstuffs"],
        super::gelada_monkey::KIND => &[
            "alexsmobs:gelada_monkey_breedables",
            "alexsmobs:gelada_monkey_land_clearing_foods",
        ],
        super::pack5::HAWK => &[
            "alexsmobs:tarantula_hawk_breedables",
            "alexsmobs:tarantula_hawk_tameables",
            "alexsmobs:tarantula_hawk_foodstuffs",
        ],
        _ => &[],
    }
}

fn speed(kind: &str) -> f64 {
    match kind {
        super::bison::KIND => 1.,
        "alexsmobs:elephant" | "alexsmobs:hummingbird" | "alexsmobs:cockroach" => 1.,
        "alexsmobs:fly" | super::pack5::ANACONDA => 1.25,
        super::pack5::TOAD => 1.,
        super::gelada_monkey::KIND => 1.,
        "alexsmobs:kangaroo" | super::anteater::KIND => 1.2,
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

#[derive(Clone, Copy)]
struct ScareSample {
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
}

impl ScareSample {
    fn read(player: Entity<'_>) -> Option<Self> {
        let view = player.view()?;
        Some(Self {
            position: view.position,
            yaw: view.yaw,
            pitch: view.pitch,
        })
    }

    fn decode(state: &super::MobNbt) -> Option<Self> {
        let (Value::List(pos), Value::Float(yaw), Value::Float(pitch)) =
            (state.get("Pos")?, state.get("Yaw")?, state.get("Pitch")?)
        else {
            return None;
        };
        let [Value::Double(x), Value::Double(y), Value::Double(z)] = pos.as_slice() else {
            return None;
        };
        Some(Self {
            position: [*x, *y, *z],
            yaw: *yaw,
            pitch: *pitch,
        })
    }

    fn encode(self, state: &mut super::MobNbt) {
        state.insert(
            "Pos".into(),
            Value::List(self.position.into_iter().map(Value::Double).collect()),
        );
        state.insert("Yaw".into(), Value::Float(self.yaw));
        state.insert("Pitch".into(), Value::Float(self.pitch));
    }

    fn scared(self, current: Self, mob: [f64; 3]) -> bool {
        distance_squared(mob, current.position) < 36.
            && (distance_squared(self.position, current.position) > 0.01
                || (self.pitch - current.pitch).abs() > 5.
                || (self.yaw - current.yaw).abs() > 5.)
    }
}

fn sample(world: World<'_>, target: Target) -> Option<ScareSample> {
    let (entities, mobs) = (entities::require().ok()?, mobs::require().ok()?);
    entities
        .with_entity(world, target.id, |player| {
            if mobs.uuid(player) != Some(target.uuid) {
                return None;
            }
            ScareSample::read(player)
        })
        .flatten()
}

fn nearest(world: World<'_>, mob: Entity<'_>) -> Option<Target> {
    let (entities, mobs, tags) = (
        entities::require().ok()?,
        mobs::require().ok()?,
        tags::require().ok()?,
    );
    let kind = mobs.kind(mob)?;
    // Gorilla uses TameableAITempt, which only runs before taming.
    if kind == "alexsmobs:gorilla" && super::pack3::owner(mob).is_some() {
        return None;
    }
    let food = food_tags(kind);
    if food.is_empty() || (kind == super::pack5::KOMODO && super::pack5::is_tamed(mob)) {
        return None;
    }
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
            if mobs::require().ok().and_then(|mobs| mobs.kind(mob))
                == Some("alexsmobs:capuchin_monkey")
            {
                let (Some(current), Some(view)) = (sample(world, target), mob.view()) else {
                    return false;
                };
                let mut next = target.encode();
                let mut stored = current;
                if phase == goal_phase::CONTINUE
                    && let Some((previous_target, previous)) = state.as_ref().and_then(|state| {
                        Some((Target::decode(state)?, ScareSample::decode(state)?))
                    })
                    && let Some(previous_current) = sample(world, previous_target)
                {
                    if previous.scared(previous_current, view.position) {
                        return false;
                    }
                    // Vanilla retains the position anchor inside six blocks,
                    // but updates its rotation on each continuation.
                    if distance_squared(view.position, previous_current.position) < 36. {
                        stored.position = previous.position;
                    }
                    stored.yaw = previous_current.yaw;
                    stored.pitch = previous_current.pitch;
                }
                stored.encode(&mut next);
                return fastnbt::to_bytes(&next).is_ok_and(|bytes| mob.set_data(STATE, &bytes));
            }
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
                    if mobs.kind(mob) == Some("alexsmobs:capuchin_monkey") {
                        super::pack3_capuchin::tempted(world, mob);
                    }
                } else if mobs.kind(mob) == Some(super::pack6a::ENDERGRADE) {
                    super::pack6a::endergrade_fly_toward(
                        mob,
                        view,
                        position,
                        mobs.passengers(mob).is_empty(),
                    );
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
    fn blossom_loot_uses_release_fortune_and_tool_conditions() {
        let item = "alexsmobs:acacia_blossom";
        let pools = |item, tool, silk_touch, fortune, enabled, chance| {
            leaf_item_pools(
                item,
                LootContext {
                    tool_id: tool,
                    tool_nbt: &[],
                    silk_touch,
                    fortune,
                    luck: 0.,
                },
                enabled,
                chance,
            )
        };
        for (fortune, denominator) in [(0, 130), (1, 117), (3, 91), (10, 1)] {
            let result = pools(item, None, 0, fortune, true, 130);
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].item, "alexsmobs:acacia_blossom");
            assert_eq!(result[0].count, 1);
            assert!((result[0].chance - 1. / f64::from(denominator)).abs() < f64::EPSILON);
        }
        assert!((pools(item, None, 0, 3, true, 19)[0].chance - 1. / 16.).abs() < f64::EPSILON);
        assert_eq!(pools(item, None, 0, 0, true, 0)[0].chance, 1.);
        assert!(pools(item, Some("minecraft:shears"), 0, 3, true, 130).is_empty());
        assert!(pools(item, Some("minecraft:diamond_axe"), 1, 0, true, 130).is_empty());
        assert!(pools(item, None, 0, 0, false, 130).is_empty());
        let bare_hand = || LootContext {
            tool_id: None,
            tool_nbt: &[],
            silk_touch: 0,
            fortune: 0,
            luck: 0.,
        };
        assert!(leaf_loot("minecraft:blocks/oak_leaves", bare_hand()).is_empty());
        assert_eq!(
            leaf_item_pools("alexsmobs:banana", bare_hand(), true, 200)[0].item,
            "alexsmobs:banana"
        );
    }

    #[test]
    fn ingredients_compost_at_release_probabilities() {
        let chances: HashMap<_, _> = COMPOSTABLES.iter().copied().collect();
        assert_eq!(chances.len(), 2);
        assert!((chances["alexsmobs:acacia_blossom"] - 0.65).abs() < f32::EPSILON);
        assert!((chances["alexsmobs:gongylidia"] - 0.9).abs() < f32::EPSILON);
    }

    #[test]
    fn desert_ingredients_have_release_wandering_offers() {
        assert_eq!(wandering_offers(false).count(), 0);
        let offers: Vec<_> = wandering_offers(true).collect();
        assert_eq!(offers.len(), 8);
        for (item, price, count, uses) in [
            ("alexsmobs:acacia_blossom", 3, 2, 2),
            ("alexsmobs:mosquito_larva", 1, 3, 5),
        ] {
            let offer = offers.iter().find(|offer| offer.result == item).unwrap();
            assert!(matches!(offer.pool, Pool::Common));
            assert_eq!(offer.cost, "minecraft:emerald");
            assert_eq!(
                (
                    offer.cost_count,
                    offer.result_count,
                    offer.max_uses,
                    offer.xp
                ),
                (price, count, uses, 1)
            );
            assert!((offer.price_multiplier - 0.05).abs() < f32::EPSILON);
        }
    }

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
        assert_eq!(
            food_tags("alexsmobs:elephant"),
            ["alexsmobs:elephant_tameables"]
        );
        assert_eq!(
            food_tags("alexsmobs:gorilla"),
            ["alexsmobs:gorilla_tameables"]
        );
        assert_eq!(
            food_tags("alexsmobs:kangaroo"),
            ["alexsmobs:kangaroo_tameables"]
        );
        assert_eq!(food_tags("alexsmobs:emu"), ["alexsmobs:emu_breedables"]);
        assert_eq!(
            food_tags("alexsmobs:capuchin_monkey"),
            ["alexsmobs:capuchin_monkey_tameables"]
        );
        assert_eq!(speed("alexsmobs:elephant"), 1.);
        assert_eq!(speed("alexsmobs:kangaroo"), 1.2);
        assert!(food_tags(super::super::desert::RATTLESNAKE).is_empty());
        assert_eq!(
            food_tags("alexsmobs:fly"),
            ["alexsmobs:fly_breedables", "alexsmobs:fly_foodstuffs"]
        );
        assert_eq!(speed("alexsmobs:fly"), 1.25);
        assert_eq!(speed("alexsmobs:cockroach"), 1.);
    }

    #[test]
    fn scared_tempt_uses_close_range_motion_and_rotation_thresholds() {
        let base = ScareSample {
            position: [0.; 3],
            yaw: 0.,
            pitch: 0.,
        };
        let moved = ScareSample {
            position: [0.11, 0., 0.],
            ..base
        };
        assert!(base.scared(moved, [1., 0., 0.]));
        assert!(!base.scared(moved, [8., 0., 0.]));
        assert!(!base.scared(ScareSample { yaw: 5., ..base }, [1., 0., 0.]));
        assert!(base.scared(ScareSample { pitch: 5.1, ..base }, [1., 0., 0.]));
    }

    #[test]
    fn release_temptation_tags_include_all_hawk_food_types() {
        assert_eq!(
            food_tags(super::super::GAZELLE),
            &["alexsmobs:gazelle_breedables"]
        );
        assert_eq!(
            food_tags(super::super::desert::ROADRUNNER),
            &["alexsmobs:roadrunner_breedables"]
        );
        assert_eq!(food_tags(super::super::pack5::HAWK).len(), 3);
        assert!(food_tags(super::super::desert::RATTLESNAKE).is_empty());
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

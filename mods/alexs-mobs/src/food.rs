//! Released TemptGoal variants and their item tags.
use super::release_diets::Tempt;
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

// ServerEvents.onWanderingTradeSetup. The banana peel is registered by pack3.
fn wandering_offers(
    weights: &super::trade_spawns::Weights,
) -> impl Iterator<Item = Trade<'static>> {
    use super::{blobfish, dispenser, insects, pack2};
    [
        (Pool::Common, "alexsmobs:animal_dictionary", 4, 1, 2, 1),
        (Pool::Common, "alexsmobs:acacia_blossom", 3, 2, 2, 1),
        (Pool::Common, dispenser::OOTHECA, 2, 1, 2, 1),
        (Pool::Common, blobfish::BUCKET, 4, 1, 3, 1),
        (Pool::Common, pack2::EGG, 6, 1, 2, 1),
        (Pool::Common, "alexsmobs:bear_fur", 1, 1, 2, 1),
        (Pool::Common, "alexsmobs:crocodile_scute", 5, 1, 2, 1),
        (Pool::Common, "alexsmobs:roadrunner_feather", 1, 2, 2, 2),
        (Pool::Common, "alexsmobs:mosquito_larva", 1, 3, 5, 1),
        (Pool::Uncommon, "alexsmobs:sombrero", 20, 1, 1, 1),
        (Pool::Uncommon, "alexsmobs:blood_sac", 5, 2, 3, 1),
    ]
    .into_iter()
    .filter(move |offer| match offer.1 {
        dispenser::OOTHECA => {
            weights.enabled(insects::natural_spawns().filter(|s| s.kind == insects::ROACH))
        }
        blobfish::BUCKET => weights.enabled([blobfish::SPAWN].into_iter()),
        pack2::EGG => weights.enabled(pack2::crocodile_spawns()),
        _ => true,
    })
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
    if !super::config::wandering_trader_offers() {
        return Ok(());
    }
    for offer in wandering_offers(&super::trade_spawns::Weights::load()) {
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
    for (id, name, model, nutrition, modifier) in [
        (
            "alexsmobs:maggot",
            "Maggot",
            "minecraft:item/wheat_seeds",
            1,
            0.2,
        ),
        (
            "alexsmobs:gongylidia",
            "Gongylidia",
            "minecraft:item/brown_mushroom",
            3,
            1.2,
        ),
    ] {
        let food = Value::Compound(HashMap::from([
            ("nutrition".into(), Value::Int(nutrition)),
            (
                "saturation".into(),
                Value::Float(nutrition as f32 * modifier * 2.0),
            ),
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
        (super::bison::KIND, Tempt::BISON.priority),
        (super::moose::KIND, Tempt::MOOSE.priority),
        (super::GAZELLE, Tempt::GAZELLE.priority),
        (super::desert::ROADRUNNER, Tempt::ROADRUNNER.priority),
        ("alexsmobs:elephant", Tempt::ELEPHANT.priority),
        ("alexsmobs:gorilla", 4),
        ("alexsmobs:kangaroo", Tempt::KANGAROO.priority),
        ("alexsmobs:emu", 4),
        ("alexsmobs:capuchin_monkey", 4),
        ("alexsmobs:hummingbird", Tempt::HUMMINGBIRD.priority),
        ("alexsmobs:fly", Tempt::FLY.priority),
        ("alexsmobs:cockroach", Tempt::COCKROACH.priority),
        ("alexsmobs:leafcutter_ant", 3),
        (super::pack6a::ENDERGRADE, 3),
        (super::shoebill::KIND, Tempt::SHOEBILL.priority),
        (super::pack5::ANACONDA, Tempt::ANACONDA.priority),
        (super::pack5::KOMODO, 5),
        (super::pack5::TOAD, Tempt::WARPED_TOAD.priority),
        (super::pack5::HAWK, Tempt::TARANTULA_HAWK.priority),
        (super::gelada_monkey::KIND, Tempt::GELADA_MONKEY.priority),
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
        "alexsmobs:leafcutter_ant" => &["alexsmobs:leafcutter_ant_foodstuffs"],
        "alexsmobs:gorilla" => &["alexsmobs:gorilla_tameables"],
        "alexsmobs:emu" => &["alexsmobs:emu_breedables"],
        "alexsmobs:capuchin_monkey" => &["alexsmobs:capuchin_monkey_tameables"],
        super::pack6a::ENDERGRADE => &["alexsmobs:endergrade_breedables"],
        super::pack5::KOMODO => &["alexsmobs:komodo_dragon_tameables"],
        _ => Tempt::for_kind(kind).map_or(&[], |rule| rule.tags),
    }
}

impl Tempt {
    // Species with their own movement callbacks do not implement the scare checks.
    pub(super) const fn calm(self) -> Self {
        assert!(!self.can_scare, "review scare behavior for this goal");
        self
    }

    pub(super) fn attracts(&self, player: Entity<'_>) -> bool {
        player.registry_id() == "minecraft:player"
            && player.flags() & entities::ENTITY_ALIVE != 0
            && mobs::require().ok().and_then(|m| m.game_mode(player)) != Some(3)
            && holding(player, self.tags)
    }
}

fn holding(player: Entity<'_>, food: &[&str]) -> bool {
    let Ok(tags) = tags::require() else {
        return false;
    };
    [player.player_selected_slot(), Some(40)]
        .into_iter()
        .flatten()
        .any(|slot| {
            player
                .player_inventory_item(slot)
                .is_some_and(|item| food.iter().any(|tag| tags.contains("item", tag, &item)))
        })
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
    let (entities, mobs) = (entities::require().ok()?, mobs::require().ok()?);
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
                    if !holding(player, food) {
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
            let kind = mobs::require().ok().and_then(|mobs| mobs.kind(mob));
            if kind == Some("alexsmobs:capuchin_monkey")
                || kind
                    .and_then(Tempt::for_kind)
                    .is_some_and(|rule| rule.can_scare)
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
                    let speed = mobs
                        .kind(mob)
                        .and_then(Tempt::for_kind)
                        .map_or(1.1, |rule| rule.speed);
                    ai.walk_to(mob, position, speed);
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
    use crate::{blobfish, dispenser, pack2, trade_spawns::Weights};

    #[test]
    fn enabled_species_register_the_three_exact_startup_offers() {
        let weights = Weights::default();
        let offers: Vec<_> = wandering_offers(&weights).collect();
        assert_eq!(offers.len(), 11);
        for (id, cost, uses) in [
            (dispenser::OOTHECA, 2, 2),
            (blobfish::BUCKET, 4, 3),
            (pack2::EGG, 6, 2),
        ] {
            let offer = offers.iter().find(|offer| offer.result == id).unwrap();
            assert!(matches!(offer.pool, Pool::Common));
            assert_eq!(offer.cost, "minecraft:emerald");
            assert_eq!(
                (
                    offer.cost_count,
                    offer.result_count,
                    offer.max_uses,
                    offer.xp
                ),
                (cost, 1, uses, 1)
            );
            assert_eq!(offer.price_multiplier.to_bits(), 0.05_f32.to_bits());
        }
    }

    fn results(input: &str) -> Vec<&'static str> {
        let weights: Weights = serde_json::from_str(input).unwrap();
        wandering_offers(&weights)
            .map(|offer| offer.result)
            .collect()
    }

    #[test]
    fn zero_species_weights_remove_only_their_offers_and_valid_row_restores_one() {
        let disabled = results(
            r#"{"alexsmobs:cockroach":{"weight":0},"alexsmobs:blobfish":{"weight":0},"alexsmobs:crocodile":{"weight":0}}"#,
        );
        assert_eq!(
            disabled,
            [
                "alexsmobs:animal_dictionary",
                "alexsmobs:acacia_blossom",
                "alexsmobs:bear_fur",
                "alexsmobs:crocodile_scute",
                "alexsmobs:roadrunner_feather",
                "alexsmobs:mosquito_larva",
                "alexsmobs:sombrero",
                "alexsmobs:blood_sac",
            ]
        );
        let reenabled = results(
            r#"{"alexsmobs:cockroach":{"weight":0},"alexsmobs:blobfish":{"weight":0},"alexsmobs:crocodile":{"weight":0},"alexsmobs:crocodile@1":{"weight":1}}"#,
        );
        assert_eq!(reenabled.len(), disabled.len() + 1);
        assert!(reenabled.contains(&pack2::EGG));
        assert!(!reenabled.contains(&dispenser::OOTHECA));
        assert!(!reenabled.contains(&blobfish::BUCKET));

        // Invalid row group falls back to the complete actual default row.
        let invalid = results(
            r#"{"alexsmobs:cockroach":{"weight":0,"min_count":6},"alexsmobs:blobfish":{"weight":0},"alexsmobs:crocodile":{"weight":0}}"#,
        );
        assert_eq!(invalid.len(), disabled.len() + 1);
        assert!(invalid.contains(&dispenser::OOTHECA));
        assert!(!invalid.contains(&blobfish::BUCKET));
        assert!(!invalid.contains(&pack2::EGG));
    }
}

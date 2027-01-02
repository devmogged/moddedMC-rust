use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ShapeBox,
    block_physics::{self, PistonReaction, StatePredicates},
    content::{Block, Content, Placement, State, World},
    effects::{self, Effects, ParticleOption},
    interaction::{BlockUseResult, UseBlock},
    items,
    mobs::{self, Mobs},
};

use crate::{crops::offset, pies, pot::Stack};

pub(super) const IDS: [&str; 6] = [
    "farmersdelight:roast_chicken_block",
    "farmersdelight:stuffed_pumpkin_block",
    "farmersdelight:honey_glazed_ham_block",
    "farmersdelight:shepherds_pie_block",
    "farmersdelight:gleaming_salad_block",
    "farmersdelight:rice_roll_medley_block",
];
const NAMES: [&str; IDS.len()] = [
    "Roast Chicken",
    "Stuffed Pumpkin",
    "Honey Glazed Ham",
    "Shepherd's Pie",
    "Gleaming Salad",
    "Rice Roll Medley",
];
const MEALS: [&str; 5] = [
    "farmersdelight:roast_chicken",
    "farmersdelight:stuffed_pumpkin",
    "farmersdelight:honey_glazed_ham",
    "farmersdelight:shepherds_pie",
    "farmersdelight:gleaming_salad",
];
const ROLLS: [&str; 8] = [
    "farmersdelight:cod_roll",
    "farmersdelight:cod_roll",
    "farmersdelight:salmon_roll",
    "farmersdelight:salmon_roll",
    "farmersdelight:salmon_roll",
    "farmersdelight:kelp_roll_slice",
    "farmersdelight:kelp_roll_slice",
    "farmersdelight:kelp_roll_slice",
];
const STUFFED_PUMPKIN: usize = 1;
const GLEAMING_SALAD: usize = 4;
const RICE_ROLL_MEDLEY: usize = 5;
const BOWL: &str = "minecraft:bowl";

const fn cuboid(min: [i16; 3], max: [i16; 3]) -> ShapeBox {
    ShapeBox { min, max }
}

const TRAY: [ShapeBox; 5] = [
    cuboid([1, 0, 1], [15, 1, 15]),
    cuboid([1, 1, 1], [2, 2, 15]),
    cuboid([14, 1, 1], [15, 2, 15]),
    cuboid([2, 1, 1], [14, 2, 2]),
    cuboid([2, 1, 14], [14, 2, 15]),
];
const ROAST: [ShapeBox; 4] = [
    cuboid([4, 1, 10], [12, 8, 12]),
    cuboid([4, 1, 8], [12, 8, 12]),
    cuboid([4, 1, 6], [12, 8, 12]),
    cuboid([4, 1, 4], [12, 8, 12]),
];
const HAM: [ShapeBox; 4] = [
    cuboid([4, 1, 3], [12, 3, 11]),
    cuboid([4, 1, 6], [12, 9, 10]),
    cuboid([4, 2, 4], [12, 10, 10]),
    cuboid([4, 2, 2], [12, 10, 10]),
];
const SHEPHERDS_PIE: [&[ShapeBox]; 4] = [
    &[cuboid([2, 1, 8], [8, 8, 14])],
    &[cuboid([2, 1, 8], [14, 8, 14])],
    &[
        cuboid([8, 1, 2], [14, 8, 8]),
        cuboid([2, 1, 8], [14, 8, 14]),
    ],
    &[cuboid([2, 1, 2], [14, 8, 14])],
];
const SALAD: [ShapeBox; 2] = [
    cuboid([3, 0, 3], [13, 2, 13]),
    cuboid([2, 2, 2], [14, 6, 14]),
];
const MEDLEY: [ShapeBox; 3] = [
    cuboid([1, 1, 2], [15, 3, 14]),
    cuboid([3, 0, 2], [5, 2, 14]),
    cuboid([11, 0, 2], [13, 2, 14]),
];

struct Host {
    effects: Effects,
    mobs: Mobs,
}
static HOST: OnceLock<Host> = OnceLock::new();

#[derive(Clone, Copy)]
struct Feast {
    kind: usize,
    facing: usize,
    servings: usize,
}

impl Feast {
    fn properties(self) -> String {
        format!(
            "facing={},servings={}",
            pies::FACINGS[self.facing],
            self.servings
        )
    }

    fn state(self, content: Content) -> Option<u32> {
        content.state(&format!("{}[{}]", IDS[self.kind], self.properties()))
    }

    fn model(self) -> String {
        let item = IDS[self.kind].trim_start_matches("farmersdelight:");
        if self.servings == 0 && self.kind != STUFFED_PUMPKIN {
            format!("farmersdelight:block/{item}_leftovers")
        } else {
            let stage = max_servings(self.kind) - self.servings.max(1);
            format!("farmersdelight:block/{item}_stage{stage}")
        }
    }

    fn shape(self) -> Vec<ShapeBox> {
        let mut shape = match self.kind {
            STUFFED_PUMPKIN => vec![cuboid([2, 0, 2], [14, 2 * self.servings.max(1) as i16, 14])],
            GLEAMING_SALAD => SALAD.to_vec(),
            RICE_ROLL_MEDLEY => MEDLEY.to_vec(),
            _ => TRAY.to_vec(),
        };
        if let Some(portion) = self.servings.checked_sub(1) {
            match self.kind {
                0 => shape.push(ROAST[portion]),
                2 => shape.push(HAM[portion]),
                3 => shape.extend_from_slice(SHEPHERDS_PIE[portion]),
                _ => {}
            }
        }
        shape
            .into_iter()
            .map(|box_| pies::rotate(box_, self.facing))
            .collect()
    }
}

const fn max_servings(kind: usize) -> usize {
    if kind == RICE_ROLL_MEDLEY {
        ROLLS.len()
    } else {
        4
    }
}

fn variants(kind: usize) -> impl Iterator<Item = Feast> {
    (0..pies::FACINGS.len()).flat_map(move |facing| {
        (0..=max_servings(kind)).rev().map(move |servings| Feast {
            kind,
            facing,
            servings,
        })
    })
}

// All six released feasts share a wood map color, even when their native
// geometry or light emission uses a cake or candle donor.
fn register_map_colors(
    kind: usize,
    mut set: impl FnMut(&str, &str) -> Result<(), RegistrationError>,
) -> Result<(), RegistrationError> {
    for feast in variants(kind) {
        set(&format!("{}[{}]", IDS[kind], feast.properties()), "wood")?;
    }
    Ok(())
}

fn variant(state: u32) -> Option<Feast> {
    static STATES: OnceLock<HashMap<u32, Feast>> = OnceLock::new();
    let content = *crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            (0..IDS.len())
                .flat_map(variants)
                .filter_map(|feast| Some((feast.state(content)?, feast)))
                .collect()
        })
        .get(&state)
        .copied()
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    block_physics::require()?.require_state_predicates()?;
    moddedmc_api::content::require()?.require_state_map_color()?;
    let effects = effects::require()?;
    effects.require_particle_options()?;
    let _ = HOST.set(Host {
        effects,
        mobs: mobs::require()?,
    });
    Ok(())
}

pub(super) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let physics = block_physics::require().map_err(|_| invalid)?;
    let defaults = items::require_block_defaults().map_err(|_| invalid)?;
    let single = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:paper".into())),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| invalid)?;
    for (kind, (id, name)) in IDS.into_iter().zip(NAMES).enumerate() {
        let defs: Vec<_> = variants(kind)
            .map(|feast| {
                let physical = if kind == GLEAMING_SALAD && feast.servings != 0 {
                    format!(
                        "minecraft:candle[candles={},lit=true,waterlogged=false]",
                        feast.servings
                    )
                } else {
                    "minecraft:cake[bites=0]".into()
                };
                (
                    feast.properties(),
                    feast.model(),
                    feast.shape(),
                    physical,
                    feast.facing,
                )
            })
            .collect();
        let states: Vec<_> = defs
            .iter()
            .map(|(properties, model, shape, physical, facing)| State {
                properties,
                model,
                physical,
                rotating_model: "",
                x: 0,
                y: *facing as i16 * 90,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape,
            })
            .collect();
        let path = id.trim_start_matches("farmersdelight:");
        content.add_block(
            reg,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: &format!("farmersdelight:item/{path}"),
                states: &states,
            },
            Some(crate::place_block),
        )?;
        physics.set(reg, id, 0.5, 0.5, false, "minecraft:oak_planks")?;
        register_map_colors(kind, |selector, color| {
            content.set_state_map_color(reg, selector, color)
        })?;
        for feast in variants(kind) {
            physics.set_state_predicates(
                reg,
                &format!("{id}[{}]", feast.properties()),
                StatePredicates {
                    piston: Some(PistonReaction::Destroy),
                    solid: Some(true),
                    ..StatePredicates::default()
                },
            )?;
        }
        defaults.set(reg, id, &single)?;
    }
    Ok(())
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let feast = variant(context.state)?;
    Feast {
        facing: pies::direction(context.yaw),
        servings: max_servings(feast.kind),
        ..feast
    }
    .state(*crate::CONTENT.get()?)
}

pub(super) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    variant(state)?;
    Some(world.face_sturdy(offset(pos, 0, -1, 0), 1))
}

fn portion_item(feast: Feast) -> Option<&'static str> {
    let index = feast.servings.checked_sub(1)?;
    if feast.kind == RICE_ROLL_MEDLEY {
        ROLLS.get(index).copied()
    } else {
        MEALS.get(feast.kind).copied()
    }
}

pub(super) fn arm_portion(state: u32, offered: Option<&str>) -> Option<super::cookware::Portion> {
    let feast = variant(state)?;
    let servings = match offered {
        Some(item) if feast.servings == 1 && item == IDS[feast.kind] => max_servings(feast.kind),
        None if feast.servings > 1 => feast.servings - 1,
        _ => return None,
    };
    Some(super::cookware::Portion {
        state: Feast { servings, ..feast }.state(*crate::CONTENT.get()?)?,
        item: portion_item(feast)?,
        sound: "farmersdelight:block.food.take_portion",
    })
}

pub(super) fn comparator(state: u32) -> Option<u8> {
    Some(variant(state)?.servings as u8)
}

pub(super) fn use_block(args: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let feast = variant(args.state)?;
    let host = HOST.get()?;
    let player = args.player?;
    let pos = args.position;
    let center = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
    if feast.servings == 0 {
        return Some(if args.world.destroy(pos, true) {
            host.effects.play_sound(
                args.world,
                center,
                "minecraft:block.wood.break",
                effects::SOUND_PLAYERS,
                0.8,
                0.8,
            );
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        });
    }
    let original = args.stack.read();
    let hand = original.as_deref().and_then(Stack::read);
    let bowls = feast.kind != RICE_ROLL_MEDLEY;
    if bowls && hand.as_ref().is_none_or(|stack| stack.id != BOWL) {
        // A carrier can predict Pass and send an offhand fallback even after
        // the main hand served a portion. Only the first hand should prompt.
        if args.main_hand {
            args.action_bar("You need a Bowl to eat this.");
        }
        return Some(BlockUseResult::Pass);
    }
    let portion = Stack::plain(portion_item(feast)?).bytes()?;
    let next = Feast {
        servings: feast.servings - 1,
        ..feast
    }
    .state(*crate::CONTENT.get()?)?;
    if !args.world.compare_state(pos, args.state, next) {
        return Some(BlockUseResult::Fail);
    }
    // Only the last bowl frees an inventory slot. Keep the normal post-insertion
    // debit for stacks so hand writeback cannot charge a second bowl.
    let spend = bowls && !args.creative;
    let last_bowl = spend && args.stack.count() == 1;
    if last_bowl {
        args.stack.shrink(1);
    }
    if !args.give(&portion) {
        if let Some(bowl) = original.filter(|_| last_bowl) {
            args.stack.write(&bowl);
        }
        args.world.compare_state(pos, next, args.state);
        return Some(BlockUseResult::Fail);
    }
    if spend && !last_bowl {
        args.stack.shrink(1);
    }
    if let Some(hand) = hand {
        host.mobs.award_stat(player, "minecraft:used", &hand.id, 1);
    }
    if feast.kind == STUFFED_PUMPKIN && feast.servings == 1 {
        args.world.destroy(pos, true);
    }
    args.world.update_comparator_output(pos);
    host.effects.play_sound(
        args.world,
        center,
        "farmersdelight:block.food.take_portion",
        effects::SOUND_BLOCKS,
        1.0,
        1.0,
    );
    if bowls {
        host.effects.particles_with_options(
            args.world,
            "minecraft:block",
            center,
            [0.1; 3],
            0.001,
            3,
            ParticleOption::Block(args.state),
            None,
        );
    }
    Some(BlockUseResult::Success)
}

#[cfg(test)]
mod map_color_tests {
    use super::register_map_colors;
    use moddedmc_api::RegistrationError;
    use std::collections::BTreeSet;

    #[test]
    fn all_six_feast_state_selectors_use_wood() {
        let expected = [
            ("farmersdelight:roast_chicken_block", 4),
            ("farmersdelight:stuffed_pumpkin_block", 4),
            ("farmersdelight:honey_glazed_ham_block", 4),
            ("farmersdelight:shepherds_pie_block", 4),
            ("farmersdelight:gleaming_salad_block", 4),
            ("farmersdelight:rice_roll_medley_block", 8),
        ];
        let mut total = 0;
        for (kind, (id, max_servings)) in expected.into_iter().enumerate() {
            let mut seen = BTreeSet::new();
            assert_eq!(
                register_map_colors(kind, |selector, color| {
                    assert_eq!(color, "wood");
                    assert!(seen.insert(selector.to_owned()));
                    Ok(())
                }),
                Ok(())
            );
            let selectors: BTreeSet<_> = ["north", "south", "east", "west"]
                .into_iter()
                .flat_map(|facing| {
                    (0..=max_servings)
                        .map(move |servings| format!("{id}[facing={facing},servings={servings}]"))
                })
                .collect();
            assert_eq!(seen, selectors);
            total += seen.len();
        }
        assert_eq!(total, 136);
    }

    #[test]
    fn map_color_registration_stops_on_refusal() {
        let mut calls = 0;
        assert_eq!(
            register_map_colors(0, |_, _| {
                calls += 1;
                if calls == 2 {
                    Err(RegistrationError::DuplicateId)
                } else {
                    Ok(())
                }
            }),
            Err(RegistrationError::DuplicateId)
        );
        assert_eq!(calls, 2);
    }
}

#[cfg(test)]
mod portion_order_tests {
    use super::{Feast, RICE_ROLL_MEDLEY, max_servings, portion_item};

    #[test]
    fn serving_sound_uses_the_release_event_and_subtitle() {
        let sounds: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/assets/farmersdelight/sounds.json"
        ))
        .unwrap();
        let lang: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/assets/farmersdelight/lang/en_us.json"
        ))
        .unwrap();
        let event = &sounds["block.food.take_portion"];
        assert_eq!(
            event["sounds"],
            serde_json::json!([{"type": "event", "name": "item.armor.equip_generic"}])
        );
        let subtitle = event["subtitle"].as_str().unwrap();
        assert_eq!(subtitle, "subtitles.farmersdelight.block.food.take_portion");
        assert_eq!(lang[subtitle], "Portion served");
    }

    #[test]
    fn rice_roll_medley_indexes_remaining_servings_in_release_order() {
        let feast = |servings| Feast {
            kind: RICE_ROLL_MEDLEY,
            facing: 0,
            servings,
        };
        assert_eq!(max_servings(RICE_ROLL_MEDLEY), 8);
        let order: Vec<_> = (1..=8)
            .rev()
            .map(|left| portion_item(feast(left)))
            .collect();
        assert_eq!(
            order,
            [
                Some("farmersdelight:kelp_roll_slice"),
                Some("farmersdelight:kelp_roll_slice"),
                Some("farmersdelight:kelp_roll_slice"),
                Some("farmersdelight:salmon_roll"),
                Some("farmersdelight:salmon_roll"),
                Some("farmersdelight:salmon_roll"),
                Some("farmersdelight:cod_roll"),
                Some("farmersdelight:cod_roll"),
            ]
        );
        assert_eq!(portion_item(feast(0)), None);
        assert_eq!(portion_item(feast(9)), None);
    }
}

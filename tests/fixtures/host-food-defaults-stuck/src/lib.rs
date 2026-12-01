use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, Block, State, World},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock},
    items, stacks,
};

const FUEL: &str = "abi_food:fuel_block";
const PLAIN: &str = "abi_food:plain_block";
const STAT: &str = "minecraft:eat_cake_slice";
const BURN: i32 = 57_600;

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities::require_stuck_movement()?;
        interaction::require_player_food()?;
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        items::require_block_defaults()?;
        stacks::require_inspection()?;
        stacks::require()?.require_extension(stacks::StacksExtension::Fuel)?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().unwrap();
        let defaults = items::require_block_defaults().unwrap();
        for id in [FUEL, PLAIN] {
            content.add_block(
                reg,
                &Block {
                    id,
                    display_name: "Fixture block",
                    entity: "",
                    item_model: "minecraft:item/stone",
                    states: &[State {
                        properties: "",
                        physical: "minecraft:stone",
                        model: "minecraft:block/stone",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0., 0., 0., 1.],
                        shape: &[],
                    }],
                },
                None,
            )?;
        }
        let bytes = fuel_defaults("minecraft:paper", 1);
        assert_eq!(
            defaults.set(reg, "minecraft:stone", &bytes),
            Err(RegistrationError::InvalidDefinition)
        );
        assert_eq!(
            defaults.set(reg, FUEL, &fuel_defaults("minecraft:stick", 1)),
            Err(RegistrationError::InvalidDefinition)
        );
        assert_eq!(
            defaults.set(reg, FUEL, &fuel_defaults("minecraft:paper", 2)),
            Err(RegistrationError::InvalidDefinition)
        );
        assert_eq!(
            defaults.set(reg, FUEL, &[0]),
            Err(RegistrationError::InvalidDefinition)
        );
        defaults.set(reg, FUEL, &bytes)?;
        assert_eq!(
            defaults.set(reg, FUEL, &bytes),
            Err(RegistrationError::DuplicateId)
        );
        interaction::require()
            .unwrap()
            .on_use_block(reg, use_block)?;
        reg.add_command("abi_food_probe", "Check fuel and rejected food", 0)?;
        reg.add_command("abi_stuck_probe", "Check native movement multiplier", 1)?;
        reg.add_command(
            "abi_food_clamp",
            "Check native hunger and saturation clamps",
            2,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let result = command
            .player
            .as_ref()
            .and_then(|p| {
                p.with_entity_context(|world, player| match tag {
                    0 => check_fuel() && rejected_food(player),
                    1 => check_movement(world, player),
                    2 => check_clamp(player),
                    _ => false,
                })
            })
            .unwrap_or(false);
        moddedmc_api::info(&format!("abi food fixture tag={tag} passed={result}"));
        i32::from(result)
    }
}

fn stack(id: &str, count: i32) -> HashMap<String, Value> {
    HashMap::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(count)),
    ])
}

fn fuel_defaults(id: &str, count: i32) -> Vec<u8> {
    let mut nbt = stack(id, count);
    nbt.insert(
        "components".into(),
        Value::Compound(HashMap::from([(
            "minecraft:cooking_fuel".into(),
            Value::Compound(HashMap::from([("burn_time".into(), Value::Int(BURN))])),
        )])),
    );
    fastnbt::to_bytes(&nbt).unwrap()
}

fn check_fuel() -> bool {
    let stacks = stacks::require().unwrap();
    let burn = |id| stacks.fuel(&fastnbt::to_bytes(&stack(id, 1)).unwrap());
    burn(FUEL) == Some((BURN as u32, vec![]))
        && burn(PLAIN).is_none()
        && burn("minecraft:paper").is_none()
}

fn rejected_food(player: Entity<'_>) -> bool {
    let food = interaction::require_player_food().unwrap();
    let inspection = stacks::require_inspection().unwrap();
    let before = inspection.hunger(player);
    !food.eat(player, 3, 0.3, true, Some("invalid:stat"))
        && !food.eat(player, 3, f32::NAN, true, None)
        && !food.eat(player, 3, -0.1, true, None)
        && !food.eat(player, 0, 0.3, true, None)
        && inspection.hunger(player) == before
}

fn check_clamp(player: Entity<'_>) -> bool {
    let food = interaction::require_player_food().unwrap();
    let inspection = stacks::require_inspection().unwrap();
    let accepted = food.eat(player, 255, 1.0, false, None);
    let after = inspection.hunger(player);
    let full = after.is_some_and(|value| value.food == 20 && value.saturation == 20.0);
    let refused = !food.eat(player, 3, 0.3, false, Some(STAT));
    let always_edible = food.eat(player, 3, 0.3, true, None);
    accepted && full && refused && always_edible && inspection.hunger(player) == after
}

fn use_block(args: &mut UseBlock<'_>) -> BlockUseResult {
    if content::require().unwrap().state(FUEL) != Some(args.state) || args.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    let Some(player) = args.player else {
        return BlockUseResult::Pass;
    };
    let inspection = stacks::require_inspection().unwrap();
    let food = interaction::require_player_food().unwrap();
    let before = inspection.hunger(player).unwrap();
    let result = food.eat(player, 3, 0.3, false, Some(STAT));
    let after = inspection.hunger(player).unwrap();
    let expected = if result {
        let level = before.food.saturating_add(3).min(20);
        after.food == level
            && (after.saturation - (before.saturation + 1.8).min(f32::from(level))).abs() < 0.0001
    } else {
        after == before
    };
    moddedmc_api::info(&format!(
        "abi food consumed={result} correct={expected} hunger={} saturation={}",
        after.food, after.saturation
    ));
    if result {
        BlockUseResult::Success
    } else {
        BlockUseResult::Pass
    }
}

fn check_movement(world: World<'_>, player: Entity<'_>) -> bool {
    let api = entities::require().unwrap();
    let stuck = entities::require_stuck_movement().unwrap();
    let food = interaction::require_player_food().unwrap();
    let state = content::require().unwrap().state(FUEL).unwrap();
    let Some(id) = api
        .entities_in(
            world,
            [3004., 299., 3004.],
            [3010., 305., 3010.],
            player.id(),
        )
        .into_iter()
        .find(|id| api.with_entity(world, *id, |e| e.type_id().ends_with("pig")) == Some(true))
    else {
        return false;
    };
    api.with_entity(world, id, |entity| {
        let before = entity.view().unwrap().position;
        let rejects = !food.eat(entity, 3, 0.3, true, None)
            && !stuck.apply(entity, u32::MAX, [0.25, 0.5, 0.75])
            && !stuck.apply(entity, state, [f64::NAN, 1., 1.])
            && !stuck.apply(entity, state, [-1., 1., 1.])
            && !stuck.apply(entity, state, [0.; 3]);
        let accepted = stuck.apply(entity, state, [0.25, 0.5, 0.75]);
        entity.move_by([1., 1., 1.]);
        let middle = entity.view().unwrap().position;
        let first: [f64; 3] = std::array::from_fn(|i| middle[i] - before[i]);
        entity.move_by([1., 1., 1.]);
        let end = entity.view().unwrap().position;
        let second: [f64; 3] = std::array::from_fn(|i| end[i] - middle[i]);
        entity.set_position(before);
        moddedmc_api::info(&format!(
            "abi stuck rejects={rejects} accepted={accepted} first={first:?} second={second:?}"
        ));
        rejects
            && accepted
            && first
                .into_iter()
                .zip([0.25, 0.5, 0.75])
                .all(|(a, b)| (a - b).abs() < 0.001)
            && second.into_iter().all(|v| (v - 1.).abs() < 0.001)
    }) == Some(true)
}

moddedmc_api::export_mod!(Fixture, id = "abi_food");

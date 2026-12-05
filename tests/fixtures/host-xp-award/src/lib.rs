use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Player, RegistrationError, Registry,
    content::{self, Block, State},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock},
};
use std::collections::HashMap;

const BLOCK: &str = "abi_xp_award:probe";
type Compound = HashMap<String, Value>;
struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        interaction::require_player_experience()?;
        interaction::require_player_experience_award()?;
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_block(
                reg,
                &Block {
                    id: BLOCK,
                    display_name: "XP Award Probe",
                    entity: "",
                    item_model: "minecraft:block/stone",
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
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_block(reg, staged_use)?;
        for (tag, command) in [
            "abi_award_partial",
            "abi_award_odd",
            "abi_award_multiple",
            "abi_award_noop",
            "abi_award_overflow",
            "abi_award_saved",
            "abi_award_observer",
            "abi_award_plain",
        ]
        .into_iter()
        .enumerate()
        {
            reg.add_command(command, "Exercise synchronous XP award", tag as u64)?;
        }
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .as_ref()
            .is_some_and(|player| run(tag, player));
        moddedmc_api::info(&format!("abi xp award tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn run(tag: u64, player: &Player<'_>) -> bool {
    let Ok(xp) = interaction::require_player_experience() else {
        return false;
    };
    let Ok(award) = interaction::require_player_experience_award() else {
        return false;
    };
    let check = |expected: &[(u32, i32)]| {
        player.with_entity_context(|_, entity| {
            expected
                .iter()
                .all(|&(slot, value)| damage(entity, slot) == Some(value))
        }) == Some(true)
    };
    match tag {
        0 => {
            xp.balance(player) == Some(0)
                && check(&[(0, 3)])
                && award.award(player, 1)
                && xp.balance(player) == Some(0)
                && check(&[(0, 1)])
        }
        1 => {
            xp.balance(player) == Some(0)
                && check(&[(0, 1)])
                && award.award(player, 2)
                && xp.balance(player) == Some(1)
                && check(&[(0, 0)])
        }
        2 => {
            xp.balance(player) == Some(0)
                && check(&[(0, 3), (1, 7), (39, 4), (38, 9), (40, 1)])
                && award.award(player, 11)
                && xp.balance(player) == Some(7)
                && check(&[(0, 0), (1, 7), (39, 0), (38, 9), (40, 0)])
        }
        3 => {
            xp.balance(player) == Some(7)
                && check(&[(0, 3)])
                && award.award(player, 0)
                && !award.award(player, -1)
                && xp.balance(player) == Some(7)
                && check(&[(0, 3)])
        }
        4 => {
            // With a three-damage Mending item, ten XP would repair it but
            // leave nine residual points, which cannot fit this balance.
            let high = i32::MAX - 1;
            if !check(&[(0, 3)]) || !xp.compare(player, 7, high - 7) {
                return false;
            }
            let refused = !award.award(player, 10) && xp.balance(player) == Some(high);
            let restored = xp.compare(player, high, 7 - high);
            refused && restored && check(&[(0, 3)])
        }
        5 => xp.balance(player) == Some(27) && check(&[(0, 0), (1, 7), (39, 0), (38, 9), (40, 0)]),
        6 => xp.balance(player) == Some(0) && check(&[(0, 5)]),
        7 => {
            let expected = [(0, 0), (1, 7), (39, 0), (38, 9), (40, 0)];
            xp.balance(player) == Some(16)
                && check(&expected)
                && award.award(player, 11)
                && xp.balance(player) == Some(27)
                && check(&expected)
        }
        _ => false,
    }
}

fn damage(entity: Entity<'_>, slot: u32) -> Option<i32> {
    let expected = match slot {
        0 | 1 => "minecraft:diamond_pickaxe",
        38 => "minecraft:iron_chestplate",
        39 => "minecraft:iron_helmet",
        40 => "minecraft:diamond_shovel",
        _ => return None,
    };
    if entity.player_inventory_item(slot)?.as_str() != expected {
        return None;
    }
    stack_damage(&entity.player_inventory_stack(slot)?)
}

fn stack_damage(bytes: &[u8]) -> Option<i32> {
    let stack: Compound = fastnbt::from_bytes(bytes).ok()?;
    if stack.get("count") != Some(&Value::Int(1)) {
        return None;
    }
    match stack.get("components") {
        Some(Value::Compound(components)) => match components.get("minecraft:damage") {
            Some(Value::Int(damage)) => Some(*damage),
            None => Some(0),
            _ => None,
        },
        None => Some(0),
        _ => None,
    }
}

fn staged_use(args: &mut UseBlock<'_>) -> BlockUseResult {
    if !args.with_item {
        return BlockUseResult::Pass;
    }
    let passed = staged(args).unwrap_or(false);
    moddedmc_api::info(&format!("abi xp award staged passed={passed}"));
    if passed {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

fn staged(args: &mut UseBlock<'_>) -> Option<bool> {
    let entity = args.player?;
    let player = entity.as_player()?;
    let slot = if args.main_hand {
        entity.player_selected_slot()?
    } else {
        40
    };
    let xp = interaction::require_player_experience().ok()?;
    let award = interaction::require_player_experience_award().ok()?;
    let before = args.stack.read()?;
    let mut replacement: Compound = fastnbt::from_bytes(&before).ok()?;
    let Value::Compound(components) = replacement.get_mut("components")? else {
        return None;
    };
    if components.get("minecraft:damage") != Some(&Value::Int(9)) {
        return Some(false);
    }
    // Repair the staged three-damage stack, not the nine-damage live preimage.
    components.insert("minecraft:damage".into(), Value::Int(3));
    if !args.stack.write(&fastnbt::to_bytes(&replacement).ok()?) {
        return Some(false);
    }
    // Overflow must not commit even the earlier staged hand replacement.
    if award.award(&player, i32::MAX)
        || xp.balance(&player) != Some(7)
        || stack_damage(&args.stack.read()?) != Some(3)
        || damage(entity, slot) != Some(9)
    {
        args.stack.write(&before);
        return Some(false);
    }
    if !award.award(&player, 10) {
        args.stack.write(&before);
        return Some(false);
    }
    Some(
        xp.balance(&player) == Some(16)
            && stack_damage(&args.stack.read()?) == Some(0)
            && damage(entity, slot) == Some(0)
            && !args.stack.write(&before),
    )
}

moddedmc_api::export_mod!(Fixture);

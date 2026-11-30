use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, EntitySnapshot, State, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
const BLOCK: &str = "abi_player_tx:ledger";
const POS: Pos = Pos {
    x: 3004,
    y: 300,
    z: 3004,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        player_transactions::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_block(
                reg,
                &Block {
                    id: BLOCK,
                    display_name: "Transaction Ledger",
                    entity: BLOCK,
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
        reg.add_command("abi_player_tx_run", "Test exact checkout transaction", 0)?;
        reg.add_command("abi_player_tx_verify", "Verify persisted checkout", 1)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .as_ref()
            .and_then(|p| p.with_entity_context(|world, player| run(tag, world, player)))
            .flatten()
            .unwrap_or(false);
        moddedmc_api::info(&format!("abi player tx tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn read(bytes: &[u8]) -> Option<Compound> {
    fastnbt::from_bytes(bytes).ok()
}
fn encode(value: &Compound) -> Option<Vec<u8>> {
    fastnbt::to_bytes(value).ok()
}
fn entity_edit<'a>(expected: &'a EntitySnapshot, replacement: &'a [u8]) -> BlockEntityEdit<'a> {
    BlockEntityEdit {
        position: POS,
        expected,
        replacement,
    }
}
fn with_count(stack: &Compound, count: i32) -> Compound {
    let mut stack = stack.clone();
    stack.insert("count".into(), Value::Int(count));
    stack
}
fn count(stack: &Compound) -> Option<i32> {
    match stack.get("count")? {
        Value::Int(n) => Some(*n),
        _ => None,
    }
}
fn exact_diamond(stack: &Compound, amount: i32, marker: i32) -> bool {
    stack.get("id") == Some(&Value::String("minecraft:diamond".into()))
        && count(stack) == Some(amount)
        && matches!(stack.get("components"), Some(Value::Compound(components))
            if matches!(components.get("minecraft:custom_data"), Some(Value::Compound(data))
                if data.get("Marker") == Some(&Value::Int(marker))))
}

fn run(tag: u64, world: World<'_>, player: Entity<'_>) -> Option<bool> {
    let tx = player_transactions::require().ok()?;
    let before = world.entity_snapshot(POS)?;
    let a = player.player_inventory_stack(0)?;
    let first = read(&a)?;
    if tag == 0 {
        let b = player.player_inventory_stack(40)?;
        let second = read(&b)?;
        if !exact_diamond(&first, 7, 1)
            || !exact_diamond(&second, 5, 2)
            || player.player_inventory_stack(1).is_some()
        {
            return Some(false);
        }
        let remainder = encode(&with_count(&first, 2))?;
        let mut after = read(&before.nbt)?;
        after.insert(
            "Paid".into(),
            Value::List(vec![
                Value::Compound(with_count(&first, 5)),
                Value::Compound(second.clone()),
            ]),
        );
        let after = encode(&after)?;
        let edits = [
            SlotEdit {
                slot: 0,
                expected: &a,
                replacement: &remainder,
            },
            SlotEdit {
                slot: 40,
                expected: &b,
                replacement: &[],
            },
        ];
        let mut stale = before.clone();
        stale.incarnation = stale.incarnation.wrapping_add(1);
        if tx.compare(world, player, &edits, Some(entity_edit(&stale, &after))) {
            return Some(false);
        }
        let wrong = encode(&with_count(&second, 4))?;
        let stale_slot = [
            SlotEdit {
                slot: 0,
                expected: &a,
                replacement: &remainder,
            },
            SlotEdit {
                slot: 40,
                expected: &wrong,
                replacement: &[],
            },
        ];
        if tx.compare(
            world,
            player,
            &stale_slot,
            Some(entity_edit(&before, &after)),
        ) || tx.compare(
            world,
            player,
            &[
                SlotEdit {
                    slot: 0,
                    expected: &a,
                    replacement: &remainder,
                },
                SlotEdit {
                    slot: 0,
                    expected: &a,
                    replacement: &[],
                },
            ],
            Some(entity_edit(&before, &after)),
        ) || player.player_inventory_stack(0).as_ref() != Some(&a)
            || player.player_inventory_stack(40).as_ref() != Some(&b)
            || world.entity_snapshot(POS)?.nbt != before.nbt
            || !tx.compare(world, player, &edits, Some(entity_edit(&before, &after)))
            || tx.compare(world, player, &edits, Some(entity_edit(&before, &after)))
        {
            return Some(false);
        }
        // Player-only batch: move remainder to slot 1 and back, using explicit empty preimages.
        let move_out = [
            SlotEdit {
                slot: 0,
                expected: &remainder,
                replacement: &[],
            },
            SlotEdit {
                slot: 1,
                expected: &[],
                replacement: &remainder,
            },
        ];
        let move_back = [
            SlotEdit {
                slot: 1,
                expected: &remainder,
                replacement: &[],
            },
            SlotEdit {
                slot: 0,
                expected: &[],
                replacement: &remainder,
            },
        ];
        if !tx.compare(world, player, &move_out, None)
            || !tx.compare(world, player, &move_back, None)
        {
            return Some(false);
        }
    }
    let current = read(&player.player_inventory_stack(0)?)?;
    let saved = read(&world.entity_snapshot(POS)?.nbt)?;
    let Some(Value::List(paid)) = saved.get("Paid") else {
        return Some(false);
    };
    Some(
        exact_diamond(&current, 2, 1)
            && player.player_inventory_stack(40).is_none()
            && player.player_inventory_stack(1).is_none()
            && matches!(paid.as_slice(), [Value::Compound(a), Value::Compound(b)]
            if exact_diamond(a, 5, 1) && exact_diamond(b, 5, 2)),
    )
}

moddedmc_api::export_mod!(Fixture, id = "abi_player_tx");

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, commands,
    content::{self, Block, EntitySnapshot, State, World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock, UseOnBlock, UseResult},
    items::{self, Item},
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
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
        items::require()?;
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
        reg.add_command("abi_player_tx_verify", "Verify persisted checkout", 1)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_block(reg, staged_use)?;
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: "abi_player_tx:probe",
                    display_name: "Transaction Probe",
                    carrier: "minecraft:stick",
                    model: "minecraft:item/stick",
                },
            )?;
        let interaction =
            interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        interaction.on_pre_use_on_block(reg, |args| {
            if args.sneaking {
                disjoint_use(args, "pre")
            } else {
                UseResult::Pass
            }
        })?;
        interaction.on_use_on_block(reg, |args| disjoint_use(args, "post"))?;
        reg.add_command("abi_atomic_give_run", "Test all-or-nothing insertion", 2)?;
        reg.add_command("abi_player_pair_run", "Test paired player slots", 3)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = command
            .player
            .as_ref()
            .and_then(|p| {
                p.with_entity_context(|world, player| {
                    if tag == 3 {
                        run_pair(&command, world, player)
                    } else {
                        run(tag, world, player)
                    }
                })
            })
            .flatten()
            .unwrap_or(false);
        moddedmc_api::info(&format!("abi player tx tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn run_pair(command: &Command<'_>, world: World<'_>, first: Entity<'_>) -> Option<bool> {
    let pair = player_transactions::require_player_pair_slots().ok()?;
    let commands = commands::require().ok()?;
    let mut passed = None;
    commands.online_player(command, "pair_peer", |_, second, _| {
        passed = (|| {
            let first_before = first.player_inventory_stack(0)?;
            let second_before = second.player_inventory_stack(40)?;
            let first_stack = read(&first_before)?;
            let second_stack = read(&second_before)?;
            if !exact_diamond(&first_stack, 7, 19) || !exact_diamond(&second_stack, 5, 23) {
                return Some(false);
            }
            let first_after = encode(&with_count(&first_stack, 6))?;
            let second_after = encode(&with_count(&second_stack, 4))?;
            let first_edit = || SlotEdit {
                slot: 0,
                expected: &first_before,
                replacement: &first_after,
            };
            if pair.compare(
                world,
                first,
                first_edit(),
                second,
                SlotEdit {
                    slot: 40,
                    expected: &second_after,
                    replacement: &second_before,
                },
            ) || first.player_inventory_stack(0)? != first_before
                || second.player_inventory_stack(40)? != second_before
            {
                return Some(false);
            }
            moddedmc_api::info("abi player pair: stale edit left both slots intact");
            Some(pair.compare(
                world,
                first,
                first_edit(),
                second,
                SlotEdit {
                    slot: 40,
                    expected: &second_before,
                    replacement: &second_after,
                },
            ))
        })();
    });
    passed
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

fn staged_use(args: &mut UseBlock<'_>) -> BlockUseResult {
    if !args.with_item {
        return BlockUseResult::Pass;
    }
    let passed = check_staged_use(args).unwrap_or(false);
    moddedmc_api::info(&format!(
        "abi staged tx main_hand={} passed={passed}",
        args.main_hand
    ));
    // Even PASS after a successful transaction must consume the old action.
    BlockUseResult::Pass
}

fn disjoint_use(args: &mut UseOnBlock<'_>, phase: &str) -> UseResult {
    let passed = check_disjoint_use(args).unwrap_or(false);
    moddedmc_api::info(&format!("abi disjoint tx phase={phase} passed={passed}"));
    UseResult::Consume
}

fn check_disjoint_use(args: &mut UseOnBlock<'_>) -> Option<bool> {
    let player = args.player?;
    let selected = player.player_selected_slot()?;
    let source = player.player_inventory_stack(0)?;
    let main = player.player_inventory_stack(selected)?;
    let off = player.player_inventory_stack(40)?;
    let stack = read(&source)?;
    let amount = count(&stack)?;
    if selected != 1 || amount < 2 || args.stack.count() != 1 {
        return Some(false);
    }
    let remaining = encode(&with_count(&stack, amount - 1))?;
    let edit = SlotEdit {
        slot: 0,
        expected: &source,
        replacement: &remaining,
    };
    let tx = player_transactions::require().ok()?;
    for (slot, expected) in [(selected, &main), (40, &off)] {
        if tx.compare(
            args.world,
            player,
            &[
                SlotEdit {
                    slot: edit.slot,
                    expected: edit.expected,
                    replacement: edit.replacement,
                },
                SlotEdit {
                    slot,
                    expected,
                    replacement: &[],
                },
            ],
            None,
        ) || player.player_inventory_stack(0)? != source
        {
            return Some(false);
        }
    }
    Some(
        tx.compare(args.world, player, &[edit], None)
            && exact_diamond(&read(&player.player_inventory_stack(0)?)?, amount - 1, 13)
            && player.player_inventory_stack(selected)? == main
            && player.player_inventory_stack(40)? == off,
    )
}

fn check_staged_use(args: &mut UseBlock<'_>) -> Option<bool> {
    let player = args.player?;
    let slot = if args.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let tx = player_transactions::require().ok()?;
    let a = player.player_inventory_stack(slot)?;
    let stack = read(&a)?;
    let marker = if args.main_hand { 11 } else { 12 };
    if !exact_diamond(&stack, 3, marker) || args.stack.count() != 3 {
        return Some(false);
    }
    let before = args.world.entity_snapshot(args.position)?;
    let mut ledger = read(&before.nbt)?;
    ledger.insert(format!("Hand{marker}"), Value::Int(2));
    let ledger = encode(&ledger)?;
    let remaining = encode(&with_count(&stack, 2))?;
    let stale = encode(&with_count(&stack, 4))?;
    let edit = |expected| SlotEdit {
        slot,
        expected,
        replacement: &remaining,
    };
    let entity = || BlockEntityEdit {
        position: args.position,
        expected: &before,
        replacement: &ledger,
    };
    if tx.compare(args.world, player, &[edit(&stale)], Some(entity()))
        || args.world.entity_snapshot(args.position)?.nbt != before.nbt
        || args.stack.count() != 3
    {
        return Some(false);
    }
    // A staged edit that has not reached the live slot is not a valid preimage.
    args.stack.shrink(1);
    if tx.compare(args.world, player, &[edit(&a)], Some(entity()))
        || args.world.entity_snapshot(args.position)?.nbt != before.nbt
        || !args.stack.write(&a)
        || !tx.compare(args.world, player, &[edit(&a)], Some(entity()))
        || args.stack.count() != 2
        || tx.compare(args.world, player, &[edit(&a)], None)
    {
        return Some(false);
    }
    let one = encode(&with_count(&stack, 1))?;
    let current = player.player_inventory_stack(slot)?;
    let current_stack = read(&current)?;
    if !exact_diamond(&current_stack, 2, marker)
        || !tx.compare(
            args.world,
            player,
            &[SlotEdit {
                slot,
                expected: &current,
                replacement: &one,
            }],
            None,
        )
        || args.stack.count() != 1
    {
        return Some(false);
    }
    // The committed slot can only be changed through another exact transaction.
    args.stack.shrink(1);
    Some(
        args.stack.count() == 1
            && !args.stack.write(&a)
            && exact_diamond(&read(&player.player_inventory_stack(slot)?)?, 1, marker),
    )
}

fn run(tag: u64, world: World<'_>, player: Entity<'_>) -> Option<bool> {
    if tag == 2 {
        return run_atomic_give(world, player);
    }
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

fn run_atomic_give(world: World<'_>, player: Entity<'_>) -> Option<bool> {
    let tx = player_transactions::require().ok()?;
    let give = player_transactions::require_atomic_give().ok()?;
    let item = |id: &str, count: i32, marker: Option<i32>| {
        let mut stack = Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ]);
        if let Some(marker) = marker {
            stack.insert(
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([("Marker".into(), Value::Int(marker))])),
                )])),
            );
        }
        encode(&stack)
    };
    let slots: Vec<u32> = (0..36).chain([40]).collect();
    let snapshot = || {
        slots
            .iter()
            .map(|&slot| player.player_inventory_stack(slot))
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    let stone = item("minecraft:stone", 64, None)?;
    let marked = item("minecraft:diamond", 63, Some(1))?;
    let other = item("minecraft:diamond", 63, Some(2))?;
    let edits: Vec<_> = slots
        .iter()
        .zip(&before)
        .map(|(&slot, expected)| SlotEdit {
            slot,
            expected: expected.as_deref().unwrap_or(&[]),
            replacement: match slot {
                0 | 40 => &marked,
                1 => &other,
                _ => &stone,
            },
        })
        .collect();
    if !tx.compare(world, player, &edits, None) {
        return Some(false);
    }
    let full = snapshot();
    let three = item("minecraft:diamond", 3, Some(1))?;
    let two = item("minecraft:diamond", 2, Some(1))?;
    let one = item("minecraft:diamond", 1, Some(1))?;
    if give.give(world, player, &three)
        || snapshot() != full
        || give.give(world, player, b"not nbt")
        || snapshot() != full
        || !give.give(world, player, &two)
    {
        return Some(false);
    }
    let after = snapshot();
    Some(
        exact_diamond(&read(after.first()?.as_ref()?)?, 64, 1)
            && exact_diamond(&read(after.last()?.as_ref()?)?, 64, 1)
            && full[1..36] == after[1..36]
            && !give.give(world, player, &one)
            && snapshot() == after,
    )
}

moddedmc_api::export_mod!(Fixture, id = "abi_player_tx");

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Player, Pos, RegistrationError, Registry,
    block_output::CellEdit,
    commands,
    containers::{self, NO_FACE, NativeSlotDebit},
    content::{
        self, Block, ContentEvent, EntitySnapshot, State, World, WorldExtension, loaded_worlds,
    },
    entities::{self, EntitiesExtension, Entity},
    interaction::{
        self, BlockUseResult, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase,
        UseBlock, UseOnBlock, UseResult,
    },
    items::{self, Item},
    multi_entity_cas,
    player_transactions::{self, BlockEntityEdit, SlotEdit},
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicI32, Ordering},
};

type Compound = HashMap<String, Value>;
const BLOCK: &str = "abi_player_tx:ledger";
const POS: Pos = Pos {
    x: 3004,
    y: 300,
    z: 3004,
};
const SOURCE: Pos = Pos { x: 3003, ..POS };
const DESTINATION: Pos = Pos { x: 3005, ..POS };
const REMOTE: Pos = Pos {
    x: 516,
    y: 111,
    z: 516,
};
static CONSUMER: AtomicI32 = AtomicI32::new(0);

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
        interaction::require_placed_consumable()?;
        interaction::require_durable_consumable()?;
        items::require()?;
        player_transactions::require()?;
        multi_entity_cas::require_player_output()?;
        multi_entity_cas::require_output()?;
        interaction::require_block_replacement_selection()?;
        containers::require_native_container_deliveries()?;
        loaded_worlds::require()?;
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
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: "abi_player_tx:cell_probe",
                    display_name: "Cell Transaction Probe",
                    carrier: "minecraft:stick",
                    model: "minecraft:item/stick",
                },
            )?;
        interaction.on_item_use_stages(reg, |args, _| {
            if args.item != "abi_player_tx:cell_probe" || args.phase != ItemUseStagePhase::Start {
                return ItemUseResult::Pass;
            }
            let passed = run_staged_cells(args).unwrap_or(false);
            moddedmc_api::info(&format!("abi staged cells passed={passed}"));
            ItemUseResult::Handled
        })?;
        reg.add_command("abi_atomic_give_run", "Test all-or-nothing insertion", 2)?;
        reg.add_command("abi_player_pair_run", "Test paired player slots", 3)?;
        reg.add_command("abi_player_output_run", "Test durable cell output", 4)?;
        reg.add_command("abi_native_place_run", "Test native container placement", 5)?;
        reg.add_command("abi_native_remote_run", "Test remote container delivery", 6)?;
        reg.add_command(
            "abi_placed_consume_run",
            "Test durable placed consumption",
            7,
        )?;
        reg.add_command(
            "abi_cross_world_player_pair_run",
            "Test cross-world paired slots",
            8,
        )?;
        reg.add_command("abi_cell_output", "Settle two cells and ground output", 9)?;
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_tick(reg, consumable_tick)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag == 9 {
            let passed = loaded_worlds::require()
                .ok()
                .and_then(|worlds| worlds.with_world("minecraft:overworld", run_cell_output))
                .flatten()
                .unwrap_or(false);
            moddedmc_api::info(&format!("abi cell output passed={passed}"));
            return i32::from(passed);
        }
        let passed = command
            .player
            .as_ref()
            .and_then(|p| {
                p.with_entity_context(|world, player| match tag {
                    3 | 8 => run_pair(&command, world, player, tag == 8),
                    4 => run_output(world, player),
                    5 => run_native_place(world, p),
                    6 => loaded_worlds::require()
                        .ok()?
                        .with_world("minecraft:the_nether", |source| run_remote(source, p))
                        .flatten(),
                    7 => {
                        CONSUMER.store(player.id(), Ordering::Release);
                        Some(true)
                    }
                    _ => run(tag, world, player),
                })
            })
            .flatten()
            .unwrap_or(false);
        moddedmc_api::info(&format!("abi player tx tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

fn consumable_tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let id = CONSUMER.swap(0, Ordering::AcqRel);
    if id == 0 {
        return;
    }
    let passed = entities::require()
        .ok()
        .and_then(|entities| entities.with_entity(world, id, |player| consume_once(world, player)))
        .flatten()
        .unwrap_or(false);
    moddedmc_api::info(&format!("abi placed consume passed={passed}"));
}

fn consume_once(world: World<'_>, player: Entity<'_>) -> Option<bool> {
    let source = world.entity_snapshot(POS)?;
    let mut ledger = read(&source.nbt)?;
    let Value::Compound(stack) = ledger.get("Meal")? else {
        return None;
    };
    let stack = encode(stack)?;
    let description = interaction::require_durable_consumable()
        .ok()?
        .describe(&stack)?;
    let remainder = read(&description.remainder)?;
    ledger.insert("Meal".into(), Value::Compound(remainder));
    let replacement = encode(&ledger)?;
    let consume = interaction::require_placed_consumable().ok()?;
    let attempt = |expected| {
        consume.finish(
            world,
            player,
            &stack,
            multi_entity_cas::Participant {
                position: POS,
                expected,
                replacement: &replacement,
            },
        )
    };
    let mut stale = source.clone();
    stale.incarnation = stale.incarnation.wrapping_add(1);
    if attempt(&stale) || world.entity_snapshot(POS)?.nbt != source.nbt {
        return Some(false);
    }
    moddedmc_api::info("abi placed consume: stale source left the ledger intact");
    Some(attempt(&source))
}

fn run_staged_cells(args: &ItemUse<'_, ItemUseStagePhase>) -> Option<bool> {
    let player = args.player?;
    let selected = player.player_selected_slot()?;
    let (slot, other) = if args.main_hand {
        (selected, 40)
    } else {
        (40, selected)
    };
    let stack = args.stack.read()?;
    let other_stack = player.player_inventory_stack(other).unwrap_or_default();
    let fields = read(&stack)?;
    if fields.get("count") != Some(&Value::Int(2)) {
        return Some(false);
    }
    let remainder = if args.creative {
        stack.clone()
    } else {
        encode(&with_count(&fields, 1))?
    };
    let stale = encode(&with_count(&fields, 3))?;
    let output = multi_entity_cas::require_player_cells().ok()?;
    let content = content::require().ok()?;
    let air = content.state("minecraft:air")?;
    let glass = content.state("minecraft:glass")?;
    let cell = |position, state| CellEdit {
        position,
        state,
        incarnation: 0,
        expected: None,
        replacement_state: glass,
        replacement: None,
    };
    let edit = |expected| SlotEdit {
        slot,
        expected,
        replacement: &remainder,
    };
    let diamond =
        fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:diamond","count":1i32})).ok()?;
    let drops = [diamond.as_slice()];
    let drops: &[&[u8]] = if args.main_hand || args.creative {
        &[]
    } else {
        &drops
    };
    let attempt = |slots: &[SlotEdit<'_>], cells: &[CellEdit<'_>]| {
        output.compare(args.world, player, slots, cells, drops)
    };
    if multi_entity_cas::require_player_output().ok()?.compare(
        args.world,
        player,
        &[edit(&stack)],
        &[cell(DESTINATION, air)],
        &[],
    ) || attempt(
        &[SlotEdit {
            slot: other,
            expected: &other_stack,
            replacement: &other_stack,
        }],
        &[cell(DESTINATION, air)],
    ) || attempt(&[edit(&stale)], &[cell(DESTINATION, air)])
        || attempt(
            &[edit(&stack)],
            &[cell(DESTINATION, content.state("minecraft:stone")?)],
        )
    {
        return Some(false);
    }
    let mut states = [0; 2];
    if !args.world.read(&[DESTINATION, SOURCE], &mut states)
        || states != [air; 2]
        || args.stack.count() != 2
        || player.player_inventory_stack(slot)? != stack
    {
        return Some(false);
    }
    moddedmc_api::info("abi staged cells: legacy, missing-hand, and stale preimages rejected");
    if !attempt(&[edit(&stack)], &[cell(DESTINATION, air)]) {
        return Some(false);
    }
    // Even an unchanged creative hand is consumed as a callback guard.
    let duplicate = SlotEdit {
        slot,
        expected: &remainder,
        replacement: &remainder,
    };
    Some(
        !attempt(&[duplicate], &[cell(SOURCE, air)])
            && args.world.read(&[DESTINATION, SOURCE], &mut states)
            && states == [glass, air]
            && args.stack.count() == if args.creative { 2 } else { 1 },
    )
}

fn run_cell_output(world: World<'_>) -> Option<bool> {
    let output = multi_entity_cas::require_output().ok()?;
    let source = world.entity_snapshot(SOURCE)?;
    let destination = world.entity_snapshot(DESTINATION)?;
    let mut stock = read(&source.nbt)?;
    let mut tray = read(&destination.nbt)?;
    let Value::Compound(stack) = stock.remove("Input")? else {
        return None;
    };
    if !exact_diamond(&stack, 7, 77) || tray.contains_key("Paid") {
        return None;
    }
    tray.insert("Paid".into(), Value::Compound(with_count(&stack, 4)));
    let after = encode(&stock)?;
    let received = encode(&tray)?;
    let two = encode(&with_count(&stack, 2))?;
    let mut byproduct = with_count(&stack, 1);
    byproduct.insert("id".into(), Value::String("minecraft:emerald".into()));
    let one = encode(&byproduct)?;
    let drops = [two.as_slice(), one.as_slice()];
    let attempt = |expected: &EntitySnapshot, stacks: &[&[u8]], pos| {
        output.compare(
            world,
            &[
                multi_entity_cas::Participant {
                    position: SOURCE,
                    expected: &source,
                    replacement: &after,
                },
                multi_entity_cas::Participant {
                    position: DESTINATION,
                    expected,
                    replacement: &received,
                },
            ],
            stacks,
            pos,
            [0.0; 3],
        )
    };
    let pos = [3004.5, 300.0, 3004.5];
    let mut stale = destination.clone();
    stale.incarnation = stale.incarnation.wrapping_add(1);
    if attempt(&stale, &drops, pos)
        || attempt(&destination, &[&two, &[1, 2]], pos)
        || attempt(&destination, &drops, [f64::NAN; 3])
        || world.entity_snapshot(SOURCE)?.nbt != source.nbt
        || world.entity_snapshot(DESTINATION)?.nbt != destination.nbt
    {
        return Some(false);
    }
    moddedmc_api::info("abi cell output refusals preserved both ledgers");
    Some(attempt(&destination, &drops, pos) && !attempt(&destination, &drops, pos))
}

fn run_output(world: World<'_>, player: Entity<'_>) -> Option<bool> {
    let output = multi_entity_cas::require_player_output().ok()?;
    let content = content::require().ok()?;
    let air = content.state("minecraft:air")?;
    let stone = content.state("minecraft:stone")?;
    let glass = content.state("minecraft:glass")?;
    let original = world.entity_snapshot(POS)?;
    let mut ledger = read(&original.nbt)?;
    let stack_bytes = player.player_inventory_stack(0)?;
    let stack = read(&stack_bytes)?;
    if !exact_diamond(&stack, 7, 31) {
        return Some(false);
    }
    ledger.insert("Paid".into(), Value::Compound(with_count(&stack, 1)));
    let saved = encode(&ledger)?;
    let remainder = encode(&with_count(&stack, 4))?;
    let drop = encode(&with_count(&stack, 2))?;
    let slots = [SlotEdit {
        slot: 0,
        expected: &stack_bytes,
        replacement: &remainder,
    }];
    let mut cells = [
        CellEdit {
            position: POS,
            state: original.state,
            incarnation: original.incarnation,
            expected: Some(&original.nbt),
            replacement_state: original.state,
            replacement: Some(&saved),
        },
        CellEdit {
            position: DESTINATION,
            state: stone,
            incarnation: 0,
            expected: None,
            replacement_state: glass,
            replacement: None,
        },
    ];
    if output.compare(world, player, &slots, &cells, &[&drop])
        || world.entity_snapshot(POS)?.nbt != original.nbt
        || player.player_inventory_stack(0)? != stack_bytes
    {
        return Some(false);
    }
    moddedmc_api::info("abi player output: stale cell left both sources intact");
    cells[1].state = air;
    Some(output.compare(world, player, &slots, &cells, &[&drop]))
}

fn run_native_place(world: World<'_>, player: &Player<'_>) -> Option<bool> {
    let content = content::require().ok()?;
    let air = content.state("minecraft:air")?;
    let barrel = content.state("minecraft:barrel[facing=north,open=false]")?;
    let containers = containers::require().ok()?;
    let deliveries = containers::require_native_container_deliveries().ok()?;
    let expected = containers.at(world, SOURCE, NO_FACE)?.stack(0)?;
    let mut source = [0];
    if !world.read(&[SOURCE], &mut source) {
        return Some(false);
    }
    Some(deliveries.place(
        world,
        player,
        NativeSlotDebit {
            position: SOURCE,
            state: source[0],
            slot: 0,
            face: NO_FACE,
            count: 1,
            expected: &expected,
        },
        (DESTINATION, air, barrel),
    ))
}

fn run_remote(world: World<'_>, player: &Player<'_>) -> Option<bool> {
    let expected = containers::require()
        .ok()?
        .at(world, REMOTE, NO_FACE)?
        .stack(0)?;
    let mut source = [0];
    if !world.read(&[REMOTE], &mut source) {
        return Some(false);
    }
    Some(
        containers::require_native_container_deliveries()
            .ok()?
            .to_inventory(
                world,
                player,
                NativeSlotDebit {
                    position: REMOTE,
                    state: source[0],
                    slot: 0,
                    face: NO_FACE,
                    count: 2,
                    expected: &expected,
                },
            ),
    )
}

fn run_pair(
    command: &Command<'_>,
    world: World<'_>,
    first: Entity<'_>,
    cross_world: bool,
) -> Option<bool> {
    let pair = player_transactions::require_player_pair_slots().ok()?;
    let cross = if cross_world {
        Some(player_transactions::require_cross_world_player_pair_slots().ok()?)
    } else {
        None
    };
    let commands = commands::require().ok()?;
    let mut passed = None;
    commands.online_player(command, "pair_peer", |other, second, _| {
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
            let second_edit = || SlotEdit {
                slot: 40,
                expected: &second_before,
                replacement: &second_after,
            };
            if cross.is_some() {
                if world.dimension_id() == other.dimension_id()
                    || pair.compare(world, first, first_edit(), second, second_edit())
                    || first.player_inventory_stack(0)? != first_before
                    || second.player_inventory_stack(40)? != second_before
                {
                    return Some(false);
                }
                moddedmc_api::info("abi player pair: v1 refused cross-world edits");
            }
            let compare = |edit| {
                if let Some(cross) = cross {
                    cross.compare(world, first, first_edit(), other, second, edit)
                } else {
                    pair.compare(world, first, first_edit(), second, edit)
                }
            };
            if compare(SlotEdit {
                slot: 40,
                expected: &second_after,
                replacement: &second_before,
            }) || first.player_inventory_stack(0)? != first_before
                || second.player_inventory_stack(40)? != second_before
            {
                return Some(false);
            }
            moddedmc_api::info("abi player pair: stale edit left both slots intact");
            Some(compare(second_edit()))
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
    if let Some(id) = args
        .stack
        .read()
        .and_then(|stack| read(&stack))
        .and_then(|stack| match stack.get("id") {
            Some(Value::String(id)) => Some(id.clone()),
            _ => None,
        })
        && matches!(
            id.as_str(),
            "minecraft:oak_log" | "minecraft:barrel" | "minecraft:torch"
        )
    {
        let passed = check_replacement_selection(args, &id).unwrap_or(false);
        moddedmc_api::info(&format!("abi replacement selection {id} passed={passed}"));
        return BlockUseResult::Success;
    }
    let passed = check_staged_use(args).unwrap_or(false);
    moddedmc_api::info(&format!(
        "abi staged tx main_hand={} passed={passed}",
        args.main_hand
    ));
    // Even PASS after a successful transaction must consume the old action.
    BlockUseResult::Pass
}

fn check_replacement_selection(args: &UseBlock<'_>, id: &str) -> Option<bool> {
    let before = args.world.entity_snapshot(args.position)?;
    let held = args.stack.read()?;
    let selector = match args.face {
        1 => Pos {
            y: args.position.y + 1,
            ..args.position
        },
        4 => Pos {
            x: args.position.x - 1,
            ..args.position
        },
        _ => return Some(false),
    };
    let api = interaction::require_block_replacement_selection().ok()?;
    let remote = Pos {
        x: args.position.x + 8,
        ..args.position
    };
    if api.select(args, remote, [0.5, 1.0, 0.5]).is_some() {
        return Some(false);
    }
    let selected = api.select(args, selector, [0.5, 1.0, 0.5]);
    let valid = match (id, selected) {
        ("minecraft:oak_log", Some(selected)) => {
            selected.state
                == content::require()
                    .ok()?
                    .state("minecraft:oak_log[axis=x]")?
                && selected.entity.is_none()
                && selected.place_sound == "block.wood.place"
        }
        ("minecraft:barrel", Some(selected)) => {
            let tag = read(&selected.entity?)?;
            tag.get("id") == Some(&Value::String("minecraft:barrel".into()))
                && tag.get("x") == Some(&Value::Int(args.position.x))
                && tag.get("y") == Some(&Value::Int(args.position.y))
                && tag.get("z") == Some(&Value::Int(args.position.z))
                && selected.place_sound == "block.wood.place"
        }
        ("minecraft:torch", None) => true,
        _ => false,
    };
    let after = args.world.entity_snapshot(args.position)?;
    Some(
        valid
            && before.state == after.state
            && before.incarnation == after.incarnation
            && before.nbt == after.nbt
            && args.stack.read()? == held,
    )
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

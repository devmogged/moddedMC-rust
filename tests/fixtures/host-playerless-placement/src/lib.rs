use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, abi,
    content::{self, Block, Content, State, World, WorldExtension, loaded_worlds},
    entities::{self, EntitiesExtension},
    multi_entity_cas::Participant,
};

struct Fixture;

const LEDGER: &str = "playerless_placement_probe:ledger";
static PENDING_JOURNAL: AtomicU64 = AtomicU64::new(0);
const SOURCE: Pos = Pos { x: 1, y: 150, z: 1 };

fn stack(id: &str, count: i32, axis: Option<&str>) -> Vec<u8> {
    let mut root = HashMap::from([
        ("id".to_owned(), Value::String(id.to_owned())),
        ("count".to_owned(), Value::Int(count)),
    ]);
    if let Some(axis) = axis {
        root.insert(
            "components".to_owned(),
            Value::Compound(HashMap::from([(
                "minecraft:block_state".to_owned(),
                Value::Compound(HashMap::from([(
                    "axis".to_owned(),
                    Value::String(axis.to_owned()),
                )])),
            )])),
        );
    }
    fastnbt::to_bytes(&root).unwrap()
}

fn named_chest() -> Vec<u8> {
    fastnbt::to_bytes(&HashMap::from([
        ("id".to_owned(), Value::String("minecraft:chest".to_owned())),
        ("count".to_owned(), Value::Int(1)),
        (
            "components".to_owned(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".to_owned(),
                Value::String("Automation Chest".to_owned()),
            )])),
        ),
    ]))
    .unwrap()
}

fn filled_container(id: &str) -> Vec<u8> {
    let item = Value::Compound(HashMap::from([
        (
            "id".to_owned(),
            Value::String("minecraft:diamond".to_owned()),
        ),
        ("count".to_owned(), Value::Int(7)),
    ]));
    fastnbt::to_bytes(&HashMap::from([
        ("id".to_owned(), Value::String(id.to_owned())),
        ("count".to_owned(), Value::Int(1)),
        (
            "components".to_owned(),
            Value::Compound(HashMap::from([
                (
                    "minecraft:custom_name".to_owned(),
                    Value::String("Durable Payload".to_owned()),
                ),
                (
                    "minecraft:container".to_owned(),
                    Value::List(vec![Value::Compound(HashMap::from([
                        ("slot".to_owned(), Value::Int(5)),
                        ("item".to_owned(), item),
                    ]))]),
                ),
            ])),
        ),
    ]))
    .unwrap()
}

fn pos(x: i32, z: i32) -> Pos {
    Pos { x, y: 150, z }
}

fn read(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [abi::UNLOADED_STATE];
    world.read(&[pos], &mut state).then_some(state[0])
}

fn check(world: World<'_>, api: Content, tag: u64) -> bool {
    if tag >= 2 {
        return journaled(world, api, tag);
    }
    if tag == 1 {
        let at = pos(1_000_000, 1_000_000);
        let before = read(world, at);
        let placed =
            world.place_block_item(at, 1, [0.5; 3], 0., 0., &stack("minecraft:stone", 1, None));
        return !placed && before == Some(abi::UNLOADED_STATE) && read(world, at) == before;
    }
    let mut passed = true;
    for (name, at, item, face, hit, axis, expected, state) in [
        (
            "stone",
            pos(0, 0),
            "minecraft:stone",
            1,
            [0.5; 3],
            None,
            true,
            "minecraft:stone",
        ),
        (
            "occupied",
            pos(1, 0),
            "minecraft:stone",
            1,
            [0.5; 3],
            None,
            false,
            "minecraft:glass",
        ),
        (
            "log face",
            pos(2, 0),
            "minecraft:oak_log",
            5,
            [0.5; 3],
            None,
            true,
            "minecraft:oak_log[axis=x]",
        ),
        (
            "log component",
            pos(3, 0),
            "minecraft:oak_log",
            1,
            [0.5; 3],
            Some("z"),
            true,
            "minecraft:oak_log[axis=z]",
        ),
        (
            "supported torch",
            pos(4, 0),
            "minecraft:torch",
            1,
            [0.5; 3],
            None,
            true,
            "minecraft:torch",
        ),
        (
            "unsupported torch",
            pos(5, 0),
            "minecraft:torch",
            1,
            [0.5; 3],
            None,
            false,
            "minecraft:air",
        ),
        (
            "waterlogged slab",
            pos(6, 2),
            "minecraft:oak_slab",
            1,
            [0.5; 3],
            None,
            true,
            "minecraft:oak_slab[type=bottom,waterlogged=true]",
        ),
        (
            "merge slab",
            pos(7, 0),
            "minecraft:oak_slab",
            1,
            [0.5; 3],
            None,
            true,
            "minecraft:oak_slab[type=double,waterlogged=false]",
        ),
        (
            "non-block",
            pos(8, 0),
            "minecraft:diamond",
            1,
            [0.5; 3],
            None,
            false,
            "minecraft:air",
        ),
        (
            "fluid bucket",
            pos(9, 0),
            "minecraft:water_bucket",
            1,
            [0.5; 3],
            None,
            false,
            "minecraft:air",
        ),
        (
            "firework",
            pos(10, 0),
            "minecraft:firework_rocket",
            1,
            [0.5; 3],
            None,
            false,
            "minecraft:air",
        ),
        (
            "entity obstruction",
            pos(11, 0),
            "minecraft:stone",
            1,
            [0.5; 3],
            None,
            false,
            "minecraft:air",
        ),
        (
            "out of border",
            pos(12, 0),
            "minecraft:stone",
            1,
            [0.5; 3],
            None,
            false,
            "minecraft:air",
        ),
    ] {
        let item = stack(item, 1, axis);
        let actual = world.place_block_item(at, face, hit, 0., 0., &item);
        let state_ok = api
            .state(state)
            .is_some_and(|expected| read(world, at) == Some(expected));
        moddedmc_api::info(&format!(
            "playerless placement {name}: actual={actual} expected={expected} state_ok={state_ok}"
        ));
        passed &= actual == expected && state_ok;
    }
    let at = pos(8, 0);
    let before = read(world, at);
    let stone = stack("minecraft:stone", 1, None);
    passed &= !world.place_block_item(at, 6, [0.5; 3], 0., 0., &stone);
    passed &= !world.place_block_item(at, 1, [f64::NAN, 0.5, 0.5], 0., 0., &stone);
    passed &= !world.place_block_item(at, 1, [0.5, 1.01, 0.5], 0., 0., &stone);
    passed &= !world.place_block_item(at, 1, [0.5; 3], f32::NAN, 0., &stone);
    passed &= !world.place_block_item(at, 1, [0.5; 3], 0., 91., &stone);
    passed &= !world.place_block_item(at, 1, [0.5; 3], 0., 0., &stack("minecraft:stone", 2, None));
    passed &= !world.place_block_item(at, 1, [0.5; 3], 0., 0., &[0]);
    let door = stack("minecraft:oak_door", 1, None);
    passed &= world.place_block_item(pos(0, 2), 1, [0.5; 3], 0., 0., &door);
    passed &= !world.place_block_item(pos(4, 2), 1, [0.5; 3], 0., 0., &door);
    passed &= world.place_block_item(pos(3, 2), 1, [0.5; 3], 0., 0., &named_chest());
    passed
        && before == read(world, at)
        && read(
            world,
            Pos {
                y: 151,
                ..pos(1, 0)
            },
        ) == api.state("minecraft:air")
}

fn journaled(world: World<'_>, api: Content, tag: u64) -> bool {
    let Some(before) = world.entity_snapshot(SOURCE) else {
        return false;
    };
    let Ok(mut nbt) = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt) else {
        return false;
    };
    let Some(Value::Int(count)) = nbt.get("Count") else {
        return false;
    };
    let count = *count;
    if count <= 0 {
        return false;
    }
    nbt.insert("Count".to_owned(), Value::Int(count - 1));
    let replacement = fastnbt::to_bytes(&nbt).unwrap();
    let edits = [Participant {
        position: SOURCE,
        expected: &before,
        replacement: &replacement,
    }];
    if tag >= 5 {
        let place = |at, item: &[u8], edits: &[Participant<'_>]| {
            world.place_block_item_plan_journaled(at, 1, [0.5; 3], 0., 0., item, edits)
        };
        let door = stack("minecraft:oak_door", 1, None);
        let (at, item) = match tag {
            5 => (pos(2, 3), stack("minecraft:stone", 1, None)),
            6 => (pos(3, 3), door.clone()),
            7 => (pos(4, 3), filled_container("minecraft:barrel")),
            8 => (pos(5, 3), filled_container("minecraft:shulker_box")),
            _ => return false,
        };
        if tag == 5 {
            let mut stale = before.clone();
            stale.incarnation = stale.incarnation.wrapping_add(1);
            let stale_edits = [Participant {
                position: SOURCE,
                expected: &stale,
                replacement: &replacement,
            }];
            let unchanged = [Participant {
                position: SOURCE,
                expected: &before,
                replacement: &before.nbt,
            }];
            if place(at, &item, &stale_edits)
                || place(at, &item, &unchanged)
                || place(SOURCE, &item, &edits)
                || place(pos(6, 3), &door, &edits)
                || place(pos(7, 3), &door, &edits)
                || place(pos(8, 3), &stack("minecraft:red_bed", 1, None), &edits)
                || place(pos(1_000_000, 1_000_000), &item, &edits)
                || read(world, at) != api.state("minecraft:short_grass")
                || world
                    .entity_snapshot(SOURCE)
                    .is_none_or(|now| now.nbt != before.nbt)
            {
                return false;
            }
        }
        if !place(at, &item, &edits) || place(pos(9, 3), &item, &edits) {
            return false;
        }
        return world
            .entity_snapshot(SOURCE)
            .and_then(|now| fastnbt::from_bytes::<HashMap<String, Value>>(&now.nbt).ok())
            .is_some_and(|nbt| nbt.get("Count") == Some(&Value::Int(count - 1)));
    }
    let stone = stack("minecraft:stone", 1, None);
    let place = |at, item: &[u8], edits: &[Participant<'_>]| {
        world.place_block_item_journaled(at, 1, [0.5; 3], 0., 0., item, edits)
    };
    let at = pos(
        if tag == 2 {
            2
        } else if tag == 3 {
            3
        } else {
            4
        },
        1,
    );
    if tag == 2 {
        let mut stale = before.clone();
        stale.incarnation = stale.incarnation.wrapping_add(1);
        let stale_edits = [Participant {
            position: SOURCE,
            expected: &stale,
            replacement: &replacement,
        }];
        let unchanged = [Participant {
            position: SOURCE,
            expected: &before,
            replacement: &before.nbt,
        }];
        if place(at, &stone, &[])
            || place(at, &stone, &stale_edits)
            || place(at, &stone, &unchanged)
            || place(SOURCE, &stone, &edits)
            || place(pos(5, 1), &stone, &edits)
            || place(at, &stack("minecraft:oak_door", 1, None), &edits)
            || read(world, at) != api.state("minecraft:air")
            || world
                .entity_snapshot(SOURCE)
                .is_none_or(|now| now.nbt != before.nbt)
        {
            return false;
        }
    }
    if !place(at, &stone, &edits) {
        return false;
    }
    let after = world.entity_snapshot(SOURCE);
    let count_ok = after
        .as_ref()
        .and_then(|now| fastnbt::from_bytes::<HashMap<String, Value>>(&now.nbt).ok())
        .is_some_and(|nbt| nbt.get("Count") == Some(&Value::Int(count - 1)));
    count_ok
        && read(world, at) == api.state("minecraft:stone")
        && !place(pos(6, 1), &stone, &edits)
        && read(world, pos(6, 1)) == api.state("minecraft:air")
}

fn tick(world: World<'_>, _: u64, _: &[content::ContentEvent]) {
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let tag = PENDING_JOURNAL.swap(0, Ordering::SeqCst);
    if tag < 2 {
        return;
    }
    let passed = content::require().is_ok_and(|api| journaled(world, api, tag));
    moddedmc_api::info(&format!(
        "playerless placement probe tag={tag} passed={passed}"
    ));
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::PlaceBlockItem)?;
        content::require()?.require_extension(WorldExtension::JournaledBlockItemPlacement)?;
        content::require()?.require_extension(WorldExtension::JournaledBlockItemPlacementPlan)?;
        content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        entities::require()?.require_extension(EntitiesExtension::Players)?;
        loaded_worlds::require().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_tick(reg, tick)?;
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_block(
                reg,
                &Block {
                    id: LEDGER,
                    display_name: "Placement Ledger",
                    entity: LEDGER,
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
        reg.add_command(
            "playerless_placement_probe",
            "Native item placement probe",
            0,
        )?;
        reg.add_command(
            "playerless_placement_unloaded",
            "Unloaded placement probe",
            1,
        )?;
        reg.add_command(
            "playerless_placement_debit",
            "Atomic placement debit probe",
            2,
        )?;
        reg.add_command(
            "playerless_placement_crash",
            "Atomic placement crash probe",
            3,
        )?;
        reg.add_command(
            "playerless_placement_retire",
            "Atomic placement retirement probe",
            4,
        )?;
        reg.add_command("playerless_plan_replace", "Durable replaceable cell", 5)?;
        reg.add_command("playerless_plan_door", "Durable door halves", 6)?;
        reg.add_command("playerless_plan_barrel", "Durable barrel image", 7)?;
        reg.add_command("playerless_plan_shulker", "Durable shulker image", 8)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag >= 2 {
            if PENDING_JOURNAL
                .compare_exchange(0, tag, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                command.reply("Playerless placement probe already queued");
                return 0;
            }
            command.reply("Playerless placement probe queued on world tick");
            return 1;
        }
        let (Ok(api), Ok(worlds), Ok(entities)) = (
            content::require(),
            loaded_worlds::require(),
            entities::require(),
        ) else {
            return 0;
        };
        let passed = worlds
            .with_world("minecraft:overworld", |world| {
                let mut before = entities.players(world);
                before.sort_unstable();
                let passed = check(world, api, tag);
                let mut after = entities.players(world);
                after.sort_unstable();
                let roster_ok = before == after;
                moddedmc_api::info(&format!(
                    "playerless placement roster unchanged={roster_ok} players={}",
                    before.len()
                ));
                passed && roster_ok
            })
            .unwrap_or(false);
        moddedmc_api::info(&format!(
            "playerless placement probe tag={tag} passed={passed}"
        ));
        command.reply(if passed {
            "Playerless placement PASS"
        } else {
            "Playerless placement FAIL"
        });
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "playerless_placement_probe");

use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    BlockEntityDef, Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_output::{self, ArchiveEdit, BreakContext, CellEdit},
    content::{self, Block, EntitySnapshot, State, World, WorldExtension},
    saved_data::{self, Key},
};

const LOWER: &str = "abi_multibreak:lower";
const UPPER: &str = "abi_multibreak:upper";
const WET: &str = "abi_multibreak:upper[waterlogged=true]";
const DRY: &str = "abi_multibreak:upper[waterlogged=false]";
const POSITIONS: [Pos; 2] = [
    Pos {
        x: 14,
        y: 151,
        z: 8,
    },
    Pos {
        x: 16,
        y: 151,
        z: 8,
    },
];
static ARCHIVE: OnceLock<Key> = OnceLock::new();

struct Fixture;

fn state<'a>(properties: &'a str, physical: &'a str) -> State<'a> {
    State {
        properties,
        physical,
        model: "minecraft:block/stone",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0., 0., 0., 1.],
        shape: &[],
    }
}

fn saved_stack(id: &str, count: i32) -> Vec<u8> {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(count)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([("Marker".into(), Value::Int(107))])),
            )])),
        ),
    ]))
    .unwrap()
}

fn pair(world: World<'_>) -> Option<(EntitySnapshot, u32, u32, u32)> {
    let content = content::require().ok()?;
    let mut states = [0; 2];
    let lower = world.entity_snapshot(POSITIONS[0])?;
    let wet = content.state(WET)?;
    if !world.read(&POSITIONS, &mut states)
        || states != [content.state(LOWER)?, wet]
        || lower.state != states[0]
        || lower.incarnation == 0
        || lower.nbt.is_empty()
        || world.entity_snapshot(POSITIONS[1]).is_some()
    {
        return None;
    }
    Some((
        lower,
        wet,
        content.state("minecraft:air")?,
        content.state("minecraft:water[level=0]")?,
    ))
}

fn edits(lower: &EntitySnapshot, wet: u32, air: u32, water: u32) -> [CellEdit<'_>; 2] {
    [
        CellEdit {
            position: POSITIONS[0],
            state: lower.state,
            incarnation: lower.incarnation,
            expected: Some(&lower.nbt),
            replacement_state: air,
            replacement: None,
        },
        CellEdit {
            position: POSITIONS[1],
            state: wet,
            incarnation: 0,
            expected: None,
            replacement_state: water,
            replacement: None,
        },
    ]
}

// Ordinary setblock is intentionally forbidden for journal-protected states.
// Seed them using the existing single-cell transaction, with a distinct setup
// stack that is excluded from the group-output assertions.
fn seed(world: World<'_>) -> bool {
    let content = content::require().unwrap();
    let output = block_output::require().unwrap();
    let air = content.state("minecraft:air").unwrap();
    let water = content.state("minecraft:water[level=0]").unwrap();
    let mut before = [0; 2];
    if !world.read(&POSITIONS, &mut before)
        || before[0] != air
        || ![air, water].contains(&before[1])
    {
        return false;
    }
    let p = POSITIONS[0];
    let nbt = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(LOWER.into())),
        ("x", Value::Int(p.x)),
        ("y", Value::Int(p.y)),
        ("z", Value::Int(p.z)),
        ("Marker", Value::Int(106)),
    ]))
    .unwrap();
    let paper = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:paper".into())),
        ("count", Value::Int(1)),
    ]))
    .unwrap();
    let lower = CellEdit {
        position: p,
        state: before[0],
        incarnation: 0,
        expected: None,
        replacement_state: content.state(LOWER).unwrap(),
        replacement: Some(&nbt),
    };
    let upper = CellEdit {
        position: POSITIONS[1],
        state: before[1],
        incarnation: 0,
        expected: None,
        replacement_state: content.state(WET).unwrap(),
        replacement: None,
    };
    output.item(world, lower, None, &paper)
        && output.item(world, upper, None, &paper)
        && pair(world).is_some()
}

fn reject_stale(world: World<'_>) -> bool {
    let Some((lower, wet, air, water)) = pair(world) else {
        return false;
    };
    let output = block_output::require().unwrap();
    let data = saved_data::require().unwrap();
    let key = *ARCHIVE.get().unwrap();
    let old = data.read(&world, key);
    let stack = saved_stack("minecraft:diamond", 3);
    let archive = || {
        Some(ArchiveEdit {
            key,
            expected: old.as_deref(),
            replacement: b"changed",
        })
    };
    let valid = || edits(&lower, wet, air, water);
    let mut stale = valid();
    stale[0].incarnation = lower.incarnation.wrapping_add(1);
    if output.break_cells(world, &stale, 1, &[&stack], archive()) {
        return false;
    }
    let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&lower.nbt).unwrap();
    fields.insert("Marker".into(), Value::Int(999));
    let wrong_nbt = fastnbt::to_bytes(&fields).unwrap();
    let mut stale = valid();
    stale[0].expected = Some(&wrong_nbt);
    if output.break_cells(world, &stale, 1, &[&stack], archive()) {
        return false;
    }
    let mut stale = valid();
    stale[1].state = content::require().unwrap().state(DRY).unwrap();
    stale[1].replacement_state = air;
    if output.break_cells(world, &stale, 1, &[&stack], archive()) {
        return false;
    }
    let mut duplicate = valid();
    duplicate[1].position = POSITIONS[0];
    if output.break_cells(world, &duplicate, 1, &[&stack], archive()) {
        return false;
    }
    let mut wrong_fluid = valid();
    wrong_fluid[1].replacement_state = air;
    if output.break_cells(world, &wrong_fluid, 1, &[&stack], archive()) {
        return false;
    }
    if output.break_cells(world, &valid(), 1, &[b"not nbt"], archive()) {
        return false;
    }
    if output.break_cells(world, &valid(), 2, &[&stack], archive()) {
        return false;
    }
    if output.break_cells(
        world,
        &valid(),
        1,
        &[&stack],
        Some(ArchiveEdit {
            key,
            expected: Some(b"wrong"),
            replacement: b"changed",
        }),
    ) {
        return false;
    }
    pair(world)
        .is_some_and(|(now, _, _, _)| now.incarnation == lower.incarnation && now.nbt == lower.nbt)
        && data.read(&world, key) == old
}

fn protected_break(event: BreakContext<'_>) -> bool {
    let Some((lower, wet, air, water)) = pair(event.world) else {
        return false;
    };
    if !POSITIONS.contains(&event.position)
        || event.state
            != if event.position == POSITIONS[0] {
                lower.state
            } else {
                wet
            }
    {
        return false;
    }
    let key = *ARCHIVE.get().unwrap();
    let before = saved_data::require().unwrap().read(&event.world, key);
    let mut next = before.clone().unwrap_or_default();
    next.push(if event.drop_items { 1 } else { 0 });
    let diamond = saved_stack("minecraft:diamond", 3);
    let emerald = saved_stack("minecraft:emerald", 2);
    let stacks: &[&[u8]] = if event.drop_items {
        &[&diamond, &emerald]
    } else {
        &[]
    };
    let ok = block_output::require().unwrap().break_cells(
        event.world,
        &edits(&lower, wet, air, water),
        1,
        stacks,
        Some(ArchiveEdit {
            key,
            expected: before.as_deref(),
            replacement: &next,
        }),
    );
    moddedmc_api::info(&format!(
        "abi multibreak protected player={} drop={} committed={ok}",
        event.player.is_some(),
        event.drop_items
    ));
    ok
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::Destroy)?;
        content.require_block_entityless()?;
        saved_data::require()?;
        block_output::require()?.require_multi_cell_break()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_block_entity(BlockEntityDef {
            id: LOWER.into(),
            state_version: 1,
            initial_state: b"fixture".to_vec(),
            tick_interval: None,
        })?;
        let content = content::require().unwrap();
        content.add_block(
            reg,
            &Block {
                id: LOWER,
                display_name: "Group base",
                entity: LOWER,
                item_model: "minecraft:item/stone",
                states: &[state("", "minecraft:stone")],
            },
            None,
        )?;
        content.add_block(
            reg,
            &Block {
                id: UPPER,
                display_name: "Group top",
                entity: "",
                item_model: "minecraft:item/stone",
                states: &[
                    state(
                        "waterlogged=false",
                        "minecraft:oak_slab[type=bottom,waterlogged=false]",
                    ),
                    state(
                        "waterlogged=true",
                        "minecraft:oak_slab[type=bottom,waterlogged=true]",
                    ),
                ],
            },
            None,
        )?;
        content.set_block_entityless(reg, UPPER)?;
        ARCHIVE
            .set(saved_data::require().unwrap().register(reg, "group")?)
            .map_err(|_| RegistrationError::DuplicateId)?;
        block_output::require()
            .unwrap()
            .protect_with_context(reg, protected_break)?;
        reg.add_command("abi_multibreak_reject", "Check rejected group removals", 0)?;
        reg.add_command("abi_multibreak_drop", "Destroy group from upper cell", 1)?;
        reg.add_command("abi_multibreak_nodrop", "Destroy group without drops", 2)?;
        reg.add_command("abi_multibreak_inspect", "Inspect group and archive", 3)?;
        reg.add_command("abi_multibreak_seed", "Seed protected test cells", 4)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Some(world) = content::require().unwrap().command_world(&command) else {
            return 0;
        };
        let passed = match tag {
            0 => reject_stale(world),
            1 => world.destroy(POSITIONS[1], true),
            2 => world.destroy(POSITIONS[0], false),
            3 => {
                let archive = saved_data::require()
                    .unwrap()
                    .read(&world, *ARCHIVE.get().unwrap());
                moddedmc_api::info(&format!(
                    "abi multibreak pair={} archive={archive:?}",
                    pair(world).is_some()
                ));
                true
            }
            4 => seed(world),
            _ => false,
        };
        moddedmc_api::info(&format!("abi multibreak tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_multibreak");

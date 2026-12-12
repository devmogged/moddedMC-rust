use std::sync::OnceLock;

use moddedmc_api::{
    BlockEntityDef, Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_output::{self, ArchiveEdit, BreakDecision, CellEdit, NonPlayerBreak},
    content::{self, Block, State, WorldExtension},
    player_transactions,
    saved_data::{self, Key},
};

const LOWER: &str = "abi_scopedbreak:lower";
const UPPER: &str = "abi_scopedbreak:upper";
const WET: &str = "abi_scopedbreak:upper[waterlogged=true]";
const PASS: &str = "abi_scopedbreak:pass";
const DENY: &str = "abi_scopedbreak:deny";
const PAIR: [Pos; 2] = [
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
const BLAST: [Pos; 2] = [
    Pos {
        x: 24,
        y: 151,
        z: 8,
    },
    Pos {
        x: 25,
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

fn settle(event: &NonPlayerBreak<'_>) -> Option<()> {
    let content = content::require().ok()?;
    let pair = if PAIR.contains(&event.position) {
        PAIR
    } else if BLAST.contains(&event.position) {
        BLAST
    } else {
        return None;
    };
    let mut states = [0; 2];
    if !event.world.read(&pair, &mut states)
        || states[0] != content.state(LOWER)?
        || ![content.state(UPPER)?, content.state(WET)?].contains(&states[1])
        || states[usize::from(event.position == pair[1])] != event.state
    {
        return None;
    }
    let lower = event.world.entity_snapshot(pair[0])?;
    if lower.state != states[0] || event.world.entity_snapshot(pair[1]).is_some() {
        return None;
    }
    // A mismatching state and unrelated vanilla cell are never valid loot members.
    if event.drops_at(pair[0], states[1]).is_some()
        || event
            .drops_at(pair[0], content.state("minecraft:stone")?)
            .is_some()
    {
        return None;
    }
    let stacks = event.drops_at(pair[0], states[0])?;
    if stacks.len() != usize::from(event.drop_items) {
        return None;
    }
    let stacks: Vec<_> = stacks.iter().map(Vec::as_slice).collect();
    let air = content.state("minecraft:air")?;
    let upper_fluid = if states[1] == content.state(WET)? {
        content.state("minecraft:water[level=0]")?
    } else {
        air
    };
    let cells = [
        CellEdit {
            position: pair[0],
            state: states[0],
            incarnation: lower.incarnation,
            expected: Some(&lower.nbt),
            replacement_state: air,
            replacement: None,
        },
        CellEdit {
            position: pair[1],
            state: states[1],
            incarnation: 0,
            expected: None,
            replacement_state: upper_fluid,
            replacement: None,
        },
    ];
    let key = *ARCHIVE.get()?;
    let before = player_transactions::require_archive_transfers()
        .ok()?
        .read(event.world, key)?;
    let mut next = before.clone().unwrap_or_default();
    next.push(u8::from(event.drop_items) + 2 * u8::from(event.explosion));
    block_output::require()
        .ok()?
        .break_cells(
            event.world,
            &cells,
            0,
            &stacks,
            Some(ArchiveEdit {
                key,
                expected: before.as_deref(),
                replacement: &next,
            }),
        )
        .then_some(())
}

fn on_break(event: NonPlayerBreak<'_>) -> BreakDecision {
    let content = content::require().unwrap();
    if Some(event.state) == content.state(PASS) {
        moddedmc_api::info("abi scopedbreak pass");
        return BreakDecision::Pass;
    }
    if Some(event.state) == content.state(DENY) {
        moddedmc_api::info("abi scopedbreak deny");
        return BreakDecision::Denied;
    }
    let committed = settle(&event).is_some();
    moddedmc_api::info(&format!(
        "abi scopedbreak drop={} explosion={} radius={:?} committed={committed}",
        event.drop_items, event.explosion, event.explosion_radius
    ));
    if committed {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::Destroy)?;
        content.require_extension(WorldExtension::TntExplosion)?;
        content.require_block_entityless()?;
        saved_data::require()?;
        player_transactions::require_archive_transfers()?;
        block_output::require()?.require_non_player_break()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().unwrap();
        reg.add_block_entity(BlockEntityDef {
            id: LOWER.into(),
            state_version: 1,
            initial_state: b"fixture".to_vec(),
            tick_interval: None,
        })?;
        content.add_block(
            reg,
            &Block {
                id: LOWER,
                display_name: "Scoped group base",
                entity: LOWER,
                item_model: "minecraft:item/stone",
                states: &[state("", "minecraft:glass")],
            },
            None,
        )?;
        content.add_block(
            reg,
            &Block {
                id: UPPER,
                display_name: "Scoped group top",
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
        for (id, label) in [(PASS, "Ordinary block"), (DENY, "Denied block")] {
            content.add_block(
                reg,
                &Block {
                    id,
                    display_name: label,
                    entity: "",
                    item_model: "minecraft:item/stone",
                    states: &[state("", "minecraft:glass")],
                },
                None,
            )?;
            content.set_block_entityless(reg, id)?;
        }
        ARCHIVE
            .set(saved_data::require().unwrap().register(reg, "group")?)
            .map_err(|_| RegistrationError::DuplicateId)?;
        block_output::require()
            .unwrap()
            .on_non_player_break(reg, on_break)?;
        reg.add_command("abi_scopedbreak_nodrop", "Destroy a pair without drops", 0)?;
        reg.add_command("abi_scopedbreak_drop", "Destroy a pair with drops", 1)?;
        reg.add_command("abi_scopedbreak_inspect", "Inspect the group archive", 2)?;
        reg.add_command("abi_scopedbreak_blast", "Explode the dry group", 3)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Some(world) = content::require().unwrap().command_world(&command) else {
            return 0;
        };
        let passed = match tag {
            0 => world.destroy(PAIR[1], false),
            1 => world.destroy(PAIR[1], true),
            2 => {
                let archive = saved_data::require()
                    .unwrap()
                    .read(&world, *ARCHIVE.get().unwrap());
                moddedmc_api::info(&format!("abi scopedbreak archive={archive:?}"));
                true
            }
            3 => world.tnt_explosion([24.5, 151.5, 8.5], 4.0, false) == Some(true),
            _ => false,
        };
        moddedmc_api::info(&format!("abi scopedbreak tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_scopedbreak");

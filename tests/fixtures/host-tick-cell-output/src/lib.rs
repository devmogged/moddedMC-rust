use std::{
    collections::HashMap,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_output::{self, CellEdit},
    content::{self, Block, EntitySnapshot, State, World, WorldExtension},
};

const SOURCE: &str = "abi_tick_cell_output:source";
const RESULT: &str = "abi_tick_cell_output:result";
const BEARING: &str = "abi_tick_cell_output:bearing";
const AT: Pos = Pos { x: 8, y: 150, z: 8 };
static REQUEST: AtomicU64 = AtomicU64::new(0);

static LIVE_IMAGE: OnceLock<EntitySnapshot> = OnceLock::new();

struct Fixture;

fn attempt(world: World<'_>, request: u64) -> Option<bool> {
    let api = content::require().ok()?;
    let source = world.entity_snapshot(AT)?;
    if source.state != api.state(SOURCE)? || source.incarnation == 0 {
        return None;
    }
    if request == 4 {
        let mut revised: HashMap<String, Value> = fastnbt::from_bytes(&source.nbt).ok()?;
        revised.insert("Revision".into(), Value::Int(2));
        let bytes = fastnbt::to_bytes(&revised).ok()?;
        if !world.compare_entity(AT, &source, &bytes) {
            return Some(false);
        }
        let current = world.entity_snapshot(AT)?;
        let saved: HashMap<String, Value> = fastnbt::from_bytes(&current.nbt).ok()?;
        if current.state != source.state
            || current.incarnation != source.incarnation
            || current.nbt == source.nbt
            || saved != revised
        {
            return Some(false);
        }
        return LIVE_IMAGE.set(source).ok().map(|()| true);
    }
    let source = if request == 5 {
        let old = LIVE_IMAGE.get()?;
        if old.incarnation != source.incarnation
            || old.state != source.state
            || old.nbt == source.nbt
        {
            return None;
        }
        old
    } else {
        &source
    };
    // Derive the only output from the durable preimage, not from a command argument.
    let fields: HashMap<String, Value> = fastnbt::from_bytes(&source.nbt).ok()?;
    let Value::Compound(held) = fields.get("Held")? else {
        return None;
    };
    let stack = fastnbt::to_bytes(held).ok()?;
    let target = if request == 1 { BEARING } else { RESULT };
    let mut incarnation = source.incarnation;
    if request == 2 {
        incarnation = incarnation.checked_add(1)?;
    }
    let edit = CellEdit {
        position: AT,
        state: source.state,
        incarnation,
        expected: Some(&source.nbt),
        replacement_state: api.state(target)?,
        replacement: None,
    };
    Some(
        block_output::require()
            .ok()?
            .break_drops(world, edit, &[&stack]),
    )
}

fn tick(world: World<'_>, _: u64, _: &[content::ContentEvent]) {
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let request = REQUEST.swap(0, Ordering::SeqCst);
    if request != 0 {
        // None means setup or decoding failed. It never counts as a guard refusal.
        moddedmc_api::info(&format!(
            "tick cell output request={request} committed={:?}",
            attempt(world, request)
        ));
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let api = content::require()?;
        api.require_extension(WorldExtension::ContentEntityTransaction)?;
        api.require_block_entityless()?;
        block_output::require()?.require_break_drops()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (id, name) in [
            (SOURCE, "Tick source"),
            (RESULT, "Entityless replacement"),
            (BEARING, "Entity-bearing replacement control"),
        ] {
            // The ordinary default creates a content block entity; only RESULT opts out.
            api.add_block(
                reg,
                &Block {
                    id,
                    display_name: name,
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
        }
        api.set_block_entityless(reg, RESULT)?;
        api.on_tick(reg, tick)?;
        for (name, tag) in [
            ("tick_cell_bad_destination", 1),
            ("tick_cell_stale", 2),
            ("tick_cell_settle", 3),
            ("tick_cell_capture_preimage", 4),
            ("tick_cell_use_old_preimage", 5),
        ] {
            reg.add_command(name, "Queue one tick-cell regression probe", tag)?;
        }
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if !(1..=5).contains(&tag)
            || REQUEST
                .compare_exchange(0, tag, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return 0;
        }
        command.reply("Tick-cell probe queued");
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_tick_cell_output");

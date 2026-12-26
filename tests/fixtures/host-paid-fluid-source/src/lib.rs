use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, abi,
    content::{self, Block, State, World, WorldExtension},
    fluid_world,
    multi_entity_cas::Participant,
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture;
const LEDGER_ID: &str = "paid_fluid_probe:ledger";
const fn pos(x: i32, z: i32) -> Pos {
    Pos { x, y: 300, z }
}
const LEDGER: Pos = pos(1025, 1025);
const AUDIT: Pos = pos(1025, 1026);
const WATER: Pos = pos(1027, 1025);
const LAVA: Pos = pos(1033, 1025);
const LOGGED: Pos = pos(1030, 1029);
const BLOCKED: Pos = pos(1033, 1029);
static PENDING: AtomicU64 = AtomicU64::new(0);
type Tag = HashMap<String, Value>;

fn read(world: World<'_>, at: Pos) -> Option<u32> {
    let mut state = [abi::UNLOADED_STATE];
    (world.read(&[at], &mut state) && state[0] != abi::UNLOADED_STATE).then_some(state[0])
}
fn value(tag: &Tag, key: &str) -> Option<i32> {
    match tag.get(key)? {
        Value::Int(n) => Some(*n),
        _ => None,
    }
}

fn run(world: World<'_>, tag: u64) -> Option<bool> {
    let (target, fluid, key) = match tag {
        1 | 10 => (WATER, "minecraft:water", "Water"),
        2 => (LAVA, "minecraft:lava", "Lava"),
        3 => (LOGGED, "minecraft:water", "Water"),
        _ => return None,
    };
    let ledger = world.entity_snapshot(LEDGER)?;
    let audit = world.entity_snapshot(AUDIT)?;
    let mut before: Tag = fastnbt::from_bytes(&ledger.nbt).ok()?;
    let mut audit_nbt: Tag = fastnbt::from_bytes(&audit.nbt).ok()?;
    let unchanged_value = value(&before, key)?;
    let amount = unchanged_value.checked_sub(1000)?;
    if amount < 0 {
        return Some(false);
    }
    let state = read(world, target)?;
    let blocked_state = read(world, BLOCKED)?;
    if state == blocked_state {
        return Some(false);
    }
    let mut paid = before.clone();
    paid.insert(key.into(), Value::Int(amount));
    let audit_next = value(&audit_nbt, "Transfers")?.checked_add(1)?;
    audit_nbt.insert("Transfers".into(), Value::Int(audit_next));
    let ledger_after = fastnbt::to_bytes(&paid).ok()?;
    let audit_after = fastnbt::to_bytes(&audit_nbt).ok()?;
    let edits = [
        Participant {
            position: LEDGER,
            expected: &ledger,
            replacement: &ledger_after,
        },
        Participant {
            position: AUDIT,
            expected: &audit,
            replacement: &audit_after,
        },
    ];
    let placement = fluid_world::require_machine_source_placement().ok()?;

    if tag == 10 {
        // Make the real previously captured participant stale while preserving its resource.
        // This separate non-crash arm proves an actual old NBT preimage is rejected.
        let revision = value(&before, "Revision")?.checked_add(1)?;
        before.insert("Revision".into(), Value::Int(revision));
        let changed = fastnbt::to_bytes(&before).ok()?;
        if !world.compare_entity(LEDGER, &ledger, &changed) {
            return Some(false);
        }
        let current = world.entity_snapshot(LEDGER)?;
        let current_nbt: Tag = fastnbt::from_bytes(&current.nbt).ok()?;
        if current.nbt == ledger.nbt
            || value(&current_nbt, "Revision")? != revision
            || value(&current_nbt, key)? != unchanged_value
        {
            return Some(false);
        }
        return Some(
            !placement.place(world, (target, state), fluid, &edits)
                && read(world, target) == Some(state)
                && world.entity_snapshot(LEDGER)?.nbt == current.nbt
                && world.entity_snapshot(AUDIT)?.nbt == audit.nbt,
        );
    }

    let mut stale = audit.clone();
    stale.incarnation = stale.incarnation.wrapping_add(1);
    let stale_edits = [
        Participant {
            position: LEDGER,
            expected: &ledger,
            replacement: &ledger_after,
        },
        Participant {
            position: AUDIT,
            expected: &stale,
            replacement: &audit_after,
        },
    ];
    // Wrong target preimage, a genuinely blocked native cell, and stale participant all
    // use the same intended resource debit, but none may move/charge anything.
    if placement.place(world, (target, blocked_state), fluid, &edits)
        || placement.place(world, (BLOCKED, blocked_state), fluid, &edits)
        || placement.place(world, (target, state), fluid, &stale_edits)
        || read(world, target) != Some(state)
        || read(world, BLOCKED) != Some(blocked_state)
        || world.entity_snapshot(LEDGER)?.nbt != ledger.nbt
        || world.entity_snapshot(AUDIT)?.nbt != audit.nbt
    {
        return Some(false);
    }
    Some(placement.place(world, (target, state), fluid, &edits))
}

fn tick(world: World<'_>, _: u64, _: &[content::ContentEvent]) {
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let tag = PENDING.swap(0, Ordering::SeqCst);
    if tag != 0 {
        moddedmc_api::info(&format!(
            "paid fluid probe tag={tag} passed={}",
            run(world, tag) == Some(true)
        ));
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        fluid_world::require_machine_source_placement().map(|_| ())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        api.on_tick(reg, tick)?;
        api.add_block(
            reg,
            &Block {
                id: LEDGER_ID,
                display_name: "Paid source test ledger",
                entity: LEDGER_ID,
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
        for (name, tag) in [
            ("pf_water", 1),
            ("pf_lava", 2),
            ("pf_logged", 3),
            ("pf_stale", 10),
        ] {
            reg.add_command(name, "Synthetic durable paid source placement", tag)?;
        }
        Ok(())
    }
    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if PENDING
            .compare_exchange(0, tag, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return 0;
        }
        command.reply("Paid fluid transfer queued for real world tick");
        1
    }
}
moddedmc_api::export_mod!(Fixture, id = "paid_fluid_probe");

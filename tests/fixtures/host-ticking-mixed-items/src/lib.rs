use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, abi,
    containers::{self, NO_FACE},
    content::{self, Block, EntitySnapshot, State, World, WorldExtension},
    multi_entity_cas::Participant,
};
use std::{
    collections::HashMap,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

struct Fixture;
const LEDGER_ID: &str = "ticking_mixed_probe:ledger";
const fn pos(x: i32, z: i32) -> Pos {
    Pos { x, y: 300, z }
}
const LEDGER: Pos = pos(1025, 1025);
const AUDIT: Pos = pos(1025, 1026);
const FURNACE: Pos = pos(1027, 1025);
const HOPPER: Pos = pos(1029, 1025);
const DOWN: u8 = 0;
const UP: u8 = 1;
const SIDE: u8 = 2;
static PENDING: AtomicU64 = AtomicU64::new(0);
static RETRY: Mutex<Option<Retry>> = Mutex::new(None);
const RETRY_TICKS: u8 = 100;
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

fn item(id: &str, count: i32, marked: bool) -> Option<Vec<u8>> {
    let mut nbt = Tag::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(count)),
        // Native exact stack admission requires the same canonical components compound,
        // including an empty one on an ordinary unmarked stack.
        ("components".into(), Value::Compound(Tag::new())),
    ]);
    if marked {
        nbt.insert(
            "components".into(),
            Value::Compound(Tag::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Tag::from([("Marker".into(), Value::Int(832))])),
            )])),
        );
    }
    fastnbt::to_bytes(&nbt).ok()
}

struct Operation {
    at: Pos,
    face: u8,
    key: &'static str,
    id: &'static str,
    insert: bool,
    marked: bool,
}

fn operation(tag: u64) -> Option<Operation> {
    let (at, face, key, id, insert, marked) = match tag {
        1 | 3 => (FURNACE, UP, "Ore", "minecraft:iron_ore", true, false),
        2 => (FURNACE, SIDE, "Coal", "minecraft:coal", true, false),
        4 => (
            FURNACE,
            DOWN,
            "Ingots",
            "minecraft:iron_ingot",
            false,
            false,
        ),
        5 => (HOPPER, UP, "Diamonds", "minecraft:diamond", true, true),
        6 => (HOPPER, DOWN, "Diamonds", "minecraft:diamond", false, true),
        _ => return None,
    };
    Some(Operation {
        at,
        face,
        key,
        id,
        insert,
        marked,
    })
}

// A successful page proves slot zero was actually readable. Its empty stack is not
// inferred from an unavailable inventory read.
fn observed_slot(container: &containers::Container<'_>) -> Option<Vec<u8>> {
    let page = container.page(0, 1)?;
    if page.next != 1 {
        return None;
    }
    match page.stacks.as_slice() {
        [] => Some(Vec::new()),
        [(0, stack)] => Some(stack.clone()),
        _ => None,
    }
}

fn same_entity(world: World<'_>, position: Pos, expected: &EntitySnapshot) -> bool {
    world.entity_snapshot(position).is_some_and(|now| {
        now.state == expected.state
            && now.incarnation == expected.incarnation
            && now.nbt == expected.nbt
    })
}

/// One already witnessed rejected attempt. Keep its actual preimages, not
/// a newly authorized debit. Only the isolated crash commands opt into this.
struct Retry {
    world_id: usize,
    remaining: u8,
    op: Operation,
    state: u32,
    expected: Vec<u8>,
    moved: Vec<u8>,
    ledger: EntitySnapshot,
    audit: EntitySnapshot,
    ledger_after: Vec<u8>,
    audit_after: Vec<u8>,
}

impl Retry {
    fn unchanged(&self, world: World<'_>) -> bool {
        world.id() == self.world_id
            && read(world, self.op.at) == Some(self.state)
            && same_entity(world, LEDGER, &self.ledger)
            && same_entity(world, AUDIT, &self.audit)
            && containers::require()
                .ok()
                .and_then(|api| api.at(world, self.op.at, self.op.face))
                .as_ref()
                .and_then(observed_slot)
                .as_ref()
                == Some(&self.expected)
    }

    fn attempt(self, world: World<'_>) -> bool {
        if !self.unchanged(world) {
            moddedmc_api::info(
                "ticking mixed later attempt refused: original preimage changed or unavailable",
            );
            return false;
        }
        let Ok(transfer) = containers::require_ticking_mixed_item_transfer() else {
            return false;
        };
        let edits = [
            Participant {
                position: LEDGER,
                expected: &self.ledger,
                replacement: &self.ledger_after,
            },
            Participant {
                position: AUDIT,
                expected: &self.audit,
                replacement: &self.audit_after,
            },
        ];
        moddedmc_api::info(
            "ticking mixed one later attempt: original state, native slot and complete cell preimages unchanged",
        );
        transfer.compare_at(
            world,
            self.op.at,
            self.op.face,
            0,
            self.state,
            &self.expected,
            &self.moved,
            self.op.insert,
            &edits,
        )
    }
}

fn run(world: World<'_>, request: u64) -> Option<bool> {
    let allow_retry = matches!(request, 11 | 15);
    let tag = if allow_retry { request - 10 } else { request };
    let op = operation(tag)?;
    let ledger = world.entity_snapshot(LEDGER)?;
    let audit = world.entity_snapshot(AUDIT)?;
    let mut ledger_nbt: Tag = fastnbt::from_bytes(&ledger.nbt).ok()?;
    let mut audit_nbt: Tag = fastnbt::from_bytes(&audit.nbt).ok()?;
    let delta = if op.insert { -1 } else { 1 };
    let amount = value(&ledger_nbt, op.key)?.checked_add(delta)?;
    if amount < 0 {
        return Some(false);
    }
    ledger_nbt.insert(op.key.into(), Value::Int(amount));
    let transfers = value(&audit_nbt, "Transfers")?.checked_add(1)?;
    audit_nbt.insert("Transfers".into(), Value::Int(transfers));
    let ledger_after = fastnbt::to_bytes(&ledger_nbt).ok()?;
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
    let mut stale_audit = audit.clone();
    stale_audit.incarnation = stale_audit.incarnation.wrapping_add(1);
    let stale = [
        Participant {
            position: LEDGER,
            expected: &ledger,
            replacement: &ledger_after,
        },
        Participant {
            position: AUDIT,
            expected: &stale_audit,
            replacement: &audit_after,
        },
    ];
    let state = read(world, op.at)?;
    let api = containers::require().ok()?;
    let container = api.at(world, op.at, op.face)?;
    let expected = if allow_retry {
        observed_slot(&container)?
    } else {
        container.stack(0).unwrap_or_default()
    };
    let moved = item(op.id, 1, op.marked)?;
    if tag == 3 {
        let prior: Tag = fastnbt::from_bytes(&expected).ok()?;
        if prior.get("id") != Some(&Value::String(op.id.into())) || value(&prior, "count")? <= 0 {
            return Some(false);
        }
    }
    let transfer = containers::require_ticking_mixed_item_transfer().ok()?;
    let impossible = item("minecraft:bedrock", 64, false)?;
    // A correct native face and exact live slot still must not commit stale content or native preimages.
    if transfer.compare(&container, 0, state, &expected, &moved, op.insert, &stale) {
        moddedmc_api::info("ticking mixed probe refused: accepted stale audit participant");
        return Some(false);
    }
    if transfer.compare(&container, 0, state, &impossible, &moved, op.insert, &edits) {
        moddedmc_api::info("ticking mixed probe refused: accepted wrong native preimage");
        return Some(false);
    }
    if transfer.compare_at(
        world,
        op.at,
        NO_FACE + 1,
        0,
        state,
        &expected,
        &moved,
        op.insert,
        &edits,
    ) {
        moddedmc_api::info("ticking mixed probe refused: accepted invalid native face");
        return Some(false);
    }
    // The actual native sided contract, not just an invalid slot number: ore cannot enter
    // fuel side, coal cannot enter output, and the bottom output is not an insertion slot.
    let wrong_face = match tag {
        1 | 3 => Some(SIDE),
        2 => Some(DOWN),
        4 => Some(UP),
        _ => None,
    };
    if let Some(face) = wrong_face {
        let wrong = api.at(world, op.at, face)?;
        let wrong_before = wrong.stack(0).unwrap_or_default();
        if transfer.compare(&wrong, 0, state, &wrong_before, &moved, op.insert, &edits) {
            moddedmc_api::info("ticking mixed probe refused: accepted wrong furnace side");
            return Some(false);
        }
        if wrong.stack(0).unwrap_or_default() != wrong_before {
            moddedmc_api::info("ticking mixed probe refused: wrong side changed slot");
            return Some(false);
        }
    }
    if container.stack(0).unwrap_or_default() != expected
        || world.entity_snapshot(LEDGER)?.nbt != ledger.nbt
        || world.entity_snapshot(AUDIT)?.nbt != audit.nbt
    {
        moddedmc_api::info("ticking mixed probe refused: a failed control changed a participant");
        return Some(false);
    }
    let applied = transfer.compare(&container, 0, state, &expected, &moved, op.insert, &edits);
    moddedmc_api::info(&format!(
        "ticking mixed probe valid tag={tag} committed={applied}"
    ));
    if !applied && allow_retry {
        let original = Retry {
            world_id: world.id(),
            remaining: RETRY_TICKS,
            op,
            state,
            expected,
            moved,
            ledger,
            audit,
            ledger_after,
            audit_after,
        };
        if !original.unchanged(world) {
            moddedmc_api::info("ticking mixed first refusal failed exact unchanged witness");
            return Some(false);
        }
        let mut next = RETRY.lock().unwrap_or_else(PoisonError::into_inner);
        if next.is_some() {
            return Some(false);
        }
        *next = Some(original);
        moddedmc_api::info(
            "ticking mixed first compare refused: exact unchanged original preimages; one later attempt armed",
        );
    }
    Some(applied)
}

fn tick(world: World<'_>, _: u64, _: &[content::ContentEvent]) {
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let due = {
        let mut next = RETRY.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(retry) = next.as_mut() {
            if retry.world_id != world.id() {
                next.take()
            } else if retry.remaining > 1 {
                retry.remaining -= 1;
                return;
            } else {
                next.take()
            }
        } else {
            None
        }
    };
    if let Some(retry) = due {
        let applied = retry.attempt(world);
        moddedmc_api::info(&format!(
            "ticking mixed one later attempt committed={applied}"
        ));
        return;
    }
    let tag = PENDING.swap(0, Ordering::SeqCst);
    if tag != 0 {
        let passed = run(world, tag) == Some(true);
        if RETRY
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
        {
            moddedmc_api::info(&format!("ticking mixed probe tag={tag} passed={passed}"));
        }
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        containers::require_ticking_mixed_item_transfer().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        api.on_tick(reg, tick)?;
        api.add_block(
            reg,
            &Block {
                id: LEDGER_ID,
                display_name: "Ticked transfer test ledger",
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
            ("tm_ore", 1),
            ("tm_fuel", 2),
            ("tm_live_ore", 3),
            ("tm_output", 4),
            ("tm_hopper_insert", 5),
            ("tm_hopper_extract", 6),
            ("tm_crash_ore", 11),
            ("tm_crash_hopper", 15),
        ] {
            reg.add_command(name, "Synthetic durable ticking native transfer", tag)?;
        }
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if RETRY
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
        {
            return 0;
        }
        if PENDING
            .compare_exchange(0, tag, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return 0;
        }
        command.reply("Ticking mixed transfer queued for real world tick");
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "ticking_mixed_probe");

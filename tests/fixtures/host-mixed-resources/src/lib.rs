mod guarded_source;

use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, abi,
    containers::{self, NO_FACE},
    content::{self, Block, State, World, WorldExtension},
    fluid_world,
    multi_entity_cas::Participant,
    services::{
        self,
        fluid_handlers::{PLAN_VERSION, PlanTable},
    },
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture;
const LEDGER: &str = "mixed_resource_probe:ledger";
const TANK: &str = "mixed_resource_probe:tank";
const SOURCE: Pos = pos(1, 1);
const AUDIT: Pos = pos(1, 2);
const WATER: &str = "minecraft:water";
const MARK: &[u8] = b"exact-fluid-components";
static PENDING: AtomicU64 = AtomicU64::new(0);
type Tag = HashMap<String, Value>;

const fn pos(x: i32, z: i32) -> Pos {
    Pos { x, y: 150, z }
}

fn read(world: World<'_>, at: Pos) -> Option<u32> {
    let mut state = [abi::UNLOADED_STATE];
    (world.read(&[at], &mut state) && state[0] != abi::UNLOADED_STATE).then_some(state[0])
}

fn stack(count: i32, name: &str) -> Vec<u8> {
    named_stack("minecraft:diamond", count, name)
}

fn named_stack(id: &str, count: i32, name: &str) -> Vec<u8> {
    fastnbt::to_bytes(&Tag::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(count)),
        (
            "components".into(),
            Value::Compound(Tag::from([(
                "minecraft:custom_name".into(),
                Value::String(name.into()),
            )])),
        ),
    ]))
    .unwrap()
}

fn value(tag: &Tag, key: &str) -> Option<i32> {
    match tag.get(key)? {
        Value::Int(n) => Some(*n),
        _ => None,
    }
}

fn count(stack: Option<Vec<u8>>) -> Option<i32> {
    match stack {
        Some(bytes) => value(&fastnbt::from_bytes::<Tag>(&bytes).ok()?, "count"),
        None => Some(0),
    }
}

unsafe extern "C" fn plan(
    _: u32,
    face: u8,
    image: abi::Str,
    fluid: abi::Str,
    components: abi::Str,
    amount: u32,
    insert: bool,
    out: abi::Sink,
) -> bool {
    // SAFETY: provider ABI borrows complete images and sink for this call.
    let (image, fluid, components) = unsafe { (image.bytes(), fluid.str(), components.bytes()) };
    if face != 1 || fluid != WATER || components != MARK {
        return false;
    }
    let Ok(mut tag) = fastnbt::from_bytes::<Tag>(image) else {
        return false;
    };
    if tag.get("id") != Some(&Value::String(TANK.into())) {
        return false;
    }
    let Some(current) = value(&tag, "Amount") else {
        return false;
    };
    let Ok(amount) = i32::try_from(amount) else {
        return false;
    };
    let Some(next) = (if insert {
        current.checked_add(amount)
    } else {
        current.checked_sub(amount)
    }) else {
        return false;
    };
    if amount <= 0 || !(0..=2000).contains(&next) {
        return false;
    }
    tag.insert("Amount".into(), Value::Int(next));
    let Ok(bytes) = fastnbt::to_bytes(&tag) else {
        return false;
    };
    // SAFETY: the host copies the replacement during the callback.
    unsafe { (out.put)(out.ctx, 0, abi::Str::new(&bytes)) };
    true
}
static PLAN: PlanTable = PlanTable {
    size: size_of::<PlanTable>(),
    plan,
};

fn run(world: World<'_>, operation: u64) -> Option<bool> {
    if (12..=19).contains(&operation) {
        return guarded_source::run(world, operation);
    }
    let before = world.entity_snapshot(SOURCE)?;
    let mut nbt: Tag = fastnbt::from_bytes(&before.nbt).ok()?;
    let (key, delta) = match operation {
        1 => ("ItemsCount", -4),
        2 => ("ItemsCount", 2),
        3 => ("ItemsCount", -2),
        4 => ("Fluid", -333),
        5 => ("Fluid", 333),
        6 => ("Fluid", -500),
        7 => ("Fluid", 500),
        8 => ("ItemsCount", -1),
        9 => ("Fluid", 1000),
        10 => ("ItemsCount", -2),
        11 => ("ItemsCount", 2),
        _ => return None,
    };
    let old = value(&nbt, key)?;
    let next = old.checked_add(delta)?;
    if next < 0 {
        return Some(false);
    }
    nbt.insert(key.into(), Value::Int(next));
    let replacement = fastnbt::to_bytes(&nbt).ok()?;
    let audit = world.entity_snapshot(AUDIT)?;
    let mut audit_nbt: Tag = fastnbt::from_bytes(&audit.nbt).ok()?;
    let audit_next = value(&audit_nbt, "Transfers")?.checked_add(1)?;
    audit_nbt.insert("Transfers".into(), Value::Int(audit_next));
    let audit_replacement = fastnbt::to_bytes(&audit_nbt).ok()?;
    let primary = Participant {
        position: SOURCE,
        expected: &before,
        replacement: &replacement,
    };
    let edits = [
        primary,
        Participant {
            position: AUDIT,
            expected: &audit,
            replacement: &audit_replacement,
        },
    ];
    let unchanged = [
        Participant {
            position: SOURCE,
            expected: &before,
            replacement: &before.nbt,
        },
        Participant {
            position: AUDIT,
            expected: &audit,
            replacement: &audit.nbt,
        },
    ];
    let mut stale = audit.clone();
    stale.incarnation = stale.incarnation.wrapping_add(1);
    let stale_edits = [
        Participant {
            position: SOURCE,
            expected: &before,
            replacement: &replacement,
        },
        Participant {
            position: AUDIT,
            expected: &stale,
            replacement: &audit_replacement,
        },
    ];
    if operation == 8 {
        let at = pos(7, 3);
        let state = read(world, at)?;
        let c = containers::require().ok()?.at(world, at, NO_FACE)?;
        let expected = c.stack(0)?;
        let transfer = containers::require_mixed_item_transfer().ok()?;
        let shulker = pos(8, 3);
        let shulker_state = read(world, shulker)?;
        let mut malformed: Tag = fastnbt::from_bytes(&stack(1, "Durable Diamond")).ok()?;
        malformed.insert("unexpected".into(), Value::Int(1));
        let malformed = fastnbt::to_bytes(&malformed).ok()?;
        let mut malformed_expected: Tag = fastnbt::from_bytes(&expected).ok()?;
        malformed_expected.insert("unexpected".into(), Value::Int(1));
        let malformed_expected = fastnbt::to_bytes(&malformed_expected).ok()?;
        let unloaded = [Participant {
            position: pos(1_000_000, 1_000_000),
            expected: &before,
            replacement: &replacement,
        }];
        return Some(
            count(Some(expected.clone()))? == 64
                && !transfer.compare(
                    &c,
                    0,
                    state,
                    &malformed_expected,
                    &stack(1, "Durable Diamond"),
                    false,
                    &edits,
                )
                && !transfer.compare(
                    &c,
                    0,
                    state,
                    &expected,
                    &stack(1, "Durable Diamond"),
                    true,
                    &edits,
                )
                && !transfer.compare_at(
                    world,
                    shulker,
                    1,
                    0,
                    shulker_state,
                    &[],
                    &malformed,
                    true,
                    &edits,
                )
                && !transfer.compare_at(
                    world,
                    shulker,
                    1,
                    0,
                    shulker_state,
                    &[],
                    &named_stack("minecraft:shulker_box", 1, "Invalid nested box"),
                    true,
                    &edits,
                )
                && !transfer.compare_at(
                    world,
                    shulker,
                    NO_FACE + 1,
                    0,
                    shulker_state,
                    &[],
                    &stack(1, "Durable Diamond"),
                    true,
                    &edits,
                )
                && !transfer.compare_at(
                    world,
                    shulker,
                    1,
                    0,
                    shulker_state,
                    &[],
                    &stack(1, "Durable Diamond"),
                    true,
                    &unloaded,
                )
                && c.stack(0) == Some(expected)
                && world.entity_snapshot(SOURCE)?.nbt == before.nbt
                && world.entity_snapshot(AUDIT)?.nbt == audit.nbt,
        );
    }
    if matches!(operation, 1..=3 | 10 | 11) {
        let at = match operation {
            3 => pos(4, 3),
            10 | 11 => pos(7, 3),
            _ => pos(2, 3),
        };
        let slot = match operation {
            3 => 27,
            10 | 11 => 1,
            _ => 0,
        };
        let state = read(world, at)?;
        let c = containers::require().ok()?.at(world, at, NO_FACE)?;
        let transfer = containers::require_mixed_item_transfer().ok()?;
        let expected = c.stack(slot).unwrap_or_default();
        let moved = stack(delta.abs(), "Durable Diamond");
        let insert = delta < 0;
        if operation == 1 {
            for invalid in [
                transfer.compare(&c, slot, state, &expected, &moved, insert, &stale_edits),
                transfer.compare(&c, slot, state, &expected, &moved, insert, &unchanged),
                transfer.compare(
                    &c,
                    slot,
                    state,
                    &stack(1, "Durable Diamond"),
                    &moved,
                    insert,
                    &edits,
                ),
                transfer.compare(
                    &c,
                    slot,
                    state,
                    &expected,
                    &stack(65, "Durable Diamond"),
                    insert,
                    &edits,
                ),
                transfer.compare_at(
                    world,
                    pos(1_000_000, 1_000_000),
                    NO_FACE,
                    slot,
                    state,
                    &expected,
                    &moved,
                    insert,
                    &edits,
                ),
            ] {
                if invalid {
                    return Some(false);
                }
            }
        }
        if operation == 10
            && (count(c.stack(slot))? != 62
                || transfer.compare(
                    &c,
                    slot,
                    state,
                    &expected,
                    &stack(4, "Durable Diamond"),
                    true,
                    &edits,
                )
                || c.stack(slot) != Some(expected.clone()))
        {
            return Some(false);
        }
        let expected_count = count(c.stack(slot))? - delta;
        if !transfer.compare(&c, slot, state, &expected, &moved, insert, &edits)
            || count(c.stack(slot))? != expected_count
            || transfer.compare(&c, slot, state, &expected, &moved, insert, &edits)
        {
            return Some(false);
        }
    } else {
        let at = if operation == 9 {
            pos(9, 3)
        } else if operation >= 6 {
            pos(6, 3)
        } else {
            pos(5, 3)
        };
        let state = read(world, at)?;
        let provider = if (6..=7).contains(&operation) {
            Some(world.entity_snapshot(at)?)
        } else {
            None
        };
        let components = if provider.is_some() { MARK } else { &[] };
        let transfer = fluid_world::require_mixed_transfer().ok()?;
        let insert = delta < 0;
        let amount = delta.unsigned_abs();
        if operation == 4 || operation == 6 {
            let unloaded = [Participant {
                position: pos(1_000_000, 1_000_000),
                expected: &before,
                replacement: &replacement,
            }];
            for invalid in [
                transfer.compare(
                    world,
                    pos(1_000_000, 1_000_000),
                    1,
                    state,
                    provider.as_ref(),
                    WATER,
                    components,
                    amount,
                    insert,
                    &edits,
                ),
                transfer.compare(
                    world,
                    at,
                    1,
                    state,
                    provider.as_ref(),
                    WATER,
                    components,
                    amount,
                    insert,
                    &unloaded,
                ),
                transfer.compare(
                    world,
                    at,
                    1,
                    state,
                    provider.as_ref(),
                    WATER,
                    components,
                    amount,
                    insert,
                    &stale_edits,
                ),
                transfer.compare(
                    world,
                    at,
                    1,
                    state,
                    provider.as_ref(),
                    WATER,
                    components,
                    amount,
                    insert,
                    &unchanged,
                ),
                transfer.compare(
                    world,
                    at,
                    1,
                    state,
                    provider.as_ref(),
                    "minecraft:lava",
                    components,
                    amount,
                    insert,
                    &edits,
                ),
                transfer.compare(
                    world,
                    at,
                    1,
                    state,
                    provider.as_ref(),
                    WATER,
                    components,
                    2501,
                    insert,
                    &edits,
                ),
                transfer.compare(
                    world,
                    at,
                    1,
                    state,
                    provider.as_ref(),
                    WATER,
                    b"wrong",
                    amount,
                    insert,
                    &edits,
                ),
            ] {
                if invalid {
                    return Some(false);
                }
            }
            if let Some(snapshot) = &provider {
                let mut stale = snapshot.clone();
                stale.incarnation = stale.incarnation.wrapping_add(1);
                if transfer.compare(
                    world,
                    at,
                    1,
                    state,
                    Some(&stale),
                    WATER,
                    components,
                    amount,
                    insert,
                    &edits,
                ) {
                    return Some(false);
                }
            }
            if operation == 6
                && transfer.compare(
                    world,
                    at,
                    0,
                    state,
                    provider.as_ref(),
                    WATER,
                    components,
                    amount,
                    insert,
                    &edits,
                )
            {
                return Some(false);
            }
        }
        if !transfer.compare(
            world,
            at,
            1,
            state,
            provider.as_ref(),
            WATER,
            components,
            amount,
            insert,
            &edits,
        ) || transfer.compare(
            world,
            at,
            1,
            state,
            provider.as_ref(),
            WATER,
            components,
            amount,
            insert,
            &edits,
        ) {
            return Some(false);
        }
    }
    let after = world.entity_snapshot(SOURCE)?;
    let audit_after = world.entity_snapshot(AUDIT)?;
    Some(
        value(&fastnbt::from_bytes::<Tag>(&after.nbt).ok()?, key) == Some(next)
            && value(
                &fastnbt::from_bytes::<Tag>(&audit_after.nbt).ok()?,
                "Transfers",
            ) == Some(audit_next),
    )
}

fn tick(world: World<'_>, _: u64, _: &[content::ContentEvent]) {
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let tag = PENDING.swap(0, Ordering::SeqCst);
    if tag != 0 {
        let passed = run(world, tag) == Some(true);
        moddedmc_api::info(&format!("mixed resource probe tag={tag} passed={passed}"));
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        containers::require_mixed_item_transfer()?;
        fluid_world::require_mixed_transfer().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        api.on_tick(reg, tick)?;
        for (id, display_name) in [(LEDGER, "Resource Ledger"), (TANK, "Resource Tank")] {
            api.add_block(
                reg,
                &Block {
                    id,
                    display_name,
                    entity: id,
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
        // SAFETY: static, immutable process-lifetime table with the advertised ABI.
        unsafe {
            services::require_host()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .publish(
                    reg,
                    "mixed_resource_probe:fluid_transfer_plan",
                    PLAN_VERSION,
                    (&raw const PLAN).cast(),
                )?
        };
        for (name, tag) in [
            ("mixed_insert", 1),
            ("mixed_extract", 2),
            ("mixed_double", 3),
            ("mixed_cauldron_fill", 4),
            ("mixed_cauldron_drain", 5),
            ("mixed_tank_fill", 6),
            ("mixed_tank_drain", 7),
            ("mixed_reject", 8),
            ("mixed_source_drain", 9),
            ("mixed_partial_fill", 10),
            ("mixed_partial_drain", 11),
            ("guarded_void_water", 12),
            ("guarded_void_lava", 13),
            ("guarded_void_refusals", 14),
            ("guarded_void_stale_policy", 15),
            ("guarded_void_disabled", 16),
            ("guarded_void_oil", 17),
            ("guarded_void_non_source", 18),
            ("guarded_void_callback_refusal", 19),
        ] {
            reg.add_command(name, "Mixed resource transaction probe", tag)?;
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
        command.reply("Mixed resource probe queued on world tick");
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "mixed_resource_probe");

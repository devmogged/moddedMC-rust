//! Synthetic game-only consumer of the paid native Minecraft rocket interface.
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    block_output::ArchiveEdit,
    content::{
        self, Block, ContentEvent, EntitySnapshot, State, World, WorldExtension, loaded_worlds,
    },
    multi_entity_cas::Participant,
    projectile_world,
    saved_data::{self, Key},
};
use std::{
    collections::HashMap,
    sync::{
        OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

const SITE: Pos = Pos {
    x: 3004,
    y: 160,
    z: 3004,
};
const SOURCE: Pos = Pos { x: 3003, ..SITE };
const MOUNTED: Pos = Pos { x: 3020, ..SITE };
const COLD: Pos = Pos {
    x: 12000,
    y: 160,
    z: 12000,
};
const EAST: u8 = 5;
const MARKER: i32 = 2057;
const ROCKET: &str = "minecraft:firework_rocket";
const SITE_ID: &str = "abi_machine_fireworks:site";
const SOURCE_ID: &str = "abi_machine_fireworks:ledger";

type Compound = HashMap<String, Value>;
static ARCHIVE: OnceLock<Key> = OnceLock::new();
static PENDING: AtomicU8 = AtomicU8::new(0);

struct Fixture;

fn read(bytes: &[u8]) -> Option<Compound> {
    fastnbt::from_bytes(bytes).ok()
}

fn encode(value: &Compound) -> Option<Vec<u8>> {
    fastnbt::to_bytes(value).ok()
}

fn count(stack: &Compound) -> Option<i32> {
    if stack.get("id") != Some(&Value::String(ROCKET.into())) {
        return None;
    }
    match stack.get("count")? {
        Value::Int(n) => Some(*n),
        _ => None,
    }
}

fn with_count(stack: &Compound, amount: i32) -> Compound {
    let mut next = stack.clone();
    next.insert("count".into(), Value::Int(amount));
    next
}

fn marked(stack: &Compound) -> bool {
    matches!(stack.get("components"), Some(Value::Compound(components))
        if matches!(components.get("minecraft:custom_data"), Some(Value::Compound(data))
            if data.get("ProbeMarker") == Some(&Value::Int(MARKER))))
}

fn synthetic_stock(marked: bool) -> Compound {
    let mut stack = Compound::from([
        ("id".into(), Value::String(ROCKET.into())),
        ("count".into(), Value::Int(2)),
        ("components".into(), Value::Compound(Compound::new())),
    ]);
    if marked {
        let explosion = Value::Compound(Compound::from([
            ("shape".into(), Value::String("star".into())),
            (
                "colors".into(),
                Value::IntArray(IntArray::new(vec![11743532])),
            ),
            (
                "fade_colors".into(),
                Value::IntArray(IntArray::new(vec![2437522])),
            ),
            ("has_trail".into(), Value::Byte(1)),
            ("has_twinkle".into(), Value::Byte(0)),
        ]));
        stack.insert(
            "components".into(),
            Value::Compound(Compound::from([
                (
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([("ProbeMarker".into(), Value::Int(MARKER))])),
                ),
                (
                    "minecraft:fireworks".into(),
                    Value::Compound(Compound::from([
                        ("flight_duration".into(), Value::Int(3)),
                        ("explosions".into(), Value::List(vec![explosion])),
                    ])),
                ),
            ])),
        );
    }
    stack
}

fn unchanged(world: World<'_>, pos: Pos, snapshot: &EntitySnapshot) -> bool {
    world.entity_snapshot(pos).is_some_and(|current| {
        current.state == snapshot.state
            && current.incarnation == snapshot.incarnation
            && current.nbt == snapshot.nbt
    })
}

fn stationary(world: World<'_>, refuse_only: bool) -> Option<bool> {
    let machine = projectile_world::require_machine_fireworks().ok()?;
    let site = world.entity_snapshot(SITE)?;
    let source = world.entity_snapshot(SOURCE)?;
    let mut stock = read(&source.nbt)?;
    let Value::Compound(stack) = stock.get("Stock")?.clone() else {
        return None;
    };
    if count(&stack) != Some(2) {
        return Some(false);
    }
    stock.insert("Stock".into(), Value::Compound(with_count(&stack, 1)));
    let after = encode(&stock)?;
    let unit = encode(&with_count(&stack, 1))?;
    let double = encode(&stack)?;
    let attempt =
        |source_preimage: &EntitySnapshot, site_preimage: &EntitySnapshot, face, bytes: &[u8]| {
            machine.place(
                world,
                (SITE, site.state, face),
                &[
                    Participant {
                        position: SITE,
                        expected: site_preimage,
                        replacement: &site.nbt,
                    },
                    Participant {
                        position: SOURCE,
                        expected: source_preimage,
                        replacement: &after,
                    },
                ],
                bytes,
            )
        };
    if refuse_only {
        let mut stale_source = source.clone();
        stale_source.incarnation = stale_source.incarnation.wrapping_add(1);
        let mut stale_site = site.clone();
        stale_site.incarnation = stale_site.incarnation.wrapping_add(1);
        return Some(
            !attempt(&stale_source, &site, EAST, &unit)
                && !attempt(&source, &stale_site, EAST, &unit)
                && !attempt(&source, &site, 4, &unit)
                && !attempt(&source, &site, EAST, &double)
                && !attempt(&source, &site, EAST, &[1, 2])
                && unchanged(world, SOURCE, &source)
                && unchanged(world, SITE, &site),
        );
    }
    Some(
        attempt(&source, &site, EAST, &unit)
            && !attempt(&source, &site, EAST, &unit)
            && unchanged(world, SITE, &site)
            && world
                .entity_snapshot(SOURCE)
                .and_then(|current| read(&current.nbt))
                == Some(stock),
    )
}

fn seed_archive(world: World<'_>, marked: bool) -> Option<bool> {
    let data = saved_data::require().ok()?;
    let key = *ARCHIVE.get()?;
    let bytes = encode(&synthetic_stock(marked))?;
    Some(
        data.commit(&world, key, &bytes) == Some(true)
            && data.read(&world, key).as_deref() == Some(bytes.as_slice()),
    )
}

fn mounted(world: World<'_>, refuse_only: bool) -> Option<bool> {
    let data = saved_data::require().ok()?;
    let key = *ARCHIVE.get()?;
    let machine = projectile_world::require_machine_fireworks().ok()?;
    let before = data.read(&world, key)?;
    let stock = read(&before)?;
    if count(&stock) != Some(2) {
        return Some(false);
    }
    let after = encode(&with_count(&stock, 1))?;
    let unit = encode(&with_count(&stock, 1))?;
    let stale = encode(&with_count(&stock, 3))?;
    let attempt = |expected: &[u8], site: Pos, face: [f64; 3], bytes: &[u8]| {
        machine.mounted(
            world,
            site,
            face,
            bytes,
            ArchiveEdit {
                key,
                expected: Some(expected),
                replacement: &after,
            },
        )
    };
    let face = [1., 0., 0.];
    if refuse_only {
        // No source may be debited for an unloaded outlet. Witness that this
        // region is actually absent rather than relying on the distance alone.
        let cold = world.block_state(COLD).is_none();
        moddedmc_api::info(&format!("abi rocket cold outlet unloaded={cold}"));
        return Some(
            cold && world.block_state(MOUNTED).is_some()
                && !attempt(&stale, MOUNTED, face, &unit)
                && !attempt(&before, COLD, face, &unit)
                && world.block_state(COLD).is_none()
                && !attempt(&before, MOUNTED, [2., 0., 0.], &unit)
                && !attempt(&before, MOUNTED, face, &before)
                && data.read(&world, key).as_deref() == Some(before.as_slice()),
        );
    }
    Some(
        attempt(&before, MOUNTED, face, &unit)
            && !attempt(&before, MOUNTED, face, &unit)
            && data.read(&world, key).as_deref() == Some(after.as_slice()),
    )
}

fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    if world.dimension_id() != Some("minecraft:overworld") {
        return;
    }
    let action = PENDING.swap(0, Ordering::AcqRel);
    let result = match action {
        1 => seed_archive(world, false),
        2 => seed_archive(world, true),
        3 => stationary(world, true),
        4 => stationary(world, false),
        5 => mounted(world, true),
        6 => mounted(world, false),
        _ => return,
    };
    moddedmc_api::info(&format!(
        "abi rocket action={action} passed={}",
        result.unwrap_or(false)
    ));
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_extension(WorldExtension::ContentEntityTransaction)?;
        loaded_worlds::require()?;
        saved_data::require()?;
        projectile_world::require_machine_fireworks()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let invalid = RegistrationError::InvalidDefinition;
        let content = content::require().map_err(|_| invalid)?;
        for (id, properties) in [(SITE_ID, "facing=east"), (SOURCE_ID, "")] {
            content.add_block(
                reg,
                &Block {
                    id,
                    display_name: "Synthetic Transaction Fixture",
                    entity: id,
                    item_model: "minecraft:item/stone",
                    states: &[State {
                        properties,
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
        let key = saved_data::require()
            .map_err(|_| invalid)?
            .register(reg, "stock")?;
        ARCHIVE.set(key).map_err(|_| invalid)?;
        for (name, tag) in [
            ("abi_rocket_seed_default", 1),
            ("abi_rocket_seed_marked", 2),
            ("abi_rocket_stationary_refuse", 3),
            ("abi_rocket_stationary_fire", 4),
            ("abi_rocket_mounted_refuse", 5),
            ("abi_rocket_mounted_fire", 6),
            ("abi_rocket_inspect_archive", 7),
        ] {
            reg.add_command(name, "Observe synthetic in-game paid rocket custody", tag)?;
        }
        content.on_tick(reg, tick)?;
        moddedmc_api::info("abi_machine_fireworks ready");
        Ok(())
    }

    fn command(&self, tag: u64, _: Command<'_>) -> i32 {
        if tag == 7 {
            let sample = loaded_worlds::require()
                .ok()
                .and_then(|worlds| {
                    worlds.with_world("minecraft:overworld", |world| {
                        let bytes = saved_data::require().ok()?.read(&world, *ARCHIVE.get()?)?;
                        let stock = read(&bytes)?;
                        Some((count(&stock)?, marked(&stock)))
                    })
                })
                .flatten();
            if let Some((amount, marked)) = sample {
                moddedmc_api::info(&format!(
                    "abi rocket archive count={amount} marked={marked}"
                ));
                return 1;
            }
            return 0;
        }
        let Ok(action) = u8::try_from(tag) else {
            return 0;
        };
        i32::from(
            matches!(action, 1..=6)
                && PENDING
                    .compare_exchange(0, action, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok(),
        )
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_machine_fireworks");

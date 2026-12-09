use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry, abi,
    content::{self, Block, ContentEvent, State, World},
    items::{self, Item},
    services::{self, fluid_handlers, item_fluid},
};

const PROBE: Pos = Pos { x: 4, y: 150, z: 5 };
const MAIN: Pos = Pos { x: 5, y: 150, z: 5 };
const INPUT: Pos = Pos { x: 5, y: 150, z: 4 };
const OUTPUT: Pos = Pos { x: 9, y: 150, z: 5 };
const WATER: &str = "minecraft:water";
const WEST: u8 = 4;
const VESSEL: &str = "storage-fluid-routing-probe:water_vessel";
const EMPTY_FIRST: &str = "storage-fluid-routing-probe:empty_first";
const COMPONENT_WATER: &str = "storage-fluid-routing-probe:component_water";
const SIDED_TANK: &str = "storage_probe:sided_tank";
const NORTH: u8 = 2;
const SOUTH: u8 = 3;
const CAPACITY: u32 = 2_000;

static BLOCK_FLUID: fluid_handlers::ResourceTable = fluid_handlers::ResourceTable {
    base: fluid_handlers::Table {
        size: size_of::<fluid_handlers::ResourceTable>(),
        query: query_tank,
        transfer: simulate_tank,
    },
    query_resources: query_resources,
};

static BLOCK_PLAN: fluid_handlers::PlanTable = fluid_handlers::PlanTable {
    size: size_of::<fluid_handlers::PlanTable>(),
    plan: plan_tank,
};

type Data = HashMap<String, Value>;

fn read_tank(raw: &[u8]) -> Option<(Data, u32)> {
    let data: Data = fastnbt::from_bytes(raw).ok()?;
    if data.get("id") != Some(&Value::String(SIDED_TANK.into())) {
        return None;
    }
    let amount = match data.get("water") {
        None => 0,
        Some(Value::Int(n)) => u32::try_from(*n).ok()?,
        _ => return None,
    };
    (amount <= CAPACITY).then_some((data, amount))
}

fn component_patch(data: &Data, amount: u32) -> Vec<u8> {
    if amount > 0 && data.get("component") == Some(&Value::Byte(1)) {
        fastnbt::to_bytes(&fastnbt::nbt!({"fixture": 1i32})).unwrap_or_default()
    } else {
        Vec::new()
    }
}

fn quote(data: &Data, stored: u32, face: u8, requested: u32, insert: bool) -> u32 {
    if data.get("component") == Some(&Value::Byte(1)) {
        return 0;
    }
    match (face, insert) {
        (NORTH, false) => stored.min(requested),
        (SOUTH, true) => (CAPACITY - stored).min(requested),
        _ => 0,
    }
}

unsafe extern "C" fn query_tank(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut std::ffi::c_void,
    visit: fluid_handlers::TankVisit,
) -> bool {
    // SAFETY: the host borrows world and visitor context for this call.
    unsafe {
        services::with_borrowed_world(raw, |world| {
            let Some((_, amount)) = world
                .entity_snapshot(pos)
                .and_then(|snapshot| read_tank(&snapshot.nbt))
            else {
                return false;
            };
            if !matches!(face, NORTH | SOUTH) {
                return false;
            }
            visit(
                ctx,
                if amount == 0 { "".into() } else { WATER.into() },
                amount,
                CAPACITY,
            );
            true
        })
    }
    .unwrap_or(false)
}

unsafe extern "C" fn query_resources(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut std::ffi::c_void,
    visit: item_fluid::Visit,
) -> bool {
    // SAFETY: world and visitor data are borrowed for the duration of the call.
    unsafe {
        services::with_borrowed_world(raw, |world| {
            let Some((data, amount)) = world
                .entity_snapshot(pos)
                .and_then(|snapshot| read_tank(&snapshot.nbt))
            else {
                return false;
            };
            if !matches!(face, NORTH | SOUTH) {
                return false;
            }
            let components = component_patch(&data, amount);
            visit(
                ctx,
                if amount == 0 { "".into() } else { WATER.into() },
                abi::Str::new(&components),
                amount,
                CAPACITY,
            );
            true
        })
    }
    .unwrap_or(false)
}

unsafe extern "C" fn simulate_tank(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    fluid: abi::Str,
    requested: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    // The fixture deliberately permits only the pure planning path for commits.
    // SAFETY: the host borrows the world and the fluid identifier for this call.
    if !simulate || unsafe { fluid.str() } != WATER {
        return 0;
    }
    unsafe {
        services::with_borrowed_world(raw, |world| {
            world
                .entity_snapshot(pos)
                .and_then(|snapshot| read_tank(&snapshot.nbt))
                .map_or(0, |(data, stored)| {
                    quote(&data, stored, face, requested, insert)
                })
        })
    }
    .unwrap_or(0)
}

unsafe extern "C" fn plan_tank(
    _: u32,
    face: u8,
    entity: abi::Str,
    fluid: abi::Str,
    components: abi::Str,
    amount: u32,
    insert: bool,
    out: abi::Sink,
) -> bool {
    // SAFETY: the host borrows the preimage, fluid identity and sink for this call.
    if amount == 0 || components.len != 0 || unsafe { fluid.str() } != WATER {
        return false;
    }
    let Some((mut data, stored)) = read_tank(unsafe { entity.bytes() }) else {
        return false;
    };
    if quote(&data, stored, face, amount, insert) != amount {
        return false;
    }
    data.insert(
        "water".into(),
        Value::Int(if insert {
            stored + amount
        } else {
            stored - amount
        } as i32),
    );
    let Ok(next) = fastnbt::to_bytes(&data) else {
        return false;
    };
    unsafe { (out.put)(out.ctx, 0, abi::Str::new(&next)) };
    true
}

static ITEM_FLUID: item_fluid::Table = item_fluid::Table {
    size: size_of::<item_fluid::Table>(),
    inspect: inspect_item,
    plan: reject_transfer,
};

unsafe extern "C" fn inspect_item(
    raw: abi::Str,
    ctx: *mut std::ffi::c_void,
    visit: item_fluid::Visit,
) -> bool {
    // SAFETY: the caller lends the item stack for the duration of inspection.
    let Ok(stack) = fastnbt::from_bytes::<HashMap<String, Value>>(unsafe { raw.bytes() }) else {
        return false;
    };
    let Some(Value::String(id)) = stack.get("id") else {
        return false;
    };
    let components = match id.as_str() {
        VESSEL | EMPTY_FIRST => Vec::new(),
        COMPONENT_WATER => match fastnbt::to_bytes(&fastnbt::nbt!({"fixture": 1i32})) {
            Ok(bytes) => bytes,
            Err(_) => return false,
        },
        _ => return false,
    };
    // SAFETY: the synchronous visitor borrows the resource descriptions and context.
    unsafe {
        if id == EMPTY_FIRST {
            visit(ctx, "".into(), "".into(), 0, 1_000);
        }
        visit(ctx, WATER.into(), abi::Str::new(&components), 500, 1_000);
    }
    true
}

unsafe extern "C" fn reject_transfer(
    _: abi::Str,
    _: abi::Str,
    _: abi::Str,
    _: u32,
    _: bool,
    _: abi::Sink,
) -> u32 {
    0
}

struct Probe;

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        fluid_handlers::require()?;
        items::require()?;
        services::require_host()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (id, display_name) in [
            (VESSEL, "Water vessel"),
            (EMPTY_FIRST, "Empty first chamber"),
            (COMPONENT_WATER, "Component water vessel"),
        ] {
            items.add_item(
                reg,
                &Item {
                    id,
                    display_name,
                    carrier: "minecraft:glass_bottle",
                    model: "minecraft:item/glass_bottle",
                },
            )?;
        }
        let services =
            services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the immutable table implements v1 and lives until process exit.
        unsafe {
            services.publish(
                reg,
                "storage-fluid-routing-probe:item_fluid",
                item_fluid::VERSION,
                (&raw const ITEM_FLUID).cast(),
            )?;
            services.publish(
                reg,
                "storage-fluid-routing-probe:fluid_handlers",
                fluid_handlers::VERSION,
                (&raw const BLOCK_FLUID).cast(),
            )?;
            services.publish(
                reg,
                "storage-fluid-routing-probe:fluid_transfer_plan",
                fluid_handlers::PLAN_VERSION,
                (&raw const BLOCK_PLAN).cast(),
            )?;
        }
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        const ID: &str = "storage_probe:fluid_routing";
        for (id, display_name) in [
            (ID, "Storage fluid routing probe"),
            (SIDED_TANK, "Sided fluid tank"),
        ] {
            content.add_block(
                reg,
                &Block {
                    id,
                    display_name,
                    entity: id,
                    item_model: "minecraft:block/stone",
                    states: &[State {
                        properties: "opaque=true",
                        physical: "minecraft:stone",
                        model: "minecraft:block/stone",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
        }
        content.on_tick(reg, tick)
    }
}

fn tick(world: World<'_>, _: u64, _: &[ContentEvent]) {
    let Some(probe) = world.entity_snapshot(PROBE) else {
        return;
    };
    let Ok(mut data) = fastnbt::from_bytes::<HashMap<String, Value>>(&probe.nbt) else {
        return;
    };
    if data.get("probe") != Some(&Value::Int(1)) {
        return;
    }
    let ok = exercise(world) == Some(true);
    data.insert("probe".into(), Value::Int(if ok { 2 } else { -1 }));
    if let Ok(saved) = fastnbt::to_bytes(&data) {
        world.compare_entity(PROBE, &probe, &saved);
    }
    if !ok {
        moddedmc_api::error("Storage fluid routing probe rejected a transfer");
    }
}

fn exercise(world: World<'_>) -> Option<bool> {
    let fluids = fluid_handlers::require().ok()?;
    let before = fluids.tanks(world, MAIN, WEST)?;
    if before.len() != 2
        || before[0].amount != 0
        || before[1].amount != 7_500
        || before[1].fluid != WATER
        || fluids.tanks(world, OUTPUT, WEST)? != before
        || fluids.insert(world, OUTPUT, WEST, WATER, 1, false) != 0
        || fluids.extract(world, INPUT, WEST, WATER, 1, false) != 0
        || fluids.insert(world, INPUT, WEST, WATER, 1_000, true) != 1_000
        || fluids.tanks(world, MAIN, WEST)? != before
        || fluids.insert(world, INPUT, WEST, WATER, 1_000, false) != 1_000
    {
        return Some(false);
    }
    let after = fluids.tanks(world, MAIN, WEST)?;
    Some(
        after.len() == 2
            && after[0].amount == 500
            && after[1].amount == 8_000
            && fluids.extract(world, OUTPUT, WEST, WATER, 8_000, false) == 8_000,
    )
}

moddedmc_api::export_mod!(Probe);

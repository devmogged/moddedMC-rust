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
        }
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        const ID: &str = "storage_probe:fluid_routing";
        content.add_block(
            reg,
            &Block {
                id: ID,
                display_name: "Storage fluid routing probe",
                entity: ID,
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

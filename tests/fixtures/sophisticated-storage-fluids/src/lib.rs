use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, ContentEvent, State, World},
    services::fluid_handlers,
};

const PROBE: Pos = Pos { x: 4, y: 150, z: 5 };
const MAIN: Pos = Pos { x: 5, y: 150, z: 5 };
const INPUT: Pos = Pos { x: 5, y: 150, z: 4 };
const OUTPUT: Pos = Pos { x: 9, y: 150, z: 5 };
const WATER: &str = "minecraft:water";
const WEST: u8 = 4;

struct Probe;

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        fluid_handlers::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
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

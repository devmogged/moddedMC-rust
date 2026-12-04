//! Independently exercises opted-in and legacy content tick registration.
use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, State, World, WorldExtension},
};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

static CONTENT: OnceLock<Content> = OnceLock::new();
static OBSERVED: Mutex<(u32, u64)> = Mutex::new((0, 0));
const LEGACY: bool = cfg!(feature = "legacy");
const ID: &str = if LEGACY {
    "abi_nbt_legacy:cell"
} else {
    "abi_nbt:cell"
};
const POS: Pos = Pos {
    x: if LEGACY { 2 } else { 0 },
    y: 150,
    z: 0,
};
const MARKER: Pos = Pos { x: 0, y: 150, z: 2 };

fn value(nbt: &[u8]) -> Option<i32> {
    match fastnbt::from_bytes::<HashMap<String, Value>>(nbt)
        .ok()?
        .get("energy")?
    {
        Value::Int(value) => Some(*value),
        _ => None,
    }
}

fn payload(energy: i32) -> Vec<u8> {
    fastnbt::to_bytes(&HashMap::from([("energy", Value::Int(energy))])).unwrap()
}

fn tick(world: World<'_>, _: u64, events: &[ContentEvent]) {
    for event in events
        .iter()
        .filter(|event| event.reason == content::EXTERNAL_NBT_CHANGED)
    {
        if LEGACY || event.position != POS || event.state != event.previous {
            moddedmc_api::error("abi_nbt unexpected external event");
            continue;
        }
        let Some(snapshot) = world.entity_snapshot(POS) else {
            moddedmc_api::error("abi_nbt missing live entity");
            continue;
        };
        let Some(energy) = value(&snapshot.nbt) else {
            moddedmc_api::error("abi_nbt missing energy");
            continue;
        };
        if snapshot.state != event.state {
            moddedmc_api::error("abi_nbt state mismatch");
            continue;
        }
        let mut observed = OBSERVED.lock().unwrap();
        observed.0 += 1;
        observed.1 = snapshot.incarnation;
        let marker = match energy {
            121 => "minecraft:gold_block",
            123 => "minecraft:diamond_block",
            _ => "minecraft:redstone_block",
        };
        let state = CONTENT.get().unwrap().state(marker).unwrap();
        if world.write(&[BlockUpdate {
            position: MARKER,
            state,
            flags: content::UPDATE_ALL,
        }]) != 1
        {
            moddedmc_api::error("abi_nbt marker write failed");
        }
        moddedmc_api::info(&format!(
            "abi_nbt notified count={} energy={energy}",
            observed.0
        ));
    }
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let api = content::require()?;
        api.require_extension(WorldExtension::ContentEntityTransaction)?;
        if !LEGACY {
            api.require_external_nbt_events()?;
        }
        let _ = CONTENT.set(api);
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = *CONTENT.get().unwrap();
        api.add_block(
            reg,
            &Block {
                id: ID,
                display_name: "NBT fixture",
                entity: ID,
                item_model: "minecraft:block/iron_block",
                states: &[State {
                    properties: "",
                    physical: "minecraft:iron_block",
                    model: "minecraft:block/iron_block",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        if LEGACY {
            api.on_tick(reg, tick)?;
            reg.add_command("abi_nbt_legacy_check", "Inspect legacy entity", 2)
        } else {
            api.on_tick_with_external_nbt(reg, tick)?;
            reg.add_command("abi_nbt_seed", "Set owner fields", 0)?;
            reg.add_command("abi_nbt_cas", "Compare owner fields", 1)?;
            reg.add_command("abi_nbt_check", "Inspect edited entity", 2)
        }
    }

    fn command(&self, tag: u64, cmd: Command<'_>) -> i32 {
        let Some(world) = CONTENT.get().unwrap().command_world(&cmd) else {
            return 0;
        };
        let Some(snapshot) = world.entity_snapshot(POS) else {
            return 0;
        };
        let result = match tag {
            0 => world.set_entity(POS, &payload(120)),
            1 => {
                let Ok(mut fields) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt)
                else {
                    return 0;
                };
                fields.insert("energy".into(), Value::Int(122));
                let Ok(replacement) = fastnbt::to_bytes(&fields) else {
                    return 0;
                };
                world.compare_entity(POS, &snapshot, &replacement)
            }
            2 => {
                let observed = OBSERVED.lock().unwrap();
                let energy = value(&snapshot.nbt).unwrap_or(-1);
                let same = observed.1 == snapshot.incarnation;
                let name = if LEGACY { "abi_nbt_legacy" } else { "abi_nbt" };
                moddedmc_api::info(&format!(
                    "{name} check count={} energy={energy} same={same}",
                    observed.0
                ));
                true
            }
            _ => false,
        };
        i32::from(result)
    }
}

#[cfg(not(feature = "legacy"))]
moddedmc_api::export_mod!(Fixture, id = "abi_nbt");
#[cfg(feature = "legacy")]
moddedmc_api::export_mod!(Fixture, id = "abi_nbt_legacy");

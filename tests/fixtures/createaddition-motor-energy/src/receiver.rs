//! Force one competing metadata write between preparing both stores and submitting the pair.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, State, World},
    services::stationary_energy::{self, RECEIVE, StoreQuote, settlement},
};
use std::collections::HashMap;

const ID: &str = "createaddition_motor_energy_fixture:receiver";
const CAPACITY: i64 = 4_000;
type Tag = HashMap<String, Value>;

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    content::require().unwrap().add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Competing energy receiver",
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
    if stationary_energy::require().unwrap().declare_identified(
        ID,
        |_, _, _| RECEIVE,
        transfer,
        quote,
    ) && settlement::declare::<Receiver>(ID)
    {
        Ok(())
    } else {
        Err(RegistrationError::InvalidDefinition)
    }
}

fn energy(tag: &Tag) -> Option<i64> {
    match tag.get("Energy") {
        Some(Value::Long(n)) if (0..=CAPACITY).contains(n) => Some(*n),
        _ => None,
    }
}

fn quote(world: World<'_>, pos: Pos, _: u8, receive: bool) -> Option<StoreQuote> {
    receive.then_some(())?;
    let tag = fastnbt::from_bytes(&world.entity_snapshot(pos)?.nbt).ok()?;
    Some(StoreQuote {
        pos,
        slot: 0,
        available: CAPACITY - energy(&tag)?,
    })
}

fn transfer(
    world: World<'_>,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    if !simulate {
        moddedmc_api::error("unexpected unjournaled delivery to fixture");
        return 0;
    }
    quote(world, pos, face, receive).map_or(0, |q| amount.min(q.available))
}

struct Receiver;
impl settlement::Provider for Receiver {
    fn plan(world: World<'_>, request: settlement::Request, decision: settlement::Decision<'_>) {
        let pos = request.port;
        let Some(before) = world.entity_snapshot(pos) else {
            return;
        };
        let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&before.nbt) else {
            return;
        };
        let Some(stored) = energy(&tag) else { return };
        if !request.receive || request.amount > CAPACITY - stored {
            return;
        }
        if tag.get("Compete") == Some(&Value::Byte(1)) {
            let mut concurrent = tag.clone();
            concurrent.insert("Compete".into(), Value::Byte(0));
            concurrent.insert("Written".into(), Value::Byte(1));
            if !world.compare_entity(pos, &before, &fastnbt::to_bytes(&concurrent).unwrap()) {
                return;
            }
        }
        tag.insert("Energy".into(), Value::Long(stored + request.amount));
        decision.commit_port(&before, &fastnbt::to_bytes(&tag).unwrap());
    }
}

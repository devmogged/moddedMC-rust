//! Independent consumer exercising a reciprocal pair of native block entities.
use std::{
    collections::HashMap,
    sync::atomic::{AtomicUsize, Ordering},
};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{self, Block, ContentEvent, MOVED_STATE_CHANGED, State, World, WorldExtension},
    services::create_contraption::{self, Offer, Replacement},
};

const ID: &str = "contraption_probe:node";
const DIRECTIONS: [(&str, [i32; 3], &str); 6] = [
    ("down", [0, -1, 0], "minecraft:block/white_wool"),
    ("up", [0, 1, 0], "minecraft:block/yellow_wool"),
    ("north", [0, 0, -1], "minecraft:block/blue_wool"),
    ("south", [0, 0, 1], "minecraft:block/red_wool"),
    ("west", [-1, 0, 0], "minecraft:block/green_wool"),
    ("east", [1, 0, 0], "minecraft:block/orange_wool"),
];
type Tag = HashMap<String, Value>;
static MOVED: AtomicUsize = AtomicUsize::new(0);

fn removed(_: World<'_>, event: &ContentEvent) {
    if event.reason != MOVED_STATE_CHANGED {
        moddedmc_api::info("contraption fixture unexpected ordinary removal");
    } else if MOVED.fetch_add(1, Ordering::Relaxed) == 1 {
        moddedmc_api::info("contraption fixture captured two moved nodes");
    }
}

fn rotate(mut offset: [i32; 3], axis: u8, turns: u8) -> [i32; 3] {
    let (u, v) = (((axis + 1) % 3) as usize, ((axis + 2) % 3) as usize);
    for _ in 0..turns {
        (offset[u], offset[v]) = (-offset[v], offset[u]);
    }
    offset
}

fn relative(tag: &Tag) -> Option<[i32; 3]> {
    let Value::IntArray(offset) = tag.get("Relative")? else {
        return None;
    };
    (&offset[..]).try_into().ok()
}

fn transform(offer: Offer<'_>) -> Option<Replacement> {
    let content = content::require().ok()?;
    let mut tag: Tag = fastnbt::from_bytes(offer.nbt).ok()?;
    if tag.get("RejectQuarter") == Some(&Value::Int(i32::from(offer.turns))) {
        // A foreign state must be rejected before any world write.
        return Some(Replacement {
            state: content.state("minecraft:stone")?,
            nbt: offer.nbt.to_vec(),
        });
    }
    if tag.get("RejectNbtQuarter") == Some(&Value::Int(i32::from(offer.turns))) {
        return Some(Replacement {
            state: offer.state,
            nbt: vec![1, 2, 3],
        });
    }
    let direction = DIRECTIONS
        .iter()
        .find(|(name, _, _)| content.state(&format!("{ID}[facing={name}]")) == Some(offer.state))?
        .1;
    let direction = rotate(direction, offer.axis, offer.turns);
    let name = DIRECTIONS
        .iter()
        .find(|(_, vector, _)| *vector == direction)?
        .0;
    let offset = rotate(relative(&tag)?, offer.axis, offer.turns);
    tag.insert(
        "Relative".into(),
        Value::IntArray(IntArray::new(offset.to_vec())),
    );
    tag.insert(
        "Destination".into(),
        Value::IntArray(IntArray::new(vec![
            offer.destination.x,
            offer.destination.y,
            offer.destination.z,
        ])),
    );
    Some(Replacement {
        state: content.state(&format!("{ID}[facing={name}]"))?,
        nbt: fastnbt::to_bytes(&tag).ok()?,
    })
}

fn read(world: World<'_>, position: Pos) -> Option<Tag> {
    fastnbt::from_bytes(&world.entity_snapshot(position)?.nbt).ok()
}

fn settle(world: World<'_>, position: Pos, positions: &[Pos]) {
    let check = || -> Option<(Tag, bool)> {
        let tag = read(world, position)?;
        let [dx, dy, dz] = relative(&tag)?;
        let other = Pos {
            x: position.x + dx,
            y: position.y + dy,
            z: position.z + dz,
        };
        let peer = read(world, other)?;
        let valid = positions.len() == 3
            && positions.contains(&position)
            && positions.contains(&other)
            && relative(&peer) == Some([-dx, -dy, -dz])
            && tag.get("Token") != peer.get("Token")
            && peer.get("Destination")
                == Some(&Value::IntArray(IntArray::new(vec![
                    other.x, other.y, other.z,
                ])))
            && tag.get("Destination")
                == Some(&Value::IntArray(IntArray::new(vec![
                    position.x, position.y, position.z,
                ])));
        Some((tag, valid))
    };
    let mut passed = false;
    if let Some((mut tag, true)) = check() {
        let count = match tag.get("Settled") {
            Some(Value::Int(count)) => *count,
            _ => 0,
        };
        tag.insert("Settled".into(), Value::Int(count + 1));
        if let Ok(bytes) = fastnbt::to_bytes(&tag) {
            passed = world.set_entity(position, &bytes);
        }
    }
    moddedmc_api::info(&format!(
        "contraption fixture settled {},{},{} passed={passed}",
        position.x, position.y, position.z
    ));
}

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        content.require_extension(WorldExtension::BlockEntities)?;
        content.require_replaced()?;
        create_contraption::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let properties: Vec<_> = DIRECTIONS
            .iter()
            .map(|(name, _, _)| format!("facing={name}"))
            .collect();
        let states: Vec<_> = DIRECTIONS
            .iter()
            .zip(&properties)
            .map(|((_, _, model), properties)| State {
                properties,
                physical: "minecraft:stone",
                model,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            })
            .collect();
        content::require().unwrap().add_block(
            reg,
            &Block {
                id: ID,
                display_name: "Contraption fixture node",
                entity: ID,
                item_model: "minecraft:item/stone",
                states: &states,
            },
            None,
        )?;
        content::require().unwrap().on_replaced(reg, removed)?;
        if !create_contraption::require()
            .unwrap()
            .declare(ID, transform, settle)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "contraption_probe");

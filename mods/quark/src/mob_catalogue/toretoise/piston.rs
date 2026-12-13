//! A tagged rod only harvests while extending in its facing direction.
use std::sync::OnceLock;

use moddedmc_api::{Pos, content::World, entities::Entity};
use serde::Deserialize;

use super::Host;
use crate::CONTENT;

const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
static MOVING: OnceLock<Vec<u32>> = OnceLock::new();

#[derive(Deserialize)]
struct Piston {
    extending: bool,
    facing: u8,
    #[serde(rename = "blockState")]
    moved: Moved,
}

#[derive(Deserialize)]
struct Moved {
    id: String,
    #[serde(default)]
    properties: Properties,
}

#[derive(Default, Deserialize)]
struct Properties {
    facing: Option<String>,
}

impl Piston {
    fn mining(&self, host: &Host) -> bool {
        self.extending
            && host
                .tags
                .contains("block", "quark:breaks_toretoise_ore", &self.moved.id)
            && self
                .moved
                .properties
                .facing
                .as_deref()
                .is_none_or(|face| FACES.get(usize::from(self.facing)) == Some(&face))
    }
}

pub(super) fn mining(host: &Host, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(content), Some(body)) = (CONTENT.get(), mob.body()) else {
        return false;
    };
    let moving = MOVING.get_or_init(|| {
        FACES
            .iter()
            .flat_map(|face| {
                ["normal", "sticky"].into_iter().filter_map(move |kind| {
                    content.state(&format!(
                        "minecraft:moving_piston[facing={face},type={kind}]"
                    ))
                })
            })
            .collect()
    });
    // Use Java Math.round, including on the negative side of the origin.
    let round = |coord: f64| (coord + 0.5).floor() as i32;
    let [x0, y0, z0] = body.min.map(round);
    let [x1, y1, z1] = body.max.map(round);
    let mut positions = [Pos::default(); 27];
    let mut states = [0; 27];
    let mut len = 0;
    for x in x0..=x1 {
        for y in y0..=y1 {
            for z in z0..=z1 {
                positions[len] = Pos { x, y, z };
                len += 1;
                if len == positions.len() {
                    if active(host, world, &positions, &mut states, moving) {
                        return true;
                    }
                    len = 0;
                }
            }
        }
    }
    len > 0 && active(host, world, &positions[..len], &mut states[..len], moving)
}

fn active(
    host: &Host,
    world: World<'_>,
    positions: &[Pos],
    states: &mut [u32],
    moving: &[u32],
) -> bool {
    world.read(positions, states)
        && positions.iter().zip(states).any(|(pos, state)| {
            moving.contains(state)
                && world.block_entity(*pos).is_some_and(|bytes| {
                    fastnbt::from_bytes::<Piston>(&bytes).is_ok_and(|p| p.mining(host))
                })
        })
}

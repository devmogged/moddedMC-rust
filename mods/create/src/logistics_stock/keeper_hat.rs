//! Stationary Blaze Burner stock keeper hat, derived from the adjacent ticker.
//! The release model is loaded from the original asset jar by the content pack.
use super::{is_ticker, read, shift};
use crate::{blaze_burner, display_model::ModelDisplay, steam_engine::rotate_vector};
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    stacks::ItemDisplay,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

const MODEL: &str = "create:moddedmc/parts/logistics/keeper_hat";
type Hats = HashMap<usize, HashMap<Pos, ModelDisplay>>;
static HATS: LazyLock<Mutex<Hats>> = LazyLock::new(Mutex::default);

fn transform(pos: Pos, facing: u8) -> ItemDisplay {
    // BlazeBurnerVisual translates the hat 12/16 up, rotates opposite the
    // head, then translates its origin to the block center. Item displays
    // center JSON geometry on (8,8,8); compensate that model-space offset.
    let rotation = crate::motor_orientation(facing ^ 1);
    let offset = rotate_vector(rotation, [0.5, 0.5, 0.5]);
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5 + f64::from(offset[0]),
            f64::from(pos.y) + 0.75 + f64::from(offset[1]),
            f64::from(pos.z) + 0.5 + f64::from(offset[2]),
        ],
        rotation,
        scale: 1.,
        context: 0,
        interpolation: 0,
    }
}

pub(super) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let mut dirty = HashSet::new();
    let mut unloaded = HashSet::new();
    for event in events {
        if blaze_burner::is_burner(event.state) || blaze_burner::is_burner(event.previous) {
            dirty.insert(event.position);
        }
        if is_ticker(event.state) || is_ticker(event.previous) {
            dirty.extend((2..6).map(|side| shift(event.position, side)));
        }
        if event.reason == content::UNLOADED {
            unloaded.insert(event.position);
        } else {
            unloaded.remove(&event.position);
        }
    }
    // Refresh only existing hats, staggered across twenty ticks. Changes to
    // either block are handled immediately through the content event stream.
    let mut worlds = HATS.lock().unwrap_or_else(PoisonError::into_inner);
    let hats = worlds.entry(world.id()).or_default();
    dirty.extend(hats.keys().copied().filter(|pos| {
        time.wrapping_add(pos.x as u64)
            .wrapping_add(pos.z as u64)
            .is_multiple_of(20)
    }));
    for pos in dirty {
        let facing = blaze_burner::living_facing(read(world, pos));
        if let Some(facing) = facing
            && !unloaded.contains(&pos)
            && (2..6).any(|side| {
                let neighbor = shift(pos, side);
                !unloaded.contains(&neighbor) && is_ticker(read(world, neighbor))
            })
        {
            hats.entry(pos)
                .or_default()
                .show(world, MODEL, &transform(pos, facing));
        } else if let Some(mut hat) = hats.remove(&pos) {
            hat.clear(world);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hat_model_origin_is_centered_for_all_horizontal_facings() {
        let pos = Pos { x: 2, y: 3, z: 4 };
        for facing in 2..6 {
            let pose = transform(pos, facing);
            let offset = rotate_vector(pose.rotation, [-0.5; 3]);
            let expected = [2.5, 3.75, 4.5];
            for i in 0..3 {
                assert!((pose.position[i] + f64::from(offset[i]) - expected[i]).abs() < 1e-6);
            }
        }
    }
}

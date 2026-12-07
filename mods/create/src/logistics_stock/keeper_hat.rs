//! Stationary Blaze Burner hats from stock tickers and add-on blocks.
//! The release model is loaded from the original asset jar by the content pack.
use super::{is_ticker, read, shift};
use crate::{
    addon_burner_hats, blaze_burner,
    display_model::ModelDisplay,
    steam_engine::{compose, rotate_vector, spin},
};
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
#[derive(Default)]
struct Hats {
    displays: HashMap<Pos, ModelDisplay>,
    burners: HashSet<Pos>,
}

static HATS: LazyLock<Mutex<HashMap<usize, Hats>>> = LazyLock::new(Mutex::default);

fn transform(pos: Pos, facing: u8, chef: bool) -> ItemDisplay {
    // BlazeBurnerVisual translates the hat 12/16 up, rotates opposite the
    // head, then translates its origin to the block center. Item displays
    // center JSON geometry on (8,8,8); compensate that model-space offset.
    let rotation = crate::motor_orientation(facing ^ 1);
    // Item displays flip the centered add-on models on both horizontal axes.
    let center = if chef { [-0.5, 0.5, -0.5] } else { [0.5; 3] };
    let offset = rotate_vector(rotation, center);
    let height = if chef { 14.0 / 16.0 } else { 12.0 / 16.0 };
    ItemDisplay {
        position: [
            f64::from(pos.x) + 0.5 + f64::from(offset[0]),
            f64::from(pos.y) + height + f64::from(offset[1]),
            f64::from(pos.z) + 0.5 + f64::from(offset[2]),
        ],
        // The item renderer applies Y(180) after our rotation. The released
        // logistics model is centered on (0,0,0), unlike the add-on model.
        rotation: if chef {
            rotation
        } else {
            compose(rotation, spin(1, std::f32::consts::PI))
        },
        scale: 1.,
        context: 0,
        interpolation: 0,
    }
}

pub(super) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let mut dirty = HashSet::new();
    let mut unloaded = HashSet::new();
    let addon_hats = addon_burner_hats::active();
    let mut worlds = HATS.lock().unwrap_or_else(PoisonError::into_inner);
    let hats = worlds.entry(world.id()).or_default();
    for event in events {
        if blaze_burner::is_burner(event.state) || blaze_burner::is_burner(event.previous) {
            dirty.insert(event.position);
            if addon_hats
                && event.reason != content::UNLOADED
                && blaze_burner::hat_pose(event.state).is_some()
            {
                hats.burners.insert(event.position);
            } else {
                hats.burners.remove(&event.position);
            }
        }
        if is_ticker(event.state) || is_ticker(event.previous) {
            dirty.extend((2..6).map(|side| shift(event.position, side)));
        }
        if addon_hats {
            for distance in [1, 2] {
                let below = Pos {
                    y: event.position.y - distance,
                    ..event.position
                };
                if blaze_burner::is_burner(read(world, below)) {
                    dirty.insert(below);
                }
            }
        }
        if event.reason == content::UNLOADED {
            unloaded.insert(event.position);
        } else {
            unloaded.remove(&event.position);
        }
    }
    // Cross-mod changes two blocks above can arrive without a Create event.
    let due = |pos: Pos| {
        time.wrapping_add(pos.x as u64)
            .wrapping_add(pos.z as u64)
            .is_multiple_of(20)
    };
    if addon_hats {
        dirty.extend(hats.burners.iter().copied().filter(|&pos| due(pos)));
    } else {
        dirty.extend(hats.displays.keys().copied().filter(|&pos| due(pos)));
    }
    for pos in dirty {
        if !unloaded.contains(&pos)
            && let Some((facing, small)) = blaze_burner::hat_pose(read(world, pos))
            && let Some(model) = if (2..6).any(|side| {
                let neighbor = shift(pos, side);
                !unloaded.contains(&neighbor) && is_ticker(read(world, neighbor))
            }) {
                Some(MODEL)
            } else {
                addon_burner_hats::model(world, pos, small)
            }
        {
            let hat = hats.displays.entry(pos).or_default();
            let pose = transform(pos, facing, model != MODEL);
            if model == MODEL {
                hat.show(world, model, &pose);
            } else {
                hat.show_exterior(world, model, &pose);
            }
        } else if let Some(mut hat) = hats.displays.remove(&pos) {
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
            let pose = transform(pos, facing, false);
            // Include the renderer's implicit Y(180), which turns the
            // model-space origin into (+0.5,-0.5,+0.5).
            let offset = rotate_vector(pose.rotation, [0.5, -0.5, 0.5]);
            let expected = [2.5, 3.75, 4.5];
            for i in 0..3 {
                assert!((pose.position[i] + f64::from(offset[i]) - expected[i]).abs() < 1e-6);
            }
            let forward = rotate_vector(pose.rotation, [0., 0., -1.]);
            let expected_forward =
                rotate_vector(crate::motor_orientation(facing ^ 1), [0., 0., 1.]);
            for i in 0..3 {
                assert!((forward[i] - expected_forward[i]).abs() < 1e-6);
            }
        }
    }
}

//! Selection shapes for Create tracks and Steam 'n' Rails narrow tracks.
use moddedmc_api::{content::CollisionBox, services::create_tracks::Gauge};

use super::track::TrackShape;

type Pixels = [i32; 6];

fn rotate([min_x, min_y, min_z, max_x, max_y, max_z]: Pixels, turns: u8) -> Pixels {
    match turns {
        1 => [min_z, min_y, 16 - max_x, max_z, max_y, 16 - min_x],
        2 => [16 - max_x, min_y, 16 - max_z, 16 - min_x, max_y, 16 - min_z],
        3 => [16 - max_z, min_y, min_x, 16 - min_z, max_y, max_x],
        _ => [min_x, min_y, min_z, max_x, max_y, max_z],
    }
}

fn ascending(turns: u8, side: i32) -> Vec<Pixels> {
    (0..=12)
        .step_by(2)
        .map(|offset| {
            rotate(
                [-side, offset, offset, 16 + side, offset + 4, offset + 4],
                turns,
            )
        })
        .collect()
}

fn diagonal(x: i32, z: i32, narrow: bool) -> bool {
    // CRShapes.narrowDiagonal uses three offsets and trims both outer corners
    // at the cell boundary before adding the 4-pixel offset boxes back.
    let (end, trim, fill) = if narrow { (6, 0, 4) } else { (12, 4, 8) };
    let shifted = |offset| (offset..offset + 16).contains(&x) && (offset..offset + 16).contains(&z);
    shifted(-fill)
        || shifted(fill)
        || (!(x < -trim && z < -trim || x >= 16 + trim && z >= 16 + trim)
            && (-end..=end).step_by(2).any(shifted))
}

fn flat_strips(contains: impl Fn(i32, i32) -> bool) -> Vec<Pixels> {
    // These shapes align to 2-pixel cells. Emit maximal runs in each row.
    let mut boxes = Vec::new();
    for z in (-14..30).step_by(2) {
        let mut left = None;
        for x in (-14..=30).step_by(2) {
            if x < 30 && contains(x + 1, z + 1) {
                left.get_or_insert(x);
            } else if let Some(start) = left.take() {
                boxes.push([start, 0, z, x, 4, z + 2]);
            }
        }
    }
    boxes
}

pub(super) fn outline(shape: TrackShape, gauge: Gauge) -> Vec<CollisionBox> {
    use TrackShape as T;
    let narrow = gauge == Gauge::Narrow;
    let side = if narrow { 7 } else { 14 };
    let north_south = [-side, 0, 0, 16 + side, 4, 16];
    let portal = [-side, 0, 0, 16 + side, 4, 24];
    let diagonal = |x, z| diagonal(x, z, narrow);
    // A strip covers [z, z + 1), whose rotated minimum is 16 - (z + 1).
    let diagonal_east = |x, z| diagonal(if narrow { 15 - z } else { 16 - z }, x);
    let along_x = |_, z| (0..16).contains(&z);
    let along_z = |x, _| (0..16).contains(&x);
    let pixels = match shape {
        T::ZOrtho => vec![north_south],
        T::XOrtho => vec![rotate(north_south, 1)],
        T::AscendingSouth => ascending(0, side),
        T::AscendingEast => ascending(1, side),
        T::AscendingNorth => ascending(2, side),
        T::AscendingWest => ascending(3, side),
        T::TeleportSouth => vec![portal],
        T::TeleportEast => vec![rotate(portal, 1)],
        T::TeleportNorth => vec![rotate(portal, 2)],
        T::TeleportWest => vec![rotate(portal, 3)],
        T::PositiveDiagonal => flat_strips(diagonal_east),
        T::NegativeDiagonal => flat_strips(diagonal),
        T::CrossOrtho => vec![north_south, rotate(north_south, 1)],
        T::CrossDiagonal => flat_strips(|x, z| diagonal(x, z) || diagonal_east(x, z)),
        T::CrossPositiveX | T::CrossPositiveZ | T::CrossNegativeX | T::CrossNegativeZ if narrow => {
            let mut boxes = if matches!(shape, T::CrossPositiveX | T::CrossPositiveZ) {
                flat_strips(diagonal_east)
            } else {
                flat_strips(diagonal)
            };
            boxes.push(if matches!(shape, T::CrossPositiveX | T::CrossNegativeX) {
                rotate(north_south, 1)
            } else {
                north_south
            });
            boxes
        }
        T::CrossPositiveX => flat_strips(|x, z| diagonal_east(x, z) || along_x(x, z)),
        T::CrossPositiveZ => flat_strips(|x, z| diagonal_east(x, z) || along_z(x, z)),
        T::CrossNegativeX => flat_strips(|x, z| diagonal(x, z) || along_x(x, z)),
        T::CrossNegativeZ => flat_strips(|x, z| diagonal(x, z) || along_z(x, z)),
        T::None => vec![[0, 0, 0, 16, 4, 16]],
    };
    pixels
        .into_iter()
        .map(|[x0, y0, z0, x1, y1, z1]| CollisionBox {
            min: [x0, y0, z0].map(|pixel| f64::from(pixel) / 16.0),
            max: [x1, y1, z1].map(|pixel| f64::from(pixel) / 16.0),
        })
        .collect()
}

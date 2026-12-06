//! TrackBlock.getFullShape and TrackVoxelShapes from Create 6.0.10.
use moddedmc_api::content::CollisionBox;

use super::track::TrackShape;

type Pixels = [i32; 6];

const NORTH_SOUTH: Pixels = [-14, 0, 0, 30, 4, 16];
const PORTAL: Pixels = [-14, 0, 0, 30, 4, 24];

fn rotate([min_x, min_y, min_z, max_x, max_y, max_z]: Pixels, turns: u8) -> Pixels {
    match turns {
        1 => [min_z, min_y, 16 - max_x, max_z, max_y, 16 - min_x],
        2 => [16 - max_x, min_y, 16 - max_z, 16 - min_x, max_y, 16 - min_z],
        3 => [16 - max_z, min_y, min_x, 16 - min_z, max_y, max_x],
        _ => [min_x, min_y, min_z, max_x, max_y, max_z],
    }
}

fn ascending(turns: u8) -> Vec<Pixels> {
    (0..=12)
        .step_by(2)
        .map(|offset| rotate([-14, offset, offset, 30, offset + 4, offset + 4], turns))
        .collect()
}

fn diagonal(x: i32, z: i32) -> bool {
    let shifted = |offset| (offset..offset + 16).contains(&x) && (offset..offset + 16).contains(&z);
    shifted(-8)
        || shifted(8)
        || (!(x < -4 && z < -4 || x >= 20 && z >= 20) && (-12..=12).step_by(2).any(shifted))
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

pub(super) fn outline(shape: TrackShape) -> Vec<CollisionBox> {
    use TrackShape as T;
    let diagonal_east = |x, z| diagonal(16 - z, x);
    let along_x = |_, z| (0..16).contains(&z);
    let along_z = |x, _| (0..16).contains(&x);
    let pixels = match shape {
        T::ZOrtho => vec![NORTH_SOUTH],
        T::XOrtho => vec![rotate(NORTH_SOUTH, 1)],
        T::AscendingSouth => ascending(0),
        T::AscendingEast => ascending(1),
        T::AscendingNorth => ascending(2),
        T::AscendingWest => ascending(3),
        T::TeleportSouth => vec![PORTAL],
        T::TeleportEast => vec![rotate(PORTAL, 1)],
        T::TeleportNorth => vec![rotate(PORTAL, 2)],
        T::TeleportWest => vec![rotate(PORTAL, 3)],
        T::PositiveDiagonal => flat_strips(diagonal_east),
        T::NegativeDiagonal => flat_strips(diagonal),
        T::CrossOrtho => vec![NORTH_SOUTH, rotate(NORTH_SOUTH, 1)],
        T::CrossDiagonal => flat_strips(|x, z| diagonal(x, z) || diagonal_east(x, z)),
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

//! TrackShape and TrackBlock placement/overlay rules from Create 6.0.10.

use super::math::Vec3;

const NORTH: Vec3 = vec3(0.0, 0.0, -1.0);
const SOUTH: Vec3 = vec3(0.0, 0.0, 1.0);
const EAST: Vec3 = vec3(1.0, 0.0, 0.0);
const WEST: Vec3 = vec3(-1.0, 0.0, 0.0);

const fn vec3(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

// Enum order mirrors TrackShape.java; the static table avoids per-tick heap allocations.
static TRACK_AXES: [&[Vec3]; 19] = [
    &[vec3(0.0, 0.0, 0.0)],
    &[SOUTH],
    &[EAST],
    &[vec3(1.0, 0.0, 1.0)],
    &[vec3(-1.0, 0.0, 1.0)],
    &[vec3(0.0, 1.0, -1.0)],
    &[vec3(0.0, 1.0, 1.0)],
    &[vec3(1.0, 1.0, 0.0)],
    &[vec3(-1.0, 1.0, 0.0)],
    &[NORTH],
    &[SOUTH],
    &[EAST],
    &[WEST],
    &[SOUTH, EAST],
    &[vec3(1.0, 0.0, 1.0), vec3(-1.0, 0.0, 1.0)],
    &[EAST, vec3(1.0, 0.0, 1.0)],
    &[SOUTH, vec3(1.0, 0.0, 1.0)],
    &[EAST, vec3(-1.0, 0.0, 1.0)],
    &[SOUTH, vec3(-1.0, 0.0, 1.0)],
];

/// The enum mirrors TrackShape.java's serialized blockstate values.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(usize)]
pub(super) enum TrackShape {
    None,
    ZOrtho,
    XOrtho,
    PositiveDiagonal,
    NegativeDiagonal,
    AscendingNorth,
    AscendingSouth,
    AscendingEast,
    AscendingWest,
    TeleportNorth,
    TeleportSouth,
    TeleportEast,
    TeleportWest,
    CrossOrtho,
    CrossDiagonal,
    CrossPositiveX,
    CrossPositiveZ,
    CrossNegativeX,
    CrossNegativeZ,
}

impl TrackShape {
    pub fn serialized(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ZOrtho => "zo",
            Self::XOrtho => "xo",
            Self::PositiveDiagonal => "pd",
            Self::NegativeDiagonal => "nd",
            Self::AscendingNorth => "an",
            Self::AscendingSouth => "as",
            Self::AscendingEast => "ae",
            Self::AscendingWest => "aw",
            Self::TeleportNorth => "tn",
            Self::TeleportSouth => "ts",
            Self::TeleportEast => "te",
            Self::TeleportWest => "tw",
            Self::CrossOrtho => "cr_o",
            Self::CrossDiagonal => "cr_d",
            Self::CrossPositiveX => "cr_pdx",
            Self::CrossPositiveZ => "cr_pdz",
            Self::CrossNegativeX => "cr_ndx",
            Self::CrossNegativeZ => "cr_ndz",
        }
    }

    pub fn axes(self) -> &'static [Vec3] {
        TRACK_AXES[self as usize]
    }

    pub fn normal(self) -> Vec3 {
        match self {
            Self::AscendingNorth => vec3(0.0, 1.0, 1.0).normalized(),
            Self::AscendingSouth => vec3(0.0, 1.0, -1.0).normalized(),
            Self::AscendingEast => vec3(-1.0, 1.0, 0.0).normalized(),
            Self::AscendingWest => vec3(1.0, 1.0, 0.0).normalized(),
            _ => vec3(0.0, 1.0, 0.0),
        }
    }
}

/// TrackBlock.getStateForPlacement, after the world-facing block placement
/// has provided upper-face support at the negative/positive axis neighbors.
pub(super) fn select_placement_shape(
    player_look: Vec3,
    player_yaw: f32,
    elevated_negative: bool,
    elevated_positive: bool,
) -> TrackShape {
    let mut horizontal = vec3(player_look.x, 0.0, player_look.z);
    if horizontal.dot(horizontal).sqrt() < 1.0e-5 {
        let yaw = f64::from(player_yaw).to_radians();
        horizontal = vec3(-yaw.sin(), 0.0, yaw.cos());
    }
    horizontal = horizontal.normalized();
    let mut best = TrackShape::ZOrtho;
    let mut best_distance = f64::from(f32::MAX);

    // Mirrors the order of TrackShape.values(). Ties replace the prior shape.
    for shape in [
        TrackShape::None,
        TrackShape::ZOrtho,
        TrackShape::XOrtho,
        TrackShape::PositiveDiagonal,
        TrackShape::NegativeDiagonal,
        TrackShape::AscendingNorth,
        TrackShape::AscendingSouth,
        TrackShape::AscendingEast,
        TrackShape::AscendingWest,
    ] {
        let axis = shape.axes()[0];
        let distance = axis.minus(horizontal).dot(axis.minus(horizontal)).min(
            axis.normalized()
                .scale(-1.0)
                .minus(horizontal)
                .dot(axis.normalized().scale(-1.0).minus(horizontal)),
        );
        if distance > best_distance {
            continue;
        }
        best_distance = distance;
        best = shape;
    }

    if (best.axes()[0].dot(best.axes()[0]) - 1.0).abs() < 1.0e-9 {
        if elevated_negative {
            best = match best {
                TrackShape::XOrtho => TrackShape::AscendingWest,
                TrackShape::ZOrtho => TrackShape::AscendingNorth,
                _ => best,
            };
        }
        if elevated_positive {
            best = match best {
                TrackShape::XOrtho => TrackShape::AscendingEast,
                TrackShape::ZOrtho => TrackShape::AscendingSouth,
                _ => best,
            };
        }
    }
    best
}

/// TrackBlock.overlay combines independently oriented rails at a junction.
pub(super) fn overlay(existing: TrackShape, placed: TrackShape) -> TrackShape {
    use TrackShape as T;
    match (existing, placed) {
        (T::XOrtho, T::ZOrtho) | (T::ZOrtho, T::XOrtho) => T::CrossOrtho,
        (T::PositiveDiagonal, T::NegativeDiagonal) | (T::NegativeDiagonal, T::PositiveDiagonal) => {
            T::CrossDiagonal
        }
        (T::XOrtho, T::PositiveDiagonal) | (T::PositiveDiagonal, T::XOrtho) => T::CrossPositiveX,
        (T::ZOrtho, T::PositiveDiagonal) | (T::PositiveDiagonal, T::ZOrtho) => T::CrossPositiveZ,
        (T::XOrtho, T::NegativeDiagonal) | (T::NegativeDiagonal, T::XOrtho) => T::CrossNegativeX,
        (T::ZOrtho, T::NegativeDiagonal) | (T::NegativeDiagonal, T::ZOrtho) => T::CrossNegativeZ,
        _ => existing,
    }
}

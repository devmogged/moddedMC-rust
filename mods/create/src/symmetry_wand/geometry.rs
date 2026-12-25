//! Released Wand planes act on block offsets and on native states with the same transform order.
use moddedmc_api::{
    Pos,
    structure_cells::{Mirror, Rotation, StructureCells},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Empty,
    PlaneXy,
    PlaneYz,
    CrossAxis,
    CrossDiagonal,
    Triple,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flip {
    X,
    Z,
    D1,
    D2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Reflection(&'static [Flip]);

const X: Reflection = Reflection(&[Flip::X]);
const Z: Reflection = Reflection(&[Flip::Z]);
const XZ: Reflection = Reflection(&[Flip::Z, Flip::X]);
const D1: Reflection = Reflection(&[Flip::D1]);
const D2: Reflection = Reflection(&[Flip::D2]);
const D1_D2: Reflection = Reflection(&[Flip::D2, Flip::D1]);
const D1_X: Reflection = Reflection(&[Flip::X, Flip::D1]);
const D1_Z: Reflection = Reflection(&[Flip::Z, Flip::D1]);
const D1_XZ: Reflection = Reflection(&[Flip::Z, Flip::X, Flip::D1]);

impl Mode {
    pub fn from_selection(kind: u8, alignment: u8) -> Option<Self> {
        Some(match (kind, alignment) {
            (0, 0) => Self::Empty,
            (1, 0) => Self::PlaneXy,
            (1, 1) => Self::PlaneYz,
            (2, 0) => Self::CrossAxis,
            (2, 1) => Self::CrossDiagonal,
            (3, 0) => Self::Triple,
            _ => return None,
        })
    }

    pub fn selection(self) -> (u8, u8) {
        match self {
            Self::Empty => (0, 0),
            Self::PlaneXy => (1, 0),
            Self::PlaneYz => (1, 1),
            Self::CrossAxis => (2, 0),
            Self::CrossDiagonal => (2, 1),
            Self::Triple => (3, 0),
        }
    }

    fn reflections(self) -> &'static [Reflection] {
        match self {
            Self::Empty => &[],
            Self::PlaneXy => &[Z],
            Self::PlaneYz => &[X],
            Self::CrossAxis => &[X, Z, XZ],
            Self::CrossDiagonal => &[D1, D2, D1_D2],
            Self::Triple => &[X, Z, XZ, D1, D1_X, D1_Z, D1_XZ],
        }
    }

    pub fn sites(self, source: Pos, origin: Pos) -> Vec<(Pos, Reflection)> {
        let mut results = Vec::<(Pos, Reflection)>::new();
        for &reflection in self.reflections() {
            let Some(target) = reflection.site(source, origin) else {
                continue;
            };
            if target == source {
                continue;
            }
            if let Some(existing) = results.iter_mut().find(|(pos, _)| *pos == target) {
                // The released mirror's map keeps the later state at coincident sites.
                existing.1 = reflection;
            } else {
                results.push((target, reflection));
            }
        }
        results
    }
}

impl Reflection {
    fn site(self, source: Pos, origin: Pos) -> Option<Pos> {
        let mut dx = i64::from(source.x) - i64::from(origin.x);
        let mut dz = i64::from(source.z) - i64::from(origin.z);
        for flip in self.0 {
            (dx, dz) = match flip {
                Flip::X => (-dx, dz),
                Flip::Z => (dx, -dz),
                Flip::D1 => (-dz, -dx),
                Flip::D2 => (dz, dx),
            };
        }
        Some(Pos {
            x: i32::try_from(i64::from(origin.x) + dx).ok()?,
            y: source.y,
            z: i32::try_from(i64::from(origin.z) + dz).ok()?,
        })
    }

    pub fn state(self, structure: StructureCells, mut state: u32) -> Option<u32> {
        for flip in self.0 {
            // Diagonals rotate counterclockwise first, then call the native mirror.
            // Keep that order rather than reducing to an equivalent position matrix:
            // individual vanilla block-state mirrors own their properties.
            if matches!(flip, Flip::D1 | Flip::D2) {
                state =
                    structure.transform_state(state, Mirror::None, Rotation::CounterClockwise90)?;
            }
            let mirror = match flip {
                Flip::X | Flip::D1 => Mirror::FrontBack,
                Flip::Z | Flip::D2 => Mirror::LeftRight,
            };
            state = structure.transform_state(state, mirror, Rotation::None)?;
        }
        Some(state)
    }
}

pub(super) fn in_range(origin: Pos, source: Pos, range: u32) -> bool {
    let dx = f64::from(origin.x) - f64::from(source.x);
    let dy = f64::from(origin.y) - f64::from(source.y);
    let dz = f64::from(origin.z) - f64::from(source.z);
    (dx * dx + dy * dy + dz * dz).sqrt() <= f64::from(range)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CENTER: Pos = Pos { x: 0, y: 50, z: 0 };

    fn at(x: i32, z: i32) -> Pos {
        Pos { x, y: 54, z }
    }

    #[test]
    fn planes_and_diagonals_keep_the_source_height_and_use_the_released_targets() {
        let source = at(2, 5);
        assert_eq!(Mode::PlaneXy.sites(source, CENTER), vec![(at(2, -5), Z)]);
        assert_eq!(Mode::PlaneYz.sites(source, CENTER), vec![(at(-2, 5), X)]);
        assert_eq!(
            Mode::CrossDiagonal.sites(source, CENTER),
            vec![(at(-5, -2), D1), (at(5, 2), D2), (at(-2, -5), D1_D2)],
        );
        let all = Mode::Triple.sites(source, CENTER);
        assert_eq!(all.len(), 7);
        assert!(all.contains(&(at(-5, 2), D1_X)));
        assert!(all.contains(&(at(5, -2), D1_Z)));
        assert!(all.contains(&(at(5, 2), D1_XZ)));
    }

    #[test]
    fn overlap_avoids_repayment_and_signed_range_includes_release_boundary() {
        let on_plane = Mode::Triple.sites(at(0, 4), CENTER);
        assert_eq!(on_plane.len(), 3);
        assert!(!on_plane.iter().any(|(p, _)| *p == at(0, 4)));
        assert!(Mode::PlaneYz.sites(at(0, 4), CENTER).is_empty());
        assert!(in_range(CENTER, Pos { x: -6, y: 50, z: 8 }, 10));
        assert!(!in_range(CENTER, Pos { x: -6, y: 51, z: 8 }, 10));
        assert!(
            X.site(
                Pos {
                    x: i32::MIN,
                    ..CENTER
                },
                Pos {
                    x: i32::MAX,
                    ..CENTER
                }
            )
            .is_none()
        );
    }
}

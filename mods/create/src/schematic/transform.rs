//! An ordinary structure's released mirror-then-turn placement around its saved anchor.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    structure_cells::{self, Mirror, Rotation},
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Transform {
    pub mirror: Mirror,
    pub rotation: Rotation,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        mirror: Mirror::None,
        rotation: Rotation::None,
    };

    pub fn new(mirror: u8, rotation: u8) -> Option<Self> {
        Some(Self {
            mirror: [Mirror::None, Mirror::LeftRight, Mirror::FrontBack]
                .get(mirror as usize)
                .copied()?,
            rotation: [
                Rotation::None,
                Rotation::Clockwise90,
                Rotation::Rotate180,
                Rotation::CounterClockwise90,
            ]
            .get(rotation as usize)
            .copied()?,
        })
    }

    pub fn read(schematic: &HashMap<String, Value>) -> Option<Self> {
        let byte = |key| match schematic.get(key) {
            None => Some(0), // Existing unturned schematics omit both fields.
            Some(Value::Byte(v)) => u8::try_from(*v).ok(),
            _ => None,
        };
        Self::new(byte("Mirror")?, byte("Rotation")?)
    }

    // StructureTemplate applies the mirror before rotation about the local origin.
    // Callers use bounded template offsets or their images, never world positions.
    fn mirror(self, [x, y, z]: [i32; 3]) -> [i32; 3] {
        match self.mirror {
            Mirror::None => [x, y, z],
            Mirror::LeftRight => [x, y, -z],
            Mirror::FrontBack => [-x, y, z],
        }
    }

    pub fn forward(self, at: [i32; 3]) -> [i32; 3] {
        let [x, y, z] = self.mirror(at);
        match self.rotation {
            Rotation::None => [x, y, z],
            Rotation::Clockwise90 => [-z, y, x],
            Rotation::Rotate180 => [-x, y, -z],
            Rotation::CounterClockwise90 => [z, y, -x],
        }
    }

    /// Vanilla structure entity transformation around the center of block (0,0,0).
    pub(super) fn entity_point(self, mut at: [f64; 3]) -> [f64; 3] {
        match self.mirror {
            Mirror::None => (),
            Mirror::LeftRight => at[2] = 1.0 - at[2],
            Mirror::FrontBack => at[0] = 1.0 - at[0],
        }
        let [x, y, z] = at;
        match self.rotation {
            Rotation::None => at,
            Rotation::Clockwise90 => [1.0 - z, y, x],
            Rotation::Rotate180 => [1.0 - x, y, 1.0 - z],
            Rotation::CounterClockwise90 => [z, y, 1.0 - x],
        }
    }

    pub fn inverse(self, [x, y, z]: [i32; 3]) -> [i32; 3] {
        self.mirror(match self.rotation {
            Rotation::None => [x, y, z],
            Rotation::Clockwise90 => [z, y, -x],
            Rotation::Rotate180 => [-x, y, -z],
            Rotation::CounterClockwise90 => [-z, y, x],
        })
    }

    pub fn supported(self) -> bool {
        self == Self::IDENTITY || structure_cells::require().is_ok()
    }

    pub fn state(self, state: u32) -> Option<u32> {
        if self == Self::IDENTITY {
            Some(state)
        } else {
            structure_cells::require()
                .ok()?
                .transform_state(state, self.mirror, self.rotation)
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Placement {
    pub anchor: Pos,
    pub transform: Transform,
    /// Lowest transformed offset, counted from the signed anchor.
    min: [i32; 3],
    size: [usize; 3],
}

impl Placement {
    pub fn new(anchor: Pos, transform: Transform, size: [i32; 3]) -> Option<Self> {
        let corner = transform.forward(size.map(|side| side - 1));
        let origins = [anchor.x, anchor.y, anchor.z];
        let min = corner.map(|n| n.min(0));
        let max = corner.map(|n| n.max(0));
        for (i, origin) in origins.into_iter().enumerate() {
            origin.checked_add(min[i])?;
            origin.checked_add(max[i])?;
        }
        let size = std::array::from_fn(|i| (max[i] - min[i] + 1) as usize);
        Some(Self {
            anchor,
            transform,
            min,
            size,
        })
    }

    pub fn len(self) -> usize {
        self.size.into_iter().product()
    }

    pub(super) fn glue(self, box_: crate::glue::GlueBox) -> Option<crate::glue::GlueBox> {
        let (from, to) = box_.bounds();
        let offset = [self.anchor.x, self.anchor.y, self.anchor.z].map(f64::from);
        let a = self.transform.entity_point(from);
        let b = self.transform.entity_point(to);
        crate::glue::GlueBox::checked(
            std::array::from_fn(|i| a[i].min(b[i]) + offset[i]),
            std::array::from_fn(|i| a[i].max(b[i]) + offset[i]),
        )
    }

    /// The printer enumerates actual world cells x, then z, then y.
    pub fn cell(self, index: usize) -> Option<(Pos, [i32; 3])> {
        if index >= self.len() {
            return None;
        }
        let [w, _, d] = self.size;
        let offset = [
            self.min[0] + (index % w) as i32,
            self.min[1] + (index / (w * d)) as i32,
            self.min[2] + ((index / w) % d) as i32,
        ];
        Some((
            Pos {
                x: self.anchor.x + offset[0],
                y: self.anchor.y + offset[1],
                z: self.anchor.z + offset[2],
            },
            self.transform.inverse(offset),
        ))
    }

    /// Each position in the one-block shell, in the release's X/Y/Z
    /// traversal order. Skip the volume inside rather than scanning it.
    pub fn outer_shell(self) -> Option<impl Iterator<Item = Pos>> {
        let extent = |anchor: i32, axis: usize| -> Option<(i32, i32)> {
            let first = anchor.checked_add(self.min[axis])?;
            Some((
                first.checked_sub(1)?,
                first.checked_add(i32::try_from(self.size[axis]).ok()?)?,
            ))
        };
        let (left, right) = extent(self.anchor.x, 0)?;
        let (bottom, top) = extent(self.anchor.y, 1)?;
        let (north, south) = extent(self.anchor.z, 2)?;
        Some((north..=south).flat_map(move |z| {
            (bottom..=top).flat_map(move |y| {
                let exposed_row = z == north || z == south || y == bottom || y == top;
                let count = if exposed_row { right - left + 1 } else { 2 };
                (0..count).map(move |i| Pos {
                    x: if exposed_row {
                        left + i
                    } else if i == 0 {
                        left
                    } else {
                        right
                    },
                    y,
                    z,
                })
            })
        }))
    }

    pub fn index(self, at: [i32; 3]) -> Option<usize> {
        let offset = self.transform.forward(at);
        let [x, y, z] = std::array::from_fn::<_, 3, _>(|i| {
            usize::try_from(offset[i] - self.min[i])
                .ok()
                .filter(|&pos| pos < self.size[i])
        });
        let [w, _, d] = self.size;
        Some(x? + w * (z? + d * y?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glue_box_turn_uses_the_continuous_block_center_and_preserves_extent() {
        let placement = Placement::new(
            Pos {
                x: 10,
                y: 20,
                z: 30,
            },
            Transform::new(2, 1).unwrap(),
            [4, 2, 3],
        )
        .unwrap();
        let original = crate::glue::GlueBox::checked([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]).unwrap();
        let turned = placement.glue(original).unwrap();
        assert_eq!(turned.bounds(), ([10.0, 20.0, 29.0], [11.0, 21.0, 31.0]));
        assert_eq!(turned.center(), [10.5, 20.0, 30.0]);
    }

    #[test]
    fn rectangular_signed_placement_uses_mirror_before_turn_and_world_order() {
        let anchor = Pos { x: -8, y: 91, z: 6 };
        let t = Transform::new(2, 1).unwrap();
        let p = Placement::new(anchor, t, [4, 2, 2]).unwrap();
        assert_eq!(p.len(), 16);
        assert_eq!(p.cell(0), Some((Pos { x: -9, y: 91, z: 3 }, [3, 0, 1])));
        assert_eq!(p.cell(7), Some((anchor, [0, 0, 0])));
        assert_eq!(p.index([0, 0, 0]), Some(7));
        assert_eq!(p.index([3, 0, 1]), Some(0));
        assert_eq!(p.index([4, 0, 1]), None);
    }

    #[test]
    fn rotated_rectangular_shell_has_each_face_edge_and_corner_once() {
        let anchor = Pos { x: -8, y: 91, z: 6 };
        let p = Placement::new(anchor, Transform::new(2, 1).unwrap(), [4, 2, 2]).unwrap();
        let shell = p.outer_shell().unwrap().collect::<Vec<_>>();
        assert_eq!(shell.len(), 80);
        assert_eq!(
            shell.iter().collect::<std::collections::HashSet<_>>().len(),
            80
        );
        assert_eq!(
            shell.first(),
            Some(&Pos {
                x: -10,
                y: 90,
                z: 2
            })
        );
        assert_eq!(shell.last(), Some(&Pos { x: -7, y: 93, z: 7 }));
        for (pos, _) in (0..p.len()).filter_map(|index| p.cell(index)) {
            assert!(!shell.contains(&pos));
        }
    }

    #[test]
    fn every_released_transform_has_a_unique_round_trip_and_checks_bounds() {
        for mirror in 0..3 {
            for rotation in 0..4 {
                let p = Placement::new(
                    Pos { x: 21, y: 4, z: -3 },
                    Transform::new(mirror, rotation).unwrap(),
                    [4, 3, 7],
                )
                .unwrap();
                for i in 0..p.len() {
                    let (_, raw) = p.cell(i).unwrap();
                    assert_eq!(p.index(raw), Some(i));
                }
                assert!(p.cell(p.len()).is_none());
            }
        }
        assert!(Transform::new(3, 0).is_none());
        assert!(Transform::new(0, 4).is_none());
        assert!(
            Placement::new(
                Pos {
                    x: i32::MAX,
                    y: 64,
                    z: 0
                },
                Transform::IDENTITY,
                [2, 1, 2],
            )
            .is_none()
        );
    }
}

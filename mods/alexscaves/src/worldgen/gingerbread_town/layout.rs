//! Released 2.0.2 town graph: a rotated square, its first road and the
//! original bounded queue of road/house descendants. No template bytes ship.

use moddedmc_api::{Pos, structure_cells::Rotation};

pub(super) const FIRST_LENGTH: i32 = 30;
pub(super) const FIRST_BRANCHES: i32 = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Bearing(pub(super) u8);

impl Bearing {
    pub(super) fn step(self) -> [i32; 2] {
        [[0, -1], [1, 0], [0, 1], [-1, 0]][usize::from(self.0)]
    }

    pub(super) fn turn(self) -> Rotation {
        super::super::templates::ROTATIONS[usize::from(self.0)]
    }

    fn along(self, start: Pos, distance: i32) -> Pos {
        let [x, z] = self.step();
        start.offset(x * distance, 0, z * distance)
    }

    fn across(self, mut draw: impl FnMut(i32) -> Option<i32>) -> Option<Self> {
        let mut pick = self;
        for _ in 0..256 {
            if pick.0 % 2 != self.0 % 2 {
                break;
            }
            // ACMath.HORIZONTAL_DIRECTIONS is North, East, South, West.
            pick = Self(u8::try_from(draw(4)?).ok()?);
        }
        Some(pick)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Box3 {
    pub(super) min: Pos,
    pub(super) max: Pos,
}

impl Box3 {
    fn between(a: Pos, b: Pos) -> Self {
        Self {
            min: Pos {
                x: a.x.min(b.x),
                y: a.y.min(b.y),
                z: a.z.min(b.z),
            },
            max: Pos {
                x: a.x.max(b.x),
                y: a.y.max(b.y),
                z: a.z.max(b.z),
            },
        }
    }

    fn intersects(self, other: Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Road {
    pub(super) origin: Pos,
    pub(super) length: i32,
    pub(super) branches: i32,
    pub(super) direction: Bearing,
}

impl Road {
    fn bounds(self) -> Box3 {
        let mut bounds = Box3::between(self.origin, self.direction.along(self.origin, self.length));
        bounds.min.y = -64;
        bounds.max.y = self.origin.y + 10;
        bounds
    }

    pub(super) fn column(self, distance: i32) -> Pos {
        self.direction.along(self.origin, distance)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct House {
    /// Zero is the Town Center. The ten houses follow original ordinal order.
    pub(super) template: u8,
    /// The transformed template's effective zero coordinate, before floor alignment.
    pub(super) origin: Pos,
    pub(super) direction: Bearing,
    pub(super) bounds: Box3,
}

impl House {
    fn around(
        template: u8,
        center: Pos,
        direction: Bearing,
        size: [i32; 3],
        roadside: bool,
    ) -> Self {
        let [width, height, depth] = size;
        let swapped = direction.0 % 2 != 0;
        let (rw, rd) = if swapped {
            (depth, width)
        } else {
            (width, depth)
        };
        let mut min = center.offset(-rw / 2, 0, -rd / 2);
        if roadside {
            let [x, z] = direction.step();
            min = min.offset(x * -(rw / 2 + 1), 0, z * -(rd / 2 + 1));
        }
        let origin = match direction.0 {
            0 => min,
            1 => min.offset(depth - 1, 0, 0),
            2 => min.offset(width - 1, 0, depth - 1),
            _ => min.offset(0, 0, width - 1),
        };
        Self {
            template,
            origin,
            direction,
            bounds: Box3 {
                min,
                max: min.offset(rw - 1, height - 1, rd - 1),
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Plan {
    Road(Road),
    House(House),
}

impl Plan {
    fn bounds(self) -> Box3 {
        match self {
            Self::Road(road) => road.bounds(),
            Self::House(house) => house.bounds,
        }
    }

    fn clashes(self, old: Self) -> bool {
        let mut old_box = old.bounds();
        if let (Self::Road(new_road), Self::Road(old_road)) = (self, old)
            && new_road.direction == old_road.direction
        {
            // The released inflateRoadBox translates both ends along its
            // absolute axis by two; it does not enlarge or move across.
            let [x, z] = old_road.direction.step();
            old_box.min = old_box.min.offset(2 * x.abs(), 0, 2 * z.abs());
            old_box.max = old_box.max.offset(2 * x.abs(), 10, 2 * z.abs());
        }
        self.bounds().intersects(old_box)
    }
}

fn candidates(
    road: Road,
    sizes: &[[i32; 3]; 11],
    draw: &mut impl FnMut(i32) -> Option<i32>,
    mut accept: impl FnMut(Plan),
) -> Option<()> {
    for _ in 0..road.branches {
        let direction = road.direction.across(&mut *draw)?;
        let minimum = (road.length / 5).max(2);
        let distance = minimum + draw((road.length - minimum).max(1))?;
        let anchor = road.column(distance + 1);
        // Legacy structure starts draw exactly one 24-bit roll for nextFloat.
        let candidate = if draw(1 << 24)? < 1 << 23 {
            let template = u8::try_from(draw(10)?).ok()?.checked_add(1)?;
            Plan::House(House::around(
                template,
                anchor,
                direction,
                sizes[usize::from(template)],
                true,
            ))
        } else {
            Plan::Road(Road {
                origin: anchor,
                length: (road.length / 2).max(4),
                branches: road.branches - 1,
                direction,
            })
        };
        accept(candidate);
    }
    Some(())
}

/// Preserve the original random pending-piece removal, including the Town
/// Center, which consumes its draw but does not grow further pieces.
pub(super) fn town(
    origin: Pos,
    sizes: &[[i32; 3]; 11],
    mut draw: impl FnMut(i32) -> Option<i32>,
) -> Option<Vec<Plan>> {
    let direction = Bearing(u8::try_from(draw(4)?).ok()?);
    let first = Road {
        origin,
        length: FIRST_LENGTH,
        branches: FIRST_BRANCHES,
        direction,
    };
    let square = Plan::House(House::around(0, origin, direction, sizes[0], false));
    let mut pieces = vec![Plan::Road(first), square];
    let mut pending = vec![square];
    let mut road = first;
    loop {
        candidates(road, sizes, &mut draw, |candidate| {
            if pending.iter().copied().any(|old| candidate.clashes(old)) {
                return;
            }
            pending.push(candidate);
            pieces.push(candidate);
        })?;
        road = loop {
            if pending.is_empty() {
                return Some(pieces);
            }
            let index = usize::try_from(draw(i32::try_from(pending.len()).ok()?)?).ok()?;
            if let Plan::Road(next) = pending.remove(index) {
                break next;
            }
        };
    }
}

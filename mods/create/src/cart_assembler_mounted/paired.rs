//! A second rail anchor is a passenger of the existing mounted-cargo owner,
//! not a second copy of the structure or a paid loose coupling.
use super::*;
use crate::cart_assembler_rail::{CartAction, PassageRail};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Mate {
    #[serde(with = "cart_uuid")]
    pub(super) id: CartId,
    /// Offset in the original rail plane; its length is the link's rest length.
    pub(super) offset: [i32; 2],
}

impl Mate {
    pub(super) fn length(&self) -> f64 {
        f64::from(self.offset[0]).hypot(f64::from(self.offset[1]))
    }

    pub(super) fn angle(&self, front: [f64; 3], rear: [f64; 3]) -> f32 {
        let actual = (front[2] - rear[2]).atan2(rear[0] - front[0]);
        let initial = -f64::from(self.offset[1]).atan2(f64::from(self.offset[0]));
        ((actual - initial).to_degrees() as f32 + 180.0).rem_euclid(360.0) - 180.0
    }

    pub(super) fn with_cart<T>(
        &self,
        world: World<'_>,
        visit: impl FnOnce(Entity<'_>, [f64; 3]) -> T,
    ) -> Option<T> {
        entities::require()
            .ok()?
            .with_entity_uuid(world, self.id, |actual, cart| {
                if actual.id() != world.id() {
                    return None;
                }
                Some(visit(cart, body_position(cart)?))
            })?
    }
}

fn offset_along(origin: Pos, at: Pos, axis: u8, maximum: u32) -> Option<[i32; 2]> {
    let dx = at.x.checked_sub(origin.x)?;
    let dz = at.z.checked_sub(origin.z)?;
    let distance = if axis == 0 {
        (dz == 0).then_some(dx)?
    } else {
        (dx == 0).then_some(dz)?
    };
    (origin.y == at.y && (2..=maximum).contains(&distance.unsigned_abs())).then_some([dx, dz])
}

pub(super) fn aligned_shell(
    world: World<'_>,
    departure: Passage,
    at: Pos,
) -> Option<([i32; 2], PassageRail)> {
    let offset = offset_along(
        departure.pos,
        at,
        departure.axis,
        crate::cart_couplings::max_length().unsigned_abs(),
    )?;
    let rail = cart_assembler_rail::passage_rail(world.entity_snapshot(at)?.state)?;
    (rail.axis() == departure.axis).then_some((offset, rail))
}

pub(super) fn capture(
    world: World<'_>,
    owner: Entity<'_>,
    departure: Passage,
    blocks: &Blocks,
    anchor: Pos,
) -> Option<Mate> {
    let entities = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    for block in blocks.positions(anchor) {
        let support = Pos {
            y: block.y - 1,
            ..block
        };
        let Some((offset, _)) = aligned_shell(world, departure, support) else {
            continue;
        };
        let lo = [
            f64::from(support.x),
            f64::from(support.y),
            f64::from(support.z),
        ];
        for id in entities.entities_in(world, lo, lo.map(|v| v + 1.0), owner.id()) {
            if let Some(mate) = entities
                .with_entity(world, id, |candidate| {
                    let point = body_position(candidate)?;
                    let id = mobs.uuid(candidate)?;
                    (cart_cell(point) == support && mobs.passengers(candidate).is_empty())
                        .then_some(Mate { id, offset })
                })
                .flatten()
            {
                return Some(mate);
            }
        }
    }
    None
}

pub(super) fn landing(world: World<'_>, pos: Pos) -> Option<PassageRail> {
    let rail = cart_assembler_rail::passage_rail(world.entity_snapshot(pos)?.state)?;
    matches!(
        rail.action(true),
        CartAction::Demount | CartAction::DemountBrake
    )
    .then_some(rail)
}

pub(super) fn matching_exit(
    world: World<'_>,
    mate: &Mate,
    primary: Pos,
    secondary: Pos,
    angle: f32,
) -> bool {
    let [x, z] = mate.offset;
    let expected = StructureTransform {
        incline: None,
        anchor: primary,
        axis: 1,
        angle,
    }
    .apply([x, 0, z]);
    if expected != secondary {
        return false;
    }
    let axis = u8::from(primary.x == secondary.x);
    [primary, secondary]
        .into_iter()
        .all(|pos| landing(world, pos).is_some_and(|shell| shell.axis() == axis))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_anchor_is_on_the_same_loaded_axis() {
        let here = Pos {
            x: 10,
            y: 64,
            z: 12,
        };
        assert_eq!(
            offset_along(here, Pos { x: 6, ..here }, 0, 32),
            Some([-4, 0])
        );
        assert_eq!(
            offset_along(here, Pos { z: 14, ..here }, 1, 32),
            Some([0, 2])
        );
        assert_eq!(offset_along(here, Pos { z: 13, ..here }, 1, 32), None);
        assert_eq!(offset_along(here, Pos { x: 43, ..here }, 0, 32), None);
        assert_eq!(
            offset_along(
                here,
                Pos {
                    x: 12,
                    y: 65,
                    ..here
                },
                0,
                32
            ),
            None
        );
    }

    #[test]
    fn paired_rotation_uses_both_real_cart_centers() {
        let mate = Mate {
            id: [0; 16],
            offset: [4, 0],
        };
        assert_eq!(mate.angle([0.0; 3], [4.0, 0.0, 0.0]), 0.0);
        assert_eq!(mate.angle([0.0; 3], [0.0, 0.0, -4.0]), 90.0);
    }
}

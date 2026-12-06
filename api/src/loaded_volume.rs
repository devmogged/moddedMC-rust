//! Native collision shapes and water in loaded world-space volumes.

use crate::{InterfaceUnavailable, abi, content::World, entities::Entity, require_interface};

#[derive(Clone, Copy)]
pub struct LoadedVolume(&'static abi::LoadedVolumeV1);

#[derive(Clone, Copy)]
pub struct RotatedVolume(&'static abi::LoadedVolumeV2);

#[derive(Clone, Copy)]
pub struct MovementShapes(&'static abi::LoadedVolumeV3);

#[derive(Clone, Copy)]
pub struct Contacts(&'static abi::VolumeContactsV1);

#[derive(Clone, Copy)]
pub struct CellReplace(&'static abi::LoadedCellReplaceV1);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inspection {
    pub blocked: bool,
    pub water_volume: f64,
    pub water_surface: Option<f64>,
}

pub fn require() -> Result<LoadedVolume, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:loaded_volume v1.
    unsafe { require_interface(abi::LOADED_VOLUME, 1) }.map(LoadedVolume)
}

pub fn require_rotated() -> Result<RotatedVolume, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:loaded_volume v2.
    unsafe { require_interface(abi::LOADED_VOLUME, 2) }.map(RotatedVolume)
}

pub fn require_movement_shapes() -> Result<MovementShapes, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:loaded_volume v3.
    unsafe { require_interface(abi::LOADED_VOLUME, 3) }.map(MovementShapes)
}

impl MovementShapes {
    /// Absolute block collision boxes using the entity's native movement context.
    /// None means the query cannot establish collision for the entire volume.
    pub fn blocks(
        self,
        world: World<'_>,
        entity: Entity<'_>,
        bounds: abi::CollisionBox,
        ignored_blocks: &[&str],
    ) -> Option<Vec<abi::CollisionBox>> {
        let ignored: Vec<_> = ignored_blocks
            .iter()
            .map(|&id| abi::Str::from(id))
            .collect();
        collect_contacts(|out| {
            // SAFETY: the entity, world, IDs and output slice are borrowed.
            unsafe {
                (self.0.block_collisions)(
                    world.raw(),
                    entity.raw(),
                    bounds,
                    ignored.as_ptr(),
                    ignored.len(),
                    out.as_mut_ptr(),
                    out.len(),
                )
            }
        })
    }
}

pub fn require_contacts() -> Result<Contacts, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:volume_contacts v1.
    unsafe { require_interface(abi::VOLUME_CONTACTS, 1) }.map(Contacts)
}

pub fn require_cell_replace() -> Result<CellReplace, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:loaded_cell_replace v1.
    unsafe { require_interface(abi::LOADED_CELL_REPLACE, 1) }.map(CellReplace)
}

impl CellReplace {
    /// Atomically replace the loaded block at `pos` if its exact state still
    /// equals `expected`. Block types may differ; normal replacement and
    /// neighbor notifications run without mining loot.
    pub fn replace_state(self, world: World<'_>, pos: abi::Pos, expected: u32, next: u32) -> bool {
        self.replace(
            world,
            abi::VolumeCell {
                pos,
                state: expected,
            },
            next,
        )
    }

    /// Replaces exactly the state observed by a contact query, even across
    /// block types (e.g. ice to water). A stale or unloaded cell returns false.
    pub fn replace(self, world: World<'_>, cell: abi::VolumeCell, next_state: u32) -> bool {
        // SAFETY: the world is borrowed for this call.
        unsafe { (self.0.replace)(world.raw(), cell, next_state) }
    }
}

/// Positive-volume intersection of two yaw-rotated cuboids. Used for
/// mod-defined hulls whose geometry is not represented by native hitboxes.
/// Invalid bounds or nonfinite angles are rejected.
pub fn overlaps(a: abi::RotatedBox, b: abi::RotatedBox) -> Option<bool> {
    fn axes(volume: abi::RotatedBox) -> Option<[[f64; 2]; 2]> {
        if !volume.yaw_degrees.is_finite()
            || (0..3).any(|i| {
                !volume.bounds.min[i].is_finite()
                    || !volume.bounds.max[i].is_finite()
                    || volume.bounds.min[i] >= volume.bounds.max[i]
            })
        {
            return None;
        }
        let (sin, cos) = volume.yaw_degrees.rem_euclid(360.0).to_radians().sin_cos();
        Some([[cos, sin], [-sin, cos]])
    }
    let aa = axes(a)?;
    let ba = axes(b)?;
    if a.bounds.min[1] >= b.bounds.max[1] || b.bounds.min[1] >= a.bounds.max[1] {
        return Some(false);
    }
    let center = |v: abi::RotatedBox, i: usize| v.bounds.min[i] * 0.5 + v.bounds.max[i] * 0.5;
    let half = |v: abi::RotatedBox, i: usize| v.bounds.max[i] * 0.5 - v.bounds.min[i] * 0.5;
    let delta = [center(b, 0) - center(a, 0), center(b, 2) - center(a, 2)];
    let dot = |a: [f64; 2], b: [f64; 2]| a[0] * b[0] + a[1] * b[1];
    for axis in aa.into_iter().chain(ba) {
        let radius = |v, axes: [[f64; 2]; 2]| {
            half(v, 0) * dot(axes[0], axis).abs() + half(v, 2) * dot(axes[1], axis).abs()
        };
        let distance = dot(delta, axis).abs();
        let total = radius(a, aa) + radius(b, ba);
        if !distance.is_finite() || !total.is_finite() {
            return None;
        }
        if distance >= total {
            return Some(false);
        }
    }
    Some(true)
}

impl Contacts {
    /// Return every matching cell overlapping the rotated volume, including
    /// non-solid plants. Unknown block IDs or unloaded terrain return None.
    pub fn blocks(
        self,
        world: World<'_>,
        volume: abi::RotatedBox,
        blocks: &[&str],
    ) -> Option<Vec<abi::VolumeCell>> {
        let blocks: Vec<_> = blocks.iter().map(|&id| abi::Str::from(id)).collect();
        collect_contacts(|out| {
            // SAFETY: the world, block IDs and output slice are borrowed.
            unsafe {
                (self.0.blocks)(
                    world.raw(),
                    volume,
                    blocks.as_ptr(),
                    blocks.len(),
                    out.as_mut_ptr(),
                    out.len(),
                )
            }
        })
    }

    /// Native entity bodies overlapping a rotated volume. Custom multipart
    /// hull geometry must be tested separately by its owning mod.
    pub fn entities(
        self,
        world: World<'_>,
        volume: abi::RotatedBox,
        except: i32,
    ) -> Option<Vec<i32>> {
        collect_contacts(|out| {
            // SAFETY: the world and output slice are borrowed.
            unsafe { (self.0.entities)(world.raw(), volume, except, out.as_mut_ptr(), out.len()) }
        })
    }
}

fn collect_contacts<T: Default + Clone>(
    mut query: impl FnMut(&mut [T]) -> usize,
) -> Option<Vec<T>> {
    let mut out = vec![T::default(); 32];
    let mut count = query(&mut out);
    if count > 32_768 {
        return None;
    }
    if count > out.len() {
        out.resize(count, T::default());
        count = query(&mut out);
    }
    if count > out.len() {
        return None;
    }
    out.truncate(count);
    Some(out)
}

impl RotatedVolume {
    /// Inspect a cuboid rotated by yaw in degrees about its vertical center.
    /// Water volume is measured inside the rotated shape, not its envelope.
    pub fn inspect(
        self,
        world: World<'_>,
        min: [f64; 3],
        max: [f64; 3],
        yaw_degrees: f64,
        ignored_blocks: &[&str],
    ) -> Option<Inspection> {
        let ignored: Vec<_> = ignored_blocks
            .iter()
            .map(|&id| abi::Str::from(id))
            .collect();
        let mut result = abi::LoadedVolumeResult::default();
        // SAFETY: all arguments are borrowed only for the call.
        if !unsafe {
            (self.0.inspect_rotated)(
                world.raw(),
                abi::CollisionBox { min, max },
                yaw_degrees,
                ignored.as_ptr(),
                ignored.len(),
                &raw mut result,
            )
        } {
            return None;
        }
        Some(result.into())
    }
}

impl From<abi::LoadedVolumeResult> for Inspection {
    fn from(result: abi::LoadedVolumeResult) -> Self {
        Self {
            blocked: result.blocked,
            water_volume: result.water_volume,
            water_surface: (result.water_volume > 0.0).then_some(result.water_surface),
        }
    }
}

impl LoadedVolume {
    /// Inspect a world-space box. Excluded block IDs affect collision only.
    /// None means the complete terrain query could not be performed.
    pub fn inspect(
        self,
        world: World<'_>,
        min: [f64; 3],
        max: [f64; 3],
        ignored_blocks: &[&str],
    ) -> Option<Inspection> {
        let ignored: Vec<_> = ignored_blocks
            .iter()
            .map(|&id| abi::Str::from(id))
            .collect();
        let mut result = abi::LoadedVolumeResult::default();
        // SAFETY: the world, IDs and output are borrowed for the call.
        if !unsafe {
            (self.0.inspect)(
                world.raw(),
                abi::CollisionBox { min, max },
                ignored.as_ptr(),
                ignored.len(),
                &raw mut result,
            )
        } {
            return None;
        }
        Some(result.into())
    }
}

#[cfg(test)]
mod contact_tests {
    use super::*;

    #[test]
    fn rotated_hulls_do_not_collide_at_empty_envelope_corners() {
        let hull = abi::RotatedBox {
            bounds: abi::CollisionBox {
                min: [-2., 0., -0.5],
                max: [2., 1., 0.5],
            },
            yaw_degrees: 45.,
        };
        let corner = abi::RotatedBox {
            bounds: abi::CollisionBox {
                min: [-1.5, 0., 1.],
                max: [-1., 1., 1.5],
            },
            yaw_degrees: 0.,
        };
        assert_eq!(overlaps(hull, corner), Some(false));
        assert_eq!(overlaps(hull, hull), Some(true));
        assert_eq!(overlaps(corner, hull), Some(false));
        let above = abi::RotatedBox {
            bounds: abi::CollisionBox {
                min: [-2., 1., -0.5],
                max: [2., 2., 0.5],
            },
            ..hull
        };
        assert_eq!(overlaps(hull, above), Some(false));
        assert_eq!(
            overlaps(
                hull,
                abi::RotatedBox {
                    yaw_degrees: f64::NAN,
                    ..hull
                }
            ),
            None
        );
    }

    #[test]
    fn contact_queries_never_report_a_partial_result_as_complete() {
        let mut calls = 0;
        let result = collect_contacts::<i32>(|out| {
            calls += 1;
            for (i, item) in out.iter_mut().enumerate() {
                *item = i as i32;
            }
            40
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(result, (0..40).collect::<Vec<_>>());
        assert!(collect_contacts::<i32>(|_| usize::MAX).is_none());
        assert!(collect_contacts::<i32>(|out| out.len() + 1).is_none());
    }
}

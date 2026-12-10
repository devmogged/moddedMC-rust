//! Pure collision ordering and hit semantics from the MIT Musket bullet design.
//!
//! The host must supply trustworthy entity bounds, previous-tick bounds,
//! solid-block occlusion and entity/team permissions. There is intentionally
//! no real damage call or mutation here; the live callback owns that work.

use crate::ballistics::{Segment, Vec3};

const EPSILON: f64 = 1.0e-12;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl Bounds {
    pub fn valid(self) -> bool {
        self.min
            .0
            .iter()
            .chain(self.max.0.iter())
            .all(|n| n.is_finite())
            && (0..3).all(|i| self.max.0[i] >= self.min.0[i])
    }

    /// Slab clipping against the *finite* segment. Returns entry time in
    /// [0,1] or None. Also accepts a point ray originating inside a box.
    pub fn clip(self, segment: Segment) -> Option<f64> {
        if !self.valid()
            || !segment
                .from
                .0
                .iter()
                .chain(segment.to.0.iter())
                .all(|v| v.is_finite())
        {
            return None;
        }
        let mut t_min: f64 = 0.0;
        let mut t_max: f64 = 1.0;
        for axis in 0..3 {
            let start = segment.from.0[axis];
            let delta = segment.to.0[axis] - start;
            if delta.abs() < EPSILON {
                if start < self.min.0[axis] || start > self.max.0[axis] {
                    return None;
                }
            } else {
                let t0 = (self.min.0[axis] - start) / delta;
                let t1 = (self.max.0[axis] - start) / delta;
                t_min = t_min.max(t0.min(t1));
                t_max = t_max.min(t0.max(t1));
                if t_min > t_max {
                    return None;
                }
            }
        }
        Some(t_min)
    }

    pub fn head_zone(self) -> Option<Self> {
        if !self.valid() {
            return None;
        }
        // Source headshots use the upper average horizontal body width as the
        // head-height estimate, not an arbitrary fixed player Y threshold.
        let width = (self.max.0[0] - self.min.0[0] + self.max.0[2] - self.min.0[2]) * 0.5;
        let mut head = self;
        head.min.0[1] = (self.max.0[1] - width).max(self.min.0[1]);
        Some(head)
    }

    /// BulletEntity.java:347-353 uses AABB.clip, which requires an entry
    /// face strictly between the ray endpoints.
    pub fn clips_head(self, segment: Segment) -> bool {
        self.head_zone()
            .and_then(|head| head.clip(segment))
            .is_some_and(|fraction| fraction > 0.0 && fraction < 1.0)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum BlockEffect {
    None,
    IgniteTnt,
    Destroy,
    DropResources,
}

/// Source bullets destroy glass panes, drop flowerpot/chorus loot or ignite
/// TNT only after an energy-weighted roll. Actual authority and block tags
/// come from the host, and client-side blocks must never be mutated directly.
pub fn block_effect(
    is_tnt: bool,
    destroyed_tag: bool,
    dropped_tag: bool,
    energy: f64,
    pellets: u8,
    roll: f64,
) -> BlockEffect {
    if pellets == 0 || !energy.is_finite() || !roll.is_finite() || !(0.0..1.0).contains(&roll) {
        return BlockEffect::None;
    }
    let probability = if pellets > 1 {
        energy * 1.5 / f64::from(pellets)
    } else {
        energy
    };
    if roll >= probability {
        return BlockEffect::None;
    }
    if is_tnt {
        BlockEffect::IgniteTnt
    } else if destroyed_tag {
        BlockEffect::Destroy
    } else if dropped_tag {
        BlockEffect::DropResources
    } else {
        BlockEffect::None
    }
}

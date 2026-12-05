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

    /// BulletEntity translates the current box to the previous tick's
    /// position only if its current box misses the ray.
    pub fn previous_hit(
        self,
        segment: Segment,
        current_position: Vec3,
        previous_position: Vec3,
    ) -> Option<(f64, Self)> {
        if self.clip(segment).is_some() {
            return None;
        }
        let delta = previous_position.plus(current_position.scale(-1.0));
        let previous = Self {
            min: self.min.plus(delta),
            max: self.max.plus(delta),
        };
        previous.clip(segment).map(|fraction| (fraction, previous))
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

#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    pub stable_id: &'a str,
    pub current_bounds: Bounds,
    pub previous_bounds: Option<Bounds>,
    pub can_be_hit: bool,
    pub headshotable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntityHit<'a> {
    pub stable_id: &'a str,
    pub fraction: f64,
    pub headshot: bool,
}

/// If a block is hit at normalized fraction `block_before`, only targets in
/// front of that solid block may be struck. Collision tie goes to the block.
/// The host is responsible for excluding the projectile owner and spectators.
pub fn nearest_entity_hit<'a>(
    segment: Segment,
    block_before: Option<f64>,
    targets: impl IntoIterator<Item = Target<'a>>,
    pellet_count: u8,
) -> Option<EntityHit<'a>> {
    let block_time = block_before.filter(|t| t.is_finite() && (0.0..=1.0).contains(t));
    let mut closest: Option<EntityHit<'a>> = None;
    for target in targets {
        if !target.can_be_hit {
            continue;
        }
        let hit = target
            .current_bounds
            .clip(segment)
            .map(|t| (t, target.current_bounds))
            .or_else(|| {
                target
                    .previous_bounds
                    .and_then(|bounds| bounds.clip(segment).map(|t| (t, bounds)))
            });
        let Some((fraction, bounds)) = hit else {
            continue;
        };
        if block_time.is_some_and(|block| fraction >= block) {
            continue;
        }
        let headshot = pellet_count == 1 && target.headshotable && bounds.clips_head(segment);
        let candidate = EntityHit {
            stable_id: target.stable_id,
            fraction,
            headshot,
        };
        if closest.is_none_or(|old| {
            fraction < old.fraction
                || ((fraction - old.fraction).abs() < EPSILON
                    && candidate.stable_id < old.stable_id)
        }) {
            closest = Some(candidate);
        }
    }
    closest
}

#[derive(Debug, Clone, Copy)]
pub struct Permission {
    pub same_team: bool,
    pub friendly_fire_enabled: bool,
    pub shooter_is_player: bool,
    pub target_is_player: bool,
    pub player_can_harm_target: bool,
}

pub fn may_damage(permission: Permission) -> bool {
    (!permission.same_team || permission.friendly_fire_enabled)
        && (!permission.shooter_is_player
            || !permission.target_is_player
            || permission.player_can_harm_target)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn segment() -> Segment {
        Segment {
            from: Vec3([0.0, 1.65, 0.0]),
            to: Vec3([12.0, 1.65, 0.0]),
        }
    }
    fn target<'a>(id: &'a str, x: f64) -> Target<'a> {
        Target {
            stable_id: id,
            current_bounds: Bounds {
                min: Vec3([x - 0.3, 0.0, -0.3]),
                max: Vec3([x + 0.3, 1.8, 0.3]),
            },
            previous_bounds: None,
            can_be_hit: true,
            headshotable: true,
        }
    }

    #[test]
    fn slab_clips_target_in_trajectory_not_a_behind_or_far_target() {
        let first = target("near", 3.0);
        assert!((first.current_bounds.clip(segment()).unwrap() - 2.7 / 12.0).abs() < 1e-10);
        assert!(
            target("behind", -3.0)
                .current_bounds
                .clip(segment())
                .is_none()
        );
        assert!(
            target("beyond", 16.0)
                .current_bounds
                .clip(segment())
                .is_none()
        );
        let inside = Segment {
            from: Vec3([3.0, 1.0, 0.0]),
            to: Vec3([3.2, 1.0, 0.0]),
        };
        assert_eq!(first.current_bounds.clip(inside), Some(0.0));
    }

    #[test]
    fn solid_block_stops_entities_behind_it() {
        let entities = [target("behind_wall", 8.0), target("front", 2.0)];
        assert_eq!(
            nearest_entity_hit(segment(), Some(0.4), entities, 1)
                .unwrap()
                .stable_id,
            "front"
        );
        assert!(nearest_entity_hit(segment(), Some(0.1), entities, 1).is_none());
    }

    #[test]
    fn nearest_target_is_independent_of_iteration_order() {
        let entries = [target("far", 8.0), target("near", 3.0)];
        assert_eq!(
            nearest_entity_hit(segment(), None, entries, 1)
                .unwrap()
                .stable_id,
            "near"
        );
        assert_eq!(
            nearest_entity_hit(segment(), None, entries.into_iter().rev(), 1)
                .unwrap()
                .stable_id,
            "near"
        );
    }

    #[test]
    fn headshots_are_tagged_entity_only_and_not_pellets() {
        let entity = target("player", 3.0);
        assert!(
            nearest_entity_hit(segment(), None, [entity], 1)
                .unwrap()
                .headshot
        );
        assert!(
            !nearest_entity_hit(segment(), None, [entity], 9)
                .unwrap()
                .headshot
        );
        assert!(
            !nearest_entity_hit(
                segment(),
                None,
                [Target {
                    headshotable: false,
                    ..entity
                }],
                1
            )
            .unwrap()
            .headshot
        );
        let low = Segment {
            from: Vec3([0.0, 0.25, 0.0]),
            to: Vec3([12.0, 0.25, 0.0]),
        };
        assert!(!nearest_entity_hit(low, None, [entity], 1).unwrap().headshot);
    }

    #[test]
    fn headshots_require_entering_the_head_between_ray_endpoints() {
        let bounds = target("player", 3.0).current_bounds;
        let inside = Vec3([3.0, 1.65, 0.0]);
        let outside = Vec3([0.0, 1.65, 0.0]);
        let face = Vec3([bounds.min.0[0], 1.65, 0.0]);
        assert!(bounds.clips_head(Segment {
            from: outside,
            to: inside,
        }));
        assert!(!bounds.clips_head(Segment {
            from: inside,
            to: outside,
        }));
        assert!(!bounds.clips_head(Segment {
            from: outside,
            to: face,
        }));
        assert!(!bounds.clips_head(Segment {
            from: face,
            to: inside,
        }));
    }

    #[test]
    fn moving_entity_previous_bounds_are_considered_on_miss() {
        let entity = Target {
            current_bounds: target("zombie", 20.0).current_bounds,
            previous_bounds: Some(target("zombie", 8.0).current_bounds),
            ..target("zombie", 20.0)
        };
        let hit = nearest_entity_hit(segment(), None, [entity], 1).unwrap();
        assert!((hit.fraction - 7.7 / 12.0).abs() < 1e-10);
    }

    #[test]
    fn previous_position_translates_the_box_only_when_current_box_misses() {
        let current = target("zombie", 8.0).current_bounds;
        let moved = Bounds {
            min: current.min.plus(Vec3([0.0, 0.0, 0.5])),
            max: current.max.plus(Vec3([0.0, 0.0, 0.5])),
        };
        let (fraction, previous) = moved
            .previous_hit(segment(), Vec3([8.0, 0.0, 0.5]), Vec3([8.0, 0.0, 0.0]))
            .unwrap();
        assert!((fraction - 7.7 / 12.0).abs() < 1e-10);
        assert!(previous.clips_head(segment()));
        assert!(
            current
                .previous_hit(segment(), Vec3([8.0, 0.0, 0.0]), Vec3([2.0, 0.0, 0.0]))
                .is_none()
        );
    }

    #[test]
    fn explicit_pvp_and_friendly_fire_gate_damage() {
        let mut p = Permission {
            same_team: true,
            friendly_fire_enabled: false,
            shooter_is_player: true,
            target_is_player: true,
            player_can_harm_target: true,
        };
        assert!(!may_damage(p));
        p.friendly_fire_enabled = true;
        assert!(may_damage(p));
        p.player_can_harm_target = false;
        assert!(!may_damage(p));
        p.shooter_is_player = false;
        assert!(may_damage(p));
    }

    #[test]
    fn bullet_block_effects_obey_tags_probabilities_and_priority() {
        assert_eq!(
            block_effect(true, true, true, 1.0, 1, 0.3),
            BlockEffect::IgniteTnt
        );
        assert_eq!(
            block_effect(false, true, true, 1.0, 1, 0.3),
            BlockEffect::Destroy
        );
        assert_eq!(
            block_effect(false, false, true, 1.0, 1, 0.3),
            BlockEffect::DropResources
        );
        assert_eq!(
            block_effect(true, false, false, 0.2, 9, 0.5),
            BlockEffect::None
        );
        assert_eq!(
            block_effect(true, false, false, 0.0, 1, 0.0),
            BlockEffect::None
        );
        assert_eq!(
            block_effect(true, false, false, f64::NAN, 1, 0.0),
            BlockEffect::None
        );
    }
}

//! Context-rich native player placement, replacement and state support registration.
use std::{marker::PhantomData, sync::OnceLock};

use super::{WORLD_TABLE, World};
use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, guard, require_interface, s};

/// A release-derived direction only. Position, permission, water, item components and
/// payment remain decisions of each caller's real placement transaction.
#[derive(Clone, Copy, Debug)]
pub enum LookRule {
    /// Horizontal direction opposite to the player's look.
    HorizontalOpposite,
    /// Nearest cardinal direction opposite to the player's look.
    NearestOpposite,
    /// Horizontal facing except when the release's strict pitch cutoffs are crossed.
    Oriented { down: f32, up: f32 },
}

const HORIZONTAL_NAMES: [&str; 4] = ["north", "east", "south", "west"];
const UP_NAMES: [&str; 4] = ["up_north", "up_east", "up_south", "up_west"];
const DOWN_NAMES: [&str; 4] = ["down_north", "down_east", "down_south", "down_west"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LookFacing {
    /// Native down, up, north, south, west, east.
    face: u8,
    /// North, east, south, west, including the horizontal roll of a vertical face.
    horizontal: usize,
}

impl LookFacing {
    pub fn face(self) -> u8 {
        self.face
    }
    pub fn horizontal(self) -> usize {
        self.horizontal
    }
    pub fn oriented_name(self) -> &'static str {
        match self.face {
            0 => DOWN_NAMES[self.horizontal],
            1 => UP_NAMES[self.horizontal],
            _ => HORIZONTAL_NAMES[self.horizontal],
        }
    }
}

impl LookRule {
    pub fn project(self, yaw: f32, pitch: f32) -> Option<LookFacing> {
        if !yaw.is_finite() || !pitch.is_finite() {
            return None;
        }
        let horizontal = ((f64::from(yaw) / 90.0 + 0.5).floor() as i64).rem_euclid(4) as usize;
        let side = [2, 5, 3, 4][horizontal];
        let (face, horizontal) = match self {
            Self::HorizontalOpposite => (side, horizontal),
            Self::Oriented { up, .. } if pitch > up => (1, (horizontal + 2) % 4),
            Self::Oriented { down, .. } if pitch < down => (0, horizontal),
            Self::Oriented { .. } => (side, horizontal),
            Self::NearestOpposite => {
                // Direction.orderedByNearest uses the 26.3 65,536-entry Mth table.
                // Reconstruct the four entries needed for a placement, not a table per mod.
                let sample = |rad: f32, quarter: f64| {
                    let index = ((f64::from(rad) * (65536.0 / std::f64::consts::TAU) + quarter)
                        as i64
                        & 65535) as f64;
                    (index * (std::f64::consts::TAU / 65536.0)).sin() as f32
                };
                let (yaw, pitch) = ((-yaw).to_radians(), pitch.to_radians());
                let (x, y, z) = (sample(yaw, 0.0), sample(pitch, 0.0), sample(yaw, 16384.0));
                let pitch_cos = sample(pitch, 16384.0);
                let (h, side) = if x.abs() > z.abs() {
                    (x.abs(), if x > 0.0 { 4 } else { 5 })
                } else {
                    (z.abs(), if z > 0.0 { 2 } else { 3 })
                };
                let face = if y.abs() > h * pitch_cos {
                    if y < 0.0 { 0 } else { 1 }
                } else {
                    side
                };
                (face, horizontal)
            }
        };
        Some(LookFacing { face, horizontal })
    }
}

#[derive(Clone, Copy)]
pub struct BlockPlacement(&'static abi::BlockPlacementV1);

/// Whether an extruded UP support face covers vanilla SupportType.RIGID's two-sixteenths
/// outer rim. A center post does not count, and the center itself may be empty.
/// Pass the output of `World::support_face_shape(pos, 1)`, not raw collision or outline shapes.
pub fn covers_rigid_top_rim(face: &[super::CollisionBox]) -> bool {
    [
        [0.0, 0.125, 0.0, 1.0],
        [0.875, 1.0, 0.0, 1.0],
        [0.125, 0.875, 0.0, 0.125],
        [0.125, 0.875, 0.875, 1.0],
    ]
    .into_iter()
    .all(|region| covers_region(face, region))
}

/// Break the rectangle into strips at the actual voxel boundaries. A strip
/// is supported only when its Z intervals join across the entire required rim.
fn covers_region(face: &[super::CollisionBox], [xmin, xmax, zmin, zmax]: [f64; 4]) -> bool {
    let mut edges = vec![xmin, xmax];
    for bounds in face {
        if bounds.max[2] > zmin && bounds.min[2] < zmax {
            edges.extend([
                bounds.min[0].clamp(xmin, xmax),
                bounds.max[0].clamp(xmin, xmax),
            ]);
        }
    }
    edges.sort_unstable_by(f64::total_cmp);
    edges.dedup();
    edges.windows(2).all(|strip| {
        let mut reached = zmin;
        while reached < zmax {
            let next = face
                .iter()
                .filter(|bounds| {
                    bounds.min[0] <= strip[0]
                        && bounds.max[0] >= strip[1]
                        && bounds.min[2] <= reached
                })
                .fold(reached, |next, bounds| next.max(bounds.max[2]));
            if next <= reached {
                return false;
            }
            reached = next;
        }
        true
    })
}

pub struct Context<'a> {
    pub world: World<'a>,
    pub hit: abi::PlacementContext,
}

#[cfg(test)]
mod look_tests {
    use super::LookRule::{HorizontalOpposite, NearestOpposite, Oriented};
    #[test]
    fn same_steep_look_has_three_release_meanings() {
        assert_eq!(
            HorizontalOpposite
                .project(-90., 80.)
                .unwrap()
                .oriented_name(),
            "west"
        );
        assert_eq!(NearestOpposite.project(-90., 80.).unwrap().face(), 1);
        let rule = Oriented {
            down: -65.,
            up: 65.,
        };
        for (pitch, name) in [
            (-65.01, "down_west"),
            (-65., "west"),
            (65., "west"),
            (65.01, "up_east"),
        ] {
            assert_eq!(rule.project(-90., pitch).unwrap().oriented_name(), name);
        }
        assert!(NearestOpposite.project(f32::NAN, 0.).is_none());
    }

    #[test]
    fn nearest_ties_and_horizontal_quadrants_follow_the_native_release() {
        for (yaw, pitch, face) in [
            (0., 0., 2),
            (-90., 0., 4),
            (90., 0., 5),
            (180., 0., 3),
            (-90., 45., 4),
            (-90., 45.1, 1),
            (0., -89., 0),
        ] {
            assert_eq!(NearestOpposite.project(yaw, pitch).unwrap().face(), face);
        }
        assert_eq!(
            HorizontalOpposite.project(45., 0.).unwrap().oriented_name(),
            "east"
        );
    }
}

pub type Select = fn(Context<'_>) -> Option<u32>;
pub type CanReplace = fn(Context<'_>) -> bool;
static SELECT: OnceLock<Select> = OnceLock::new();
static REPLACE: OnceLock<CanReplace> = OnceLock::new();

pub fn require() -> Result<BlockPlacement, InterfaceUnavailable> {
    super::require()?;
    // SAFETY: this is the version-one placement table.
    unsafe { require_interface(abi::BLOCK_PLACEMENT, 1) }.map(BlockPlacement)
}

fn context<'a>(hit: &'a abi::PlacementContext) -> Option<Context<'a>> {
    Some(Context {
        world: World {
            raw: hit.world,
            api: *WORLD_TABLE.get()?,
            scope: PhantomData,
        },
        hit: *hit,
    })
}

unsafe extern "C" fn select(hit: *const abi::PlacementContext) -> u32 {
    guard("native placement", abi::UNLOADED_STATE, || {
        // SAFETY: the context and world live for this synchronous callback.
        let Some(hit) = (unsafe { hit.as_ref() }).and_then(context) else {
            return abi::UNLOADED_STATE;
        };
        SELECT
            .get()
            .and_then(|callback| callback(hit))
            .unwrap_or(abi::UNLOADED_STATE)
    })
}

unsafe extern "C" fn can_replace(hit: *const abi::PlacementContext) -> bool {
    guard("native replacement", false, || {
        // SAFETY: the context and world live for this synchronous callback.
        let Some(hit) = (unsafe { hit.as_ref() }).and_then(context) else {
            return false;
        };
        REPLACE.get().is_some_and(|callback| callback(hit))
    })
}

impl BlockPlacement {
    /// Callbacks must only read world state; the engine owns placement, collision and consumption.
    /// One callback pair per mod, dispatching by default_state as needed.
    pub fn set(
        self,
        reg: &mut Registry<'_>,
        block: &str,
        choose: Select,
        replace: CanReplace,
        schedule_water_updates: bool,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*SELECT.get_or_init(|| choose), choose)
            || !std::ptr::fn_addr_eq(*REPLACE.get_or_init(|| replace), replace)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and identifier are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.set)(
                reg.reg,
                s(block),
                select,
                can_replace,
                schedule_water_updates,
            )
        })
    }

    pub fn set_face_support(
        self,
        reg: &mut Registry<'_>,
        state: &str,
        mask: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and selector are borrowed for the call.
        RegistrationError::from_code(unsafe { (self.0.set_face_support)(reg.reg, s(state), mask) })
    }

    pub fn set_water_fill(
        self,
        reg: &mut Registry<'_>,
        state: &str,
        allowed: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and selector are borrowed for the call.
        RegistrationError::from_code(unsafe { (self.0.set_water_fill)(reg.reg, s(state), allowed) })
    }
}

#[derive(Clone, Copy)]
pub struct DoubleHeightPlacement(&'static abi::BlockPlacementV2);

pub struct UpperPlacement<'a> {
    pub world: World<'a>,
    pub lower: abi::Pos,
    pub lower_state: u32,
    /// The preimage at lower.y + 1. UNLOADED_STATE means unavailable.
    pub upper_before: u32,
}

pub type SelectUpper = fn(UpperPlacement<'_>) -> Option<u32>;
static SELECT_UPPER: OnceLock<SelectUpper> = OnceLock::new();

pub fn require_double_height() -> Result<DoubleHeightPlacement, InterfaceUnavailable> {
    super::require()?;
    // SAFETY: the full append-only table is required before use.
    unsafe { require_interface(abi::BLOCK_PLACEMENT, 1) }.map(DoubleHeightPlacement)
}

impl DoubleHeightPlacement {
    /// After registering the block's lower placement selector, select an upper state.
    /// The native player placement path checks both cells and spends the placing stack once.
    /// The selector is read-only and must reject unsupported or unavailable cells.
    pub fn set(
        self,
        reg: &mut Registry<'_>,
        block: &str,
        choose: SelectUpper,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*SELECT_UPPER.get_or_init(|| choose), choose) {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and identifier are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.set_double_height)(reg.reg, s(block), select_upper)
        })
    }
}

unsafe extern "C" fn select_upper(
    raw: abi::WorldRef,
    lower: abi::Pos,
    lower_state: u32,
    upper_before: u32,
) -> u32 {
    guard("native upper placement", abi::UNLOADED_STATE, || {
        let (Some(world), Some(select)) = (World::borrowed(raw), SELECT_UPPER.get()) else {
            return abi::UNLOADED_STATE;
        };
        select(UpperPlacement {
            world,
            lower,
            lower_state,
            upper_before,
        })
        .unwrap_or(abi::UNLOADED_STATE)
    })
}

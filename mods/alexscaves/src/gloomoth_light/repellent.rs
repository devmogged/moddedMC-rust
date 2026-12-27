//! Released Gloomoth Moth Ball strength and actual native away-path selection.
use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::Entity,
    mob_ai::{self, Goal, MobAiExtension, StatefulGoal, goal_control},
    world_points,
};

use crate::{CONTENT, underzealot::GLOOMOTH};

const SEARCH_RADIUS: u32 = 20;
const LIGHT_RADIUS: u32 = 10;
const RETREAT_DISTANCE_SQUARED: f64 = 32.;
const WAYPOINT_DISTANCE_SQUARED: f64 = 4.;

pub(super) fn supported() -> bool {
    world_points::require().is_ok_and(|points| points.require_loaded_block_matching().is_ok())
        && mob_ai::require().is_ok_and(|ai| {
            ai.require_extension(MobAiExtension::RandomGroundAway)
                .is_ok()
        })
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<Flee>(
            reg,
            &Goal {
                kind: GLOOMOTH,
                key: 0x676c_6f6f_6d66_6c65,
                priority: 1,
                controls: goal_control::MOVE,
            },
        )
}

struct States {
    ids: Vec<u32>,
    strengths: Vec<u8>,
}

fn states() -> Option<&'static States> {
    static STATES: OnceLock<States> = OnceLock::new();
    let content = CONTENT.get().copied()?;
    let result = STATES.get_or_init(|| {
        let mut ids = Vec::with_capacity(10);
        let mut strengths = Vec::with_capacity(10);
        for strength in 1..=5 {
            for wet in [false, true] {
                if let Some(state) = content.state(&format!(
                    "alexscaves:moth_ball[balls={strength},waterlogged={wet}]"
                )) {
                    ids.push(state);
                    strengths.push(strength);
                }
            }
        }
        States { ids, strengths }
    });
    (result.ids.len() == 10).then_some(result)
}

fn feet(at: [f64; 3]) -> Pos {
    let [x, y, z] = at.map(|axis| axis.floor() as i32);
    Pos { x, y, z }
}

fn cell_distance(a: Pos, b: Pos) -> i64 {
    let [x, y, z] = [
        i64::from(a.x) - i64::from(b.x),
        i64::from(a.y) - i64::from(b.y),
        i64::from(a.z) - i64::from(b.z),
    ];
    x * x + y * y + z * z
}

fn reaches_moth(ball: Pos, moth: Pos, strength: u8, radius: u32) -> bool {
    let distance = (cell_distance(ball, moth) as f64).sqrt() as i32;
    (distance as f32) < f32::from(strength) / 5. * radius as f32
}

/// The search sphere is centered either on the moth or on the potential
/// light, but the released strength test measures from the moth in both.
fn nearest(world: World<'_>, center: Pos, moth: Pos, radius: u32) -> Option<Option<Pos>> {
    let states = states()?;
    let candidates = world_points::require().ok()?.match_loaded_blocks(
        world,
        center,
        radius,
        &states.ids,
        1024,
    )?;
    Some(
        candidates
            .into_iter()
            .filter(|hit| {
                states
                    .ids
                    .iter()
                    .position(|id| *id == hit.state)
                    .is_some_and(|i| reaches_moth(hit.pos, moth, states.strengths[i], radius))
            })
            .min_by_key(|hit| {
                (
                    cell_distance(hit.pos, center),
                    hit.pos.x,
                    hit.pos.y,
                    hit.pos.z,
                )
            })
            .map(|hit| hit.pos),
    )
}

pub(super) fn permits_light(world: World<'_>, moth: [f64; 3], light: Pos) -> bool {
    !supported() || nearest(world, light, feet(moth), LIGHT_RADIUS) == Some(None)
}

#[derive(Default)]
struct Flee {
    ball: Option<Pos>,
    waypoint: Option<[f64; 3]>,
}

impl StatefulGoal for Flee {
    fn can_start(&mut self, world: World<'_>, moth: Entity<'_>) -> bool {
        let (Some(now), Some(view)) = (world.game_time(), moth.view()) else {
            return false;
        };
        if moth.vehicle().is_some() {
            return false;
        }
        // Released canUse draws the entity's random even on the tenth tick.
        let Some(draw) = moth.combat_random_int(20) else {
            return false;
        };
        if draw != 0 && now % 10 != 0 {
            return false;
        }
        let at = feet(view.position);
        self.ball = nearest(world, at, at, SEARCH_RADIUS).flatten();
        self.ball.is_some()
    }

    fn should_continue(&mut self, _: World<'_>, moth: Entity<'_>) -> bool {
        self.ball.zip(moth.view()).is_some_and(|(ball, view)| {
            moth.vehicle().is_none()
                && super::distance_sq(ball.center(), view.position) < RETREAT_DISTANCE_SQUARED
        })
    }

    fn start(&mut self, _: World<'_>, moth: Entity<'_>) {
        super::set_flying(moth, true);
    }

    fn tick(&mut self, _: World<'_>, moth: Entity<'_>) {
        let (Some(ball), Some(view), Ok(ai)) = (self.ball, moth.view(), mob_ai::require()) else {
            return;
        };
        if self
            .waypoint
            .is_none_or(|p| super::distance_sq(p, view.position) < WAYPOINT_DISTANCE_SQUARED)
        {
            // A failed refresh leaves the previous retreat position; the released
            // sampling branch never calls moveTo in the same goal tick.
            if let Some(target) =
                (0..15).find_map(|_| ai.random_ground_away(moth, 32, 15, ball.center()))
            {
                self.waypoint = Some(target);
            }
        } else if let Some(target) = self.waypoint {
            ai.walk_to(moth, target, 1.);
        }
    }

    fn stop(&mut self, _: World<'_>, moth: Entity<'_>) {
        self.ball = None;
        self.waypoint = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(moth);
        }
    }
}

#[test]
fn ball_strength_uses_strict_original_floored_distance() {
    let at = |x| Pos { x, y: 0, z: 0 };
    assert!(reaches_moth(at(3), at(0), 1, 20));
    assert!(!reaches_moth(at(4), at(0), 1, 20));
    assert!(!reaches_moth(at(5), at(0), 1, 20));
    assert!(reaches_moth(at(5), at(0), 5, 20));
    assert!(!reaches_moth(at(5), at(0), 2, 10));
    assert!(reaches_moth(at(5), at(0), 3, 10));
}

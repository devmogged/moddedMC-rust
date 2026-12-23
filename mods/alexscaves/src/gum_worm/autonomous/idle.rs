//! Released GumWormDigRandomlyGoal and GumWormLeapRandomlyGoal.
use moddedmc_api::{
    Pos,
    abi::{ENTITY_IN_WATER, EntityView, heightmap},
    content::World,
    entities::Entity,
    tags,
};

use super::{delta, move_toward, safe_dig, squared, underground};
use crate::gum_worm::is_air;

const FAVORED: &str = "alexscaves:gum_worm_favored_digging";
const ATTEMPTS: u8 = 20;

pub(super) enum Idle {
    Travel {
        at: [f64; 3],
        breach: bool,
    },
    Breach {
        remaining: u8,
        duration: u8,
        height: f32,
        forward: f32,
        yaw: f32,
    },
}

fn offset(head: Entity<'_>, radius: i32) -> Option<i32> {
    Some(head.combat_random_int(radius * 2)? - radius)
}

fn read_cell(world: World<'_>, mut at: Pos, min: i32, surface: bool) -> Option<(Pos, Pos)> {
    let mut touched = at;
    if !surface {
        while at.y > min && is_air(world, at)? {
            touched = at;
            at = at.offset(0, -1, 0);
        }
    }
    if surface {
        let top = world.surface_height(at.x, at.z, heightmap::WORLD_SURFACE)?;
        while at.y < top && !is_air(world, at)? {
            touched = at;
            at = at.offset(0, 1, 0);
        }
    }
    Some((at, touched))
}

fn choose(
    world: World<'_>,
    head: Entity<'_>,
    origin: [f64; 3],
    radius: i32,
    surface: bool,
    favored: bool,
) -> Option<[f64; 3]> {
    let origin = Pos::from_coords(origin);
    let min = world.min_y()?;
    let tags = tags::require().ok()?;
    for _ in 0..ATTEMPTS {
        let cell = origin.offset(
            offset(head, radius)?,
            offset(head, radius)?,
            offset(head, radius)?,
        );
        if cell.y < min || world.block_state(cell).is_none() {
            return None;
        }
        let (mut at, sampled) = read_cell(world, cell, min, surface)?;
        if surface {
            if !is_air(world, at)? {
                continue;
            }
        } else {
            at.y = at.y.max(min + 1);
            if !safe_dig(world, at.offset(0, 1, 0)) {
                continue;
            }
        }
        if favored {
            let material = crate::worldgen::block_id(world.block_state(sampled)?)?;
            if !tags.contains("block", FAVORED, &material) {
                continue;
            }
        }
        let pos = at.offset(0, 1, 0);
        return Some([f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)]);
    }
    None
}

impl Idle {
    pub(super) fn pick(
        world: World<'_>,
        head: Entity<'_>,
        view: EntityView,
        target: Option<[f64; 3]>,
    ) -> Option<Self> {
        if target.is_none() && underground(world, view) {
            // The release's nextInt(1) predicate always admits an attempt.
            let _ = head.combat_random_int(1)?;
            let from = Pos::from_coords(view.position);
            let min = world.min_y()?;
            for _ in 0..ATTEMPTS {
                let cell = from.offset(offset(head, 16)?, offset(head, 16)?, offset(head, 16)?);
                if cell.y < min || world.block_state(cell).is_none() {
                    break;
                }
                let (buried, _) = read_cell(world, cell, min, false)?;
                let (air, _) = read_cell(world, buried, min, true)?;
                if is_air(world, air)? {
                    let pos = air.offset(0, 1, 0);
                    let at = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
                    return Some(Self::Travel { at, breach: true });
                }
            }
        }
        if head.flags() & ENTITY_IN_WATER != 0 {
            return None;
        }
        let surface = head.combat_random_int(2)? == 0;
        let origin = target.unwrap_or(view.position);
        let at = choose(world, head, origin, 32, surface, true).or_else(|| {
            (!surface)
                .then(|| choose(world, head, origin, 32, false, false))
                .flatten()
        })?;
        Some(Self::Travel { at, breach: false })
    }

    pub(super) fn motion(
        &mut self,
        world: World<'_>,
        head: Entity<'_>,
        view: EntityView,
    ) -> Option<[f64; 3]> {
        match self {
            Self::Travel { at, breach } => {
                let distance = squared(delta(view.position, *at));
                if *breach && distance < 18. {
                    let duration = 15 + u8::try_from(head.combat_random_int(10)?).ok()?;
                    *self = Self::Breach {
                        duration,
                        remaining: duration,
                        height: 0.4 + head.combat_random_float()? * 0.25,
                        forward: 0.3 + head.combat_random_float()? * 0.2,
                        yaw: view.yaw,
                    };
                    let [x, y, z] = view.motion;
                    Some([x, y + f64::from(0.4_f32), z])
                } else if !*breach && distance < 1. {
                    None
                } else {
                    let speed = if *breach { f64::from(1.3_f32) } else { 1. };
                    Some(move_toward(world, view, *at, speed))
                }
            }
            Self::Breach {
                remaining,
                duration,
                height,
                forward,
                yaw,
            } => {
                if *remaining == 0 && underground(world, view) {
                    return None;
                }
                let ratio = f32::from(*remaining) / f32::from(*duration);
                *remaining = remaining.saturating_sub(1);
                let [x, y, z] = view.motion;
                let (sin, cos) = f64::from(*yaw).to_radians().sin_cos();
                let vertical = (f64::from(ratio) * std::f64::consts::PI).sin() * f64::from(*height)
                    + if ratio < 0.5 {
                        f64::from(-0.45_f32)
                    } else {
                        0.
                    };
                Some([
                    x - sin * f64::from(*forward),
                    y + vertical,
                    z + cos * f64::from(*forward),
                ])
            }
        }
    }

    pub(super) fn leaping(&self) -> bool {
        matches!(self, Self::Breach { .. })
    }
}

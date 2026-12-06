//! Bone Serpent swimming, liquid recovery and jumping attacks.
use super::{random, worm_parts};
use moddedmc_api::{
    Pos,
    content::World,
    effects,
    entities::{self, Entity, EntityChange},
    mob_ai::{self, native_goal_kind as native},
    mobs,
};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    #[serde(flatten)]
    chain: worm_parts::Chain,
    jump: u16,
    attack: u8,
    destination: Option<[f64; 3]>,
    melee: bool,
    board_check: u16,
    boast_board: Option<[u8; 16]>,
}

fn pos(at: [f64; 3]) -> Pos {
    Pos {
        x: at[0].floor() as i32,
        y: at[1].floor() as i32,
        z: at[2].floor() as i32,
    }
}
fn liquid(world: World<'_>, p: Pos) -> bool {
    world.fluid_id(p).is_some_and(|id| {
        matches!(
            id.as_str(),
            "minecraft:water"
                | "minecraft:flowing_water"
                | "minecraft:lava"
                | "minecraft:flowing_lava"
        )
    })
}
fn air(world: World<'_>, p: Pos) -> bool {
    super::pack5::block_at(world, p).is_some_and(|id| {
        matches!(
            id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    })
}
fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}
fn offset(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    }
}
fn roll(n: u64) -> i32 {
    random(n) as i32 - (n / 2) as i32
}
fn unit() -> f64 {
    random(1 << 24) as f64 / (1 << 24) as f64
}
fn melee_impulse(dx: f64, dz: f64, roll: f64) -> [f64; 3] {
    [
        dx * dx.abs().min(1.) * 0.09,
        1. + roll * 0.8,
        dz * dz.abs().min(1.) * 0.09,
    ]
}
fn jump_direction(yaw: f32) -> (i32, i32) {
    match (yaw / 90.).round() as i32 % 4 {
        1 | -3 => (-1, 0),
        2 | -2 => (0, -1),
        3 | -1 => (1, 0),
        _ => (0, 1),
    }
}
fn jump_clear(world: World<'_>, p: Pos, dx: i32, dz: i32) -> bool {
    [0, 1, 4, 5, 6, 7].into_iter().all(|d| {
        let q = offset(p, dx * d, 0, dz * d);
        liquid(world, q)
            && world.block_solid(q) == Some(false)
            && air(world, offset(q, 0, 1, 0))
            && air(world, offset(q, 0, 2, 0))
    })
}
fn find_liquid(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    let mut found = None;
    for _ in 0..15 {
        let mut q = offset(p, roll(16), 3, roll(16));
        while q.y > 1 && air(world, q) {
            q.y -= 1;
        }
        if liquid(world, q) {
            found = Some(center(q));
        }
    }
    found
}
fn swim_destination(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    let lava = world.fluid_id(p).is_some_and(|id| id.contains("lava"));
    if random(10) < if lava { 7 } else { 3 } {
        let mut q = p;
        for _ in 0..64 {
            if !liquid(world, offset(q, 0, 1, 0)) {
                if air(world, offset(q, 0, 1, 0)) && air(world, offset(q, 0, 2, 0)) {
                    return Some(center(q));
                }
                break;
            }
            q.y += 1;
        }
    }
    for i in 0..11 {
        let (xz, y) = if i == 0 { (64, 32) } else { (20, 14) };
        let q = offset(p, roll(xz), roll(y), roll(xz));
        if liquid(world, q) {
            return Some(center(q));
        }
    }
    None
}

fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn find_boast_board(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> Option<[u8; 16]> {
    let es = entities::require().ok()?;
    let m = mobs::require().ok()?;
    let actors = moddedmc_api::native_entity::require().ok()?;
    let body = mob.body()?;
    let reach = [100., 15., 100.];
    let min = std::array::from_fn(|i| body.min[i] - reach[i]);
    let max = std::array::from_fn(|i| body.max[i] + reach[i]);
    es.entities_matching(world, min, max, mob.id(), 0)
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |board| {
                if !super::straddleboard::serpentfriend_board(actors, board)
                    || m.passengers(board).is_empty()
                {
                    return None;
                }
                Some((distance_sq(board.view()?.position, at), m.uuid(board)?))
            })
            .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, uuid)| uuid)
}

fn native_goals(neutral: bool) -> impl Iterator<Item = (u32, u8, f64, &'static str)> {
    [
        (native::REVENGE, 1, 1., ""),
        (native::ACTIVE_TARGET, 2, 1., "minecraft:player"),
        (native::ACTIVE_TARGET, 3, 1., "minecraft:villager"),
        (native::ACTIVE_TARGET, 3, 1., "minecraft:wandering_trader"),
        (native::ACTIVE_TARGET, 4, 1., "minecraft:wither_skeleton"),
        (native::ACTIVE_TARGET, 5, 1., "alexsmobs:soul_vulture"),
        (native::LOOK_AROUND, 5, 1., ""),
        (native::LOOK_AT_ENTITY, 6, 6., "minecraft:player"),
    ]
    .into_iter()
    .filter(move |&(kind, priority, _, _)| {
        !neutral || kind != native::ACTIVE_TARGET || priority > 3
    })
}

fn swimming(mob: Entity<'_>) -> bool {
    mob.water_contact()
        .is_some_and(|(water, _, lava)| water || lava)
}

fn motion_after_swim(motion: [f64; 3], pursuing: bool) -> [f64; 3] {
    let mut motion = motion.map(|component| component * 0.9);
    if !pursuing {
        motion[1] -= 0.005;
    }
    motion
}

pub(super) fn travel(mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(lifecycle), Some(view)) =
        (mob_ai::require(), mobs::require_lifecycle(), mob.view())
    else {
        return false;
    };
    if !swimming(mob) || lifecycle.no_ai(mob) != Some(false) {
        return false;
    }
    let mut motion = view.motion;
    motion[1] += 0.005;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
    mob.move_by(motion);
    if let Some(view) = mob.view() {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: motion_after_swim(view.motion, ai.target(mob).is_some()),
            ..Default::default()
        });
    }
    true
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 {
        return;
    }
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in native_goals(super::config::neutral_bone_serpents())
        {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s: State = m
        .state(mob)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    s.chain.ensure(world, mob, worm_parts::BONE);
    s.jump = s.jump.saturating_sub(1);
    s.attack = s.attack.saturating_sub(1);
    let p = pos(v.position);
    let wet = swimming(mob);
    let target = ai.target(mob).and_then(|id| {
        es.with_entity(world, id, |e| {
            (e.flags() & entities::ENTITY_ALIVE != 0)
                .then(|| e.view())
                .flatten()
                .map(|t| (id, t.position))
        })
        .flatten()
    });
    if s.board_check == 0 {
        s.board_check = 100 + random(150) as u16;
        s.boast_board = find_boast_board(world, mob, v.position);
    } else {
        s.board_check -= 1;
    }
    let board = s.boast_board.and_then(|uuid| {
        let id = m.by_uuid(world, &uuid)?;
        let at = es.with_entity(world, id, |board| board.view())??.position;
        let distance = distance_sq(at, v.position);
        (distance <= 200. * 200.).then_some((at, distance))
    });
    if board.is_none() {
        s.boast_board = None;
    }

    let mut impulse = None;
    if s.jump == 0 && wet {
        if let Some((_, at)) = target {
            let dx = at[0] - v.position[0];
            let dz = at[2] - v.position[2];
            if !v.on_ground && dx * dx + dz * dz < 150. {
                ai.look_at(mob, at);
                impulse = Some(melee_impulse(dx, dz, unit()));
                s.jump = 64 + random(32) as u16;
                s.melee = true;
            } else {
                s.destination = Some(at);
            }
        } else if board.is_some_and(|(_, distance)| distance < 15. * 15.) {
            let yaw = f64::from(v.yaw).to_radians();
            let pitch = f64::from(v.pitch).to_radians();
            impulse = Some([
                -yaw.sin() * pitch.cos() * 0.6,
                0.7 + unit() * 0.8,
                -pitch.sin() * 0.6,
            ]);
            s.jump = 100 + random(300) as u16;
            s.melee = false;
        } else if random(10) == 0 {
            let (dx, dz) = jump_direction(v.yaw);
            if jump_clear(world, p, dx, dz) {
                impulse = Some([f64::from(dx) * 0.6, 0.7 + unit() * 0.8, f64::from(dz) * 0.6]);
                s.jump = 32 + random(32) as u16;
                s.melee = false;
            }
        }
    }
    if let Some(delta) = impulse {
        ai.stop(mob);
        s.destination = None;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION | entities::SET_ON_GROUND,
            motion: std::array::from_fn(|i| v.motion[i] + delta[i]),
            on_ground: false,
            ..Default::default()
        });
        if let Ok(fx) = effects::require() {
            fx.play_sound(
                world,
                v.position,
                "minecraft:entity.dolphin.jump",
                5,
                1.,
                1.,
            );
        }
    } else if s.jump > 0 && !v.on_ground {
        if s.melee
            && s.attack == 0
            && let Some((id, at)) = target
        {
            let d: f64 = at
                .into_iter()
                .zip(v.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum();
            if d < 9. {
                ai.attack(
                    world,
                    mob,
                    id,
                    mob.attribute_value("minecraft:attack_damage").unwrap_or(5.) as f32,
                );
                s.attack = 20;
            }
        }
        let pitch = if v.motion[1].powi(2) < 0.1 {
            v.pitch * 0.8
        } else {
            -v.motion[1]
                .atan2(v.motion[0].hypot(v.motion[2]))
                .to_degrees() as f32
        };
        mob.set_pitch(pitch);
    } else if wet {
        s.melee = false;
        if let Some((_, at)) = target {
            s.destination = Some(at);
        } else if let Some((at, distance)) = board {
            s.destination = (distance > 25.).then_some(at);
        } else if s.destination.is_none_or(|at| {
            at.into_iter()
                .zip(v.position)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                < 1.
        }) && random(8) == 0
        {
            s.destination = swim_destination(world, p);
        }
        let mut motion = v.motion;
        if let Some(at) = s.destination {
            let delta: [f64; 3] = std::array::from_fn(|i| at[i] - v.position[i]);
            let len = delta.iter().map(|x| x * x).sum::<f64>().sqrt();
            if len > 0.1 {
                for i in 0..3 {
                    motion[i] += delta[i] / len * 0.05;
                }
            }
        }
        let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION
                | entities::SET_YAW
                | entities::SET_BODY_YAW
                | entities::SET_ON_GROUND,
            motion,
            yaw,
            body_yaw: yaw,
            on_ground: false,
            ..Default::default()
        });
    } else if s.jump == 0 || v.on_ground {
        s.melee = false;
        if let Some((at, distance)) = board {
            if distance > 25. {
                ai.walk_to(mob, at, 1.5);
            } else {
                ai.stop(mob);
            }
        } else if let Some(at) = find_liquid(world, p) {
            ai.walk_to(mob, at, 0.5);
        }
    }
    if let Ok(data) = serde_json::to_vec(&s) {
        m.set_state(mob, &data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neutral_serpents_keep_revenge_and_nether_prey() {
        let targets = |neutral| {
            native_goals(neutral)
                .filter(|&(kind, _, _, _)| kind == native::ACTIVE_TARGET)
                .map(|(_, _, _, target)| target)
                .collect::<Vec<_>>()
        };
        assert_eq!(targets(false).len(), 5);
        assert_eq!(
            targets(true),
            ["minecraft:wither_skeleton", "alexsmobs:soul_vulture"]
        );
        assert!(native_goals(true).any(|(kind, _, _, _)| kind == native::REVENGE));
    }
    #[test]
    fn leap_uses_java_horizontal_clamp_and_vertical_range() {
        let impulse = melee_impulse(0.5, -4., 0.5);
        for (actual, expected) in impulse.into_iter().zip([0.0225, 1.4, -0.36]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        assert_eq!(jump_direction(90.), (-1, 0));
        assert_eq!(jump_direction(-90.), (1, 0));
    }

    #[test]
    fn water_and_lava_apply_linear_drag_with_sinking_only_without_prey() {
        assert_eq!(motion_after_swim([1., 0., -1.], true), [0.9, 0., -0.9]);
        assert_eq!(motion_after_swim([1., 0., -1.], false), [0.9, -0.005, -0.9]);
    }
}

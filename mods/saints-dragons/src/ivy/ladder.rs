//! IvyCompanionController.LadderClimbGoal: find a continuous ladder and a safe exit.
use super::{companion_movement_allowed, owner_id};
use crate::{CONTENT, ENTITIES, MOB_AI, MOBS, flight};
use moddedmc_api::{
    Pos,
    content::{UNLOADED_STATE, World},
    entities::{ENTITY_ALIVE, Entity, EntityChange, EntityView, SET_HEAD_YAW, SET_MOTION, SET_YAW},
    mob_ai::goal_phase,
    tick_count,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const DIRECTIONS: [[i32; 2]; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];

#[derive(Clone, Copy)]
struct Plan {
    start: Pos,
    end: Pos,
    exit: Pos,
    standable: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Approach,
    Climb,
    Exit,
    Done,
}

#[derive(Default)]
struct State {
    plan: Option<Plan>,
    phase: Phase,
    exit_ticks: u8,
    retry: u64,
}

static STATES: LazyLock<Mutex<HashMap<i32, State>>> = LazyLock::new(Mutex::default);

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}
fn relative(pos: Pos, [x, z]: [i32; 2]) -> Pos {
    Pos {
        x: pos.x + x,
        z: pos.z + z,
        ..pos
    }
}
fn distance(pos: Pos, target: [f64; 3]) -> f64 {
    let mut at = center(pos);
    at[1] += 0.5;
    flight::length_squared(flight::offset(at, target))
}

fn ladder_direction(selector: &str) -> Option<[i32; 2]> {
    if !selector.starts_with("minecraft:ladder[") {
        return None;
    }
    selector
        .split(['[', ',', ']'])
        .find_map(|property| match property.strip_prefix("facing=")? {
            "north" => Some([0, 1]),
            "south" => Some([0, -1]),
            "west" => Some([1, 0]),
            "east" => Some([-1, 0]),
            _ => None,
        })
}

fn ladder(world: World<'_>, pos: Pos) -> Option<[i32; 2]> {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || state[0] == UNLOADED_STATE {
        return None;
    }
    ladder_direction(&CONTENT.get()?.describe_state(state[0])?)
}

fn near_ladder(world: World<'_>, pos: Pos) -> bool {
    ladder(world, pos).is_some()
        || DIRECTIONS
            .into_iter()
            .any(|direction| ladder(world, relative(pos, direction)).is_some())
}

fn empty(world: World<'_>, pos: Pos) -> bool {
    world
        .collision_shape(pos)
        .is_some_and(|shape| shape.is_empty())
}
fn standable(world: World<'_>, pos: Pos) -> bool {
    world.face_sturdy(
        Pos {
            y: pos.y - 1,
            ..pos
        },
        1,
    ) && empty(world, pos)
        && empty(
            world,
            Pos {
                y: pos.y + 1,
                ..pos
            },
        )
}

fn exit_for(world: World<'_>, end: Pos, preferred: [i32; 2], owner: [f64; 3]) -> (Pos, bool) {
    let front = relative(end, preferred);
    if standable(world, front) {
        return (front, true);
    }
    DIRECTIONS
        .into_iter()
        .map(|dir| relative(end, dir))
        .filter(|&pos| standable(world, pos))
        .min_by(|&a, &b| distance(a, owner).total_cmp(&distance(b, owner)))
        .map_or((front, false), |pos| (pos, true))
}

fn plan_score(plan: Plan, owner: [f64; 3]) -> f64 {
    (f64::from(plan.exit.y) - owner[1]).abs() * 8.0
        + distance(plan.exit, owner)
        + distance(plan.start, owner) * 0.02
        + if plan.standable { 0.0 } else { 24.0 }
}

fn find_plan(world: World<'_>, ivy: EntityView, owner: EntityView) -> Option<Plan> {
    let from = flight::cell(ivy.position);
    let to = flight::cell(owner.position);
    // Bound a single search to nearby loaded terrain rather than allocating across a remote owner.
    if (from.x - to.x).abs() > 64 || (from.z - to.z).abs() > 64 || (from.y - to.y).abs() > 128 {
        return None;
    }
    let min_y = world.min_y().unwrap_or(-64);
    let up = owner.position[1] > ivy.position[1];
    let target_min = (owner.position[1] - 1.35).ceil() as i32;
    let target_max = (owner.position[1] + 1.35).floor() as i32;
    let starts = ((ivy.position[1] - 1.25).ceil() as i32).max(min_y)
        ..=(ivy.position[1] + 1.25).floor() as i32;
    let mut best: Option<(f64, Plan)> = None;
    let content = CONTENT.get()?;
    // Read each row in one call; only inspect actual ladder states in the narrow start band.
    for x in from.x.min(to.x) - 12..=from.x.max(to.x) + 12 {
        let positions: Vec<_> = (from.z.min(to.z) - 12..=from.z.max(to.z) + 12)
            .flat_map(|z| starts.clone().map(move |y| Pos { x, y, z }))
            .collect();
        let mut states = vec![UNLOADED_STATE; positions.len()];
        if !world.read(&positions, &mut states) {
            continue;
        }
        for (start, state) in positions.into_iter().zip(states) {
            if state == UNLOADED_STATE
                || content
                    .describe_state(state)
                    .as_deref()
                    .and_then(ladder_direction)
                    .is_none()
            {
                continue;
            }
            let delta = f64::from(start.y) - ivy.position[1];
            if delta.abs() > 0.25
                && (delta <= 0.0
                    || !standable(
                        world,
                        Pos {
                            y: start.y - 1,
                            ..start
                        },
                    ))
            {
                continue;
            }
            let step = if up { 1 } else { -1 };
            let limit = if up {
                target_max
            } else {
                target_min.max(min_y)
            };
            let mut y = start.y + step;
            while if up { y <= limit } else { y >= limit } {
                let end = Pos { y, ..start };
                let Some(preferred) = ladder(world, end) else {
                    break;
                };
                if (y - start.y).abs() >= 2 && (target_min..=target_max).contains(&y) {
                    let (exit, standable) = exit_for(world, end, preferred, owner.position);
                    let plan = Plan {
                        start,
                        end,
                        exit,
                        standable,
                    };
                    let score = plan_score(plan, owner.position);
                    if best.is_none_or(|(old, _)| score < old) {
                        best = Some((score, plan));
                    }
                }
                y += step;
            }
        }
    }
    best.map(|(_, plan)| plan)
}

fn owner_view(world: World<'_>, ivy: Entity<'_>) -> Option<EntityView> {
    ENTITIES
        .get()?
        .with_entity(world, owner_id(world, ivy)?, |entity| {
            if entity.flags() & ENTITY_ALIVE == 0 {
                None
            } else {
                entity.view()
            }
        })
        .flatten()
}

fn set_motion(ivy: Entity<'_>, motion: [f64; 3]) {
    ivy.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

pub(super) fn forget(id: i32) {
    STATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

pub(super) fn clip(id: i32, motion: [f64; 3]) -> Option<&'static str> {
    (STATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)?
        .phase
        == Phase::Climb)
        .then_some(if motion[1].abs() > 0.02 {
            "climbing"
        } else {
            "climb_idle"
        })
}

pub(super) fn goal(phase: u32, world: World<'_>, ivy: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(view)) = (MOB_AI.get(), MOBS.get(), ivy.view()) else {
        return false;
    };
    let now = tick_count();
    let owner = owner_view(world, ivy);
    let mut state = STATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&ivy.id())
        .unwrap_or_default();
    if phase == goal_phase::STOP {
        if state.plan.is_some() {
            mobs.set_no_gravity(ivy, false);
            ivy.reset_fall_distance();
            ai.stop(ivy);
            let chained = state.phase == Phase::Done
                && owner.is_some_and(|owner| (owner.position[1] - view.position[1]).abs() >= 1.75);
            state = State {
                retry: now + if chained { 0 } else { 40 },
                ..Default::default()
            };
        }
    } else if companion_movement_allowed(ivy, "follow")
        && let Some(owner) = owner
    {
        match phase {
            goal_phase::CAN_START => {
                state.plan = None;
                state.phase = Phase::Approach;
                let required = if near_ladder(world, flight::cell(owner.position)) {
                    1.75
                } else {
                    3.0
                };
                if now >= state.retry && (owner.position[1] - view.position[1]).abs() >= required {
                    state.plan = find_plan(world, view, owner);
                    if state.plan.is_none() {
                        state.retry = now + 20;
                    }
                }
            }
            goal_phase::START => {
                state.phase = Phase::Approach;
                state.exit_ticks = 0;
            }
            goal_phase::TICK => {
                if let Some(plan) = state.plan {
                    tick_plan(world, ivy, view, owner, plan, &mut state);
                }
            }
            _ => {}
        }
    }
    let eligible = matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        && state.plan.is_some()
        && state.phase != Phase::Done
        && owner.is_some()
        && companion_movement_allowed(ivy, "follow");
    STATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(ivy.id(), state);
    eligible
}

fn tick_plan(
    world: World<'_>,
    ivy: Entity<'_>,
    view: EntityView,
    owner: EntityView,
    mut plan: Plan,
    state: &mut State,
) {
    let (Some(ai), Some(mobs)) = (MOB_AI.get(), MOBS.get()) else {
        return;
    };
    ai.look_at(ivy, owner.position);
    match state.phase {
        Phase::Approach => {
            if ladder(world, plan.start).is_none() {
                state.phase = Phase::Done;
                return;
            }
            mobs.set_no_gravity(ivy, false);
            let at = center(plan.start);
            ai.walk_to(ivy, at, 1.15);
            let delta = flight::offset(at, view.position);
            let cell = flight::cell(view.position);
            let adjacent = cell.y == plan.start.y
                && (cell.x - plan.start.x).abs() <= 1
                && (cell.z - plan.start.z).abs() <= 1
                && near_ladder(world, cell);
            if delta[1].abs() <= 1.25
                && ((delta[0].abs() <= 0.55 && delta[2].abs() <= 0.55) || adjacent)
            {
                ai.stop(ivy);
                ivy.set_position(at);
                set_motion(ivy, [0.0; 3]);
                ivy.reset_fall_distance();
                state.phase = Phase::Climb;
            }
        }
        Phase::Climb => {
            let mut cell = Pos {
                y: flight::cell(view.position).y,
                ..plan.start
            };
            if ladder(world, cell).is_none() {
                if let Some(updated) = find_plan(world, view, owner) {
                    plan = updated;
                    state.plan = Some(plan);
                }
                cell = Pos {
                    y: flight::cell(view.position).y,
                    ..plan.start
                };
                if ladder(world, cell).is_none() {
                    state.phase = Phase::Done;
                    return;
                }
            }
            let at = center(cell);
            ivy.set_position([at[0], view.position[1], at[2]]);
            mobs.set_no_gravity(ivy, true);
            ivy.reset_fall_distance();
            if let Some([x, z]) = ladder(world, cell) {
                let yaw = (f64::from(z).atan2(f64::from(x)).to_degrees() - 90.0) as f32;
                ivy.change(&EntityChange {
                    mask: SET_YAW | SET_HEAD_YAW,
                    yaw,
                    head_yaw: yaw,
                    ..Default::default()
                });
            }
            let dy = f64::from(plan.end.y) - view.position[1];
            if dy.abs() <= 0.18 {
                if !standable(world, plan.exit) {
                    let emergency = (-1..=1)
                        .flat_map(|y| {
                            DIRECTIONS.into_iter().map(move |dir| {
                                relative(
                                    Pos {
                                        y: plan.end.y + y,
                                        ..plan.end
                                    },
                                    dir,
                                )
                            })
                        })
                        .filter(|&pos| standable(world, pos))
                        .min_by(|&a, &b| {
                            (distance(a, owner.position)
                                + (f64::from(a.y) - owner.position[1]).abs() * 4.0)
                                .total_cmp(
                                    &(distance(b, owner.position)
                                        + (f64::from(b.y) - owner.position[1]).abs() * 4.0),
                                )
                        });
                    if let Some(exit) = emergency {
                        plan.exit = exit;
                        plan.standable = true;
                        state.plan = Some(plan);
                    } else {
                        set_motion(ivy, [0.0; 3]);
                        return;
                    }
                }
                ivy.set_position([at[0], f64::from(plan.end.y), at[2]]);
                set_motion(ivy, [0.0; 3]);
                mobs.set_no_gravity(ivy, false);
                state.phase = Phase::Exit;
                state.exit_ticks = 18;
            } else {
                set_motion(ivy, [0.0, 0.18_f64.copysign(dy), 0.0]);
            }
        }
        Phase::Exit => {
            if !standable(world, plan.exit) {
                state.phase = Phase::Done;
                return;
            }
            ivy.reset_fall_distance();
            let exit = center(plan.exit);
            let delta = flight::offset(exit, view.position);
            let horizontal = delta[0].hypot(delta[2]);
            if horizontal > 0.3 && state.exit_ticks > 0 {
                set_motion(
                    ivy,
                    [
                        delta[0] / horizontal * 0.18,
                        (delta[1] * 0.25).clamp(-0.12, 0.18),
                        delta[2] / horizontal * 0.18,
                    ],
                );
                state.exit_ticks -= 1;
            } else {
                ai.stop(ivy);
                ivy.set_position(exit);
                set_motion(ivy, [0.0, view.motion[1].min(0.0), 0.0]);
                state.phase = Phase::Done;
            }
        }
        Phase::Done => {}
    }
}

#[test]
fn ladder_faces_the_supporting_block() {
    assert_eq!(
        ladder_direction("minecraft:ladder[facing=north,waterlogged=false]"),
        Some([0, 1])
    );
    assert_eq!(
        ladder_direction("minecraft:ladder[facing=east,waterlogged=true]"),
        Some([-1, 0])
    );
    assert_eq!(ladder_direction("minecraft:vine[north=true]"), None);
}

//! Volitans aerial combat: pursuit, approach, attack and breath recovery.
use super::{
    Attack, Medium, Runtime, Target, aim, breath_available, clear_line, learning, now,
    poison_allowed, run_action, saved, start,
};
use crate::{
    combat::air as f,
    flight::{add, offset},
};
use moddedmc_api::{
    content::World,
    entities::{Entity, EntityView},
    tick_count,
};

const SPEED: f64 = 0.38;
const BREATH_RANGE: f64 = 37.8;

fn takeoff_destination(
    position: f::Point,
    target: f::Point,
    mut fit: impl FnMut(f::Point) -> Option<f::Point>,
) -> Option<f::Point> {
    let direction = f::horizontal(offset(target, position), [0.0; 3]);
    let above = add(position, [0.0, 8.0, 0.0]);
    fit(add(above, f::scale(direction, 14.0))).or_else(|| fit(above))
}

#[test]
fn volitans_takeoff_prefers_forward_clearance_and_falls_back_to_vertical() {
    let origin = [1.0, 2.0, 3.0];
    let target = [1.0, 30.0, 30.0];
    assert_eq!(
        takeoff_destination(origin, target, Some),
        Some([1.0, 10.0, 17.0])
    );
    assert_eq!(
        takeoff_destination(origin, target, |p| (p[2] == 3.0).then_some(p)),
        Some([1.0, 10.0, 3.0]),
    );
    assert_eq!(takeoff_destination(origin, target, |_| None), None);
}

#[derive(Default)]
pub(super) struct Course {
    target: Option<i32>,
    last_seen: Option<f::Point>,
    align_since: Option<u64>,
    retry_breath: u64,
    next_breath: u64,
    egress: Option<(u64, f::Point)>,
    side: f64,
    tactic: f::TacticalFlight,
}

impl Course {
    pub(super) fn active(&self) -> bool {
        self.target.is_some() || self.is_landing()
    }

    pub(super) fn is_landing(&self) -> bool {
        self.tactic.is_landing()
    }

    pub(super) fn land(
        &self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        target: f::Point,
        speed: f64,
    ) {
        self.tactic.land(world, mob, view, target, speed);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn plan(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        id: i32,
        v: EntityView,
        center: f::Point,
        prey: bool,
        locked: bool,
    ) -> f::Tactic {
        let s = saved(mob);
        let time = now(world);
        let ranged = time >= s.major
            && time >= s.ready[Attack::Breath as usize]
            && breath_available(&s, time, poison_allowed(world, mob, id)) >= 0.25;
        self.tactic.plan(
            world,
            mob,
            view,
            id,
            v,
            clear_line(world, aim(mob, view), center),
            locked,
            ranged,
            prey,
            false,
            f::FlightProfile::VOLITANS,
        )
    }

    pub(super) fn reset(&mut self, mob: Entity<'_>) {
        if self.target.is_some() {
            f::stop(mob);
            let tactic = std::mem::take(&mut self.tactic);
            *self = Self {
                tactic,
                ..Self::default()
            };
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        rt: &mut Runtime,
        view: EntityView,
        target: Option<Target>,
        gap: f64,
        expectation: learning::Expectation,
    ) {
        let tick = tick_count();
        let Some((id, (v, _, center, prey))) = target else {
            if let Some(mut a) = rt.action.take() {
                if run_action(world, mob, rt, &mut a, view, None, gap, Medium::Air) {
                    rt.action = Some(a);
                } else if a.kind == Attack::Breath {
                    learning::defer(mob, a.learning_outcome, 30);
                }
            }
            self.reset(mob);
            return;
        };
        if self.target != Some(id) {
            let tactic = std::mem::take(&mut self.tactic);
            *self = Self {
                tactic,
                target: Some(id),
                side: if crate::ai::random(2) == 0 { -1.0 } else { 1.0 },
                ..Self::default()
            };
        }
        let visible = clear_line(world, aim(mob, view), center);
        let anchor = f::movement_view(world, id, v);
        if visible {
            self.last_seen = Some(anchor.position);
        }
        if view.on_ground {
            // VolitansAirCombatBehaviour tries the forward lane before the vertical one.
            let destination = mob.body().and_then(|body| {
                takeoff_destination(view.position, anchor.position, |candidate| {
                    f::fit(world, mob, view, candidate).filter(|&fitted| {
                        fitted[1] >= view.position[1] + 3.0
                            && crate::flight::corridor_clear(
                                world,
                                body,
                                view.position,
                                view.position,
                                fitted,
                            )
                    })
                })
            });
            let Some(destination) = destination else {
                f::hold(mob);
                return;
            };
            f::steer_flight(
                world,
                mob,
                view,
                destination,
                Some(center),
                f::flight_speed(mob, "volitans", SPEED),
                30.0,
                true,
                false,
                3.0,
                f::AirPurpose::Track,
            );
            return;
        }
        let mut feet = self.last_seen.unwrap_or(view.position);
        let surface = visible && super::water::anchor(world, id).is_some_and(|a| a.wet);
        if surface {
            feet[1] = f::surface_height(world, feet).unwrap_or(view.position[1] - 10.0);
        }
        let radial = f::horizontal(offset(view.position, feet), f::forward(view.body_yaw));
        let distance = f::length(offset(view.position, feet));
        let ground = !self.tactic.target_air() || surface;
        let velocity = if visible { anchor.motion } else { [0.0; 3] };
        let mut predicted = f::predict(feet, velocity, 3.0, 6.0);
        if ground {
            predicted[1] += 8.0;
        }
        let lane = if surface {
            f::surface_lane(world, mob, view, feet, 24.0, 10.0, self.side).unwrap_or(view.position)
        } else {
            add(
                add(
                    predicted,
                    f::scale(radial, 18.0 + expectation.spacing() * 0.5),
                ),
                f::scale(f::side(radial), self.side * 4.0),
            )
        };
        let steer = |dest, speed, leg: AirLeg| {
            let (brake, diving, tolerance, purpose) = leg.request();
            f::steer_flight(
                world,
                mob,
                view,
                dest,
                Some(if visible { center } else { feet }),
                speed * f::flight_speed(mob, "volitans", SPEED) / SPEED,
                30.0,
                brake,
                diving,
                tolerance,
                purpose,
            );
        };
        if let Some(mut a) = rt.action.take() {
            let kind = a.kind;
            if run_action(world, mob, rt, &mut a, view, target, gap, Medium::Air) {
                rt.action = Some(a);
                if kind == Attack::Breath {
                    steer(
                        lane,
                        (0.42 + f::length(velocity)).clamp(0.42, 1.25),
                        AirLeg::BreathPass,
                    );
                } else if kind.melee() {
                    steer(f::melee(view, feet), 1.2 * SPEED, AirLeg::Chase);
                } else {
                    let mut dest = f::predict(feet, velocity, 5.0, 12.0);
                    dest[1] += 2.0;
                    steer(
                        dest,
                        (if kind == Attack::Orb { 0.75 } else { 0.85 }) * 0.85 * SPEED,
                        AirLeg::Chase,
                    );
                }
            } else if kind == Attack::Breath {
                learning::defer(mob, a.learning_outcome, 30);
                let dest = add(
                    add(view.position, f::scale(f::forward(view.body_yaw), 18.0)),
                    f::scale(f::side(radial), self.side * 6.0),
                );
                self.egress = Some((tick + 24, dest));
                self.align_since = None;
                steer(dest, 0.85 * SPEED, AirLeg::BreathPass);
            }
            return;
        }
        if let Some((until, dest)) = self.egress {
            if tick < until {
                steer(dest, 0.85 * SPEED, AirLeg::BreathPass);
                return;
            }
            self.egress = None;
            self.side = -self.side;
        }
        let s = saved(mob);
        let time = now(world);
        let ready = |a: Attack| time >= s.cadence && time >= s.ready[a as usize];
        let major = time >= s.major;
        let facing = f::dot(
            f::forward(view.body_yaw),
            f::horizontal(offset(center, view.position), f::forward(view.body_yaw)),
        );
        if visible && gap <= 6.0 {
            let roll = crate::ai::random(100);
            let attack = if prey {
                ready(Attack::Bite).then_some(Attack::Bite)
            } else if roll < 40 && ready(Attack::Bite) {
                Some(Attack::Bite)
            } else if roll < 72 && ready(Attack::Claw) {
                Some(Attack::Claw)
            } else {
                ready(Attack::Gore).then_some(Attack::Gore)
            };
            if let Some(a) = attack {
                start(world, mob, rt, a, id, Medium::Air, view);
            }
            self.align_since = None;
            steer(f::melee(view, feet), 1.2 * SPEED, AirLeg::Chase);
            return;
        }
        if visible
            && !prey
            && major
            && ready(Attack::Breath)
            && breath_available(&s, time, poison_allowed(world, mob, id)) >= 0.25
            && tick >= self.retry_breath
            && distance <= BREATH_RANGE + 8.0
        {
            let since = *self.align_since.get_or_insert(tick);
            if gap >= 7.0
                && f::length(offset(center, aim(mob, view))) <= BREATH_RANGE
                && facing >= 0.90
                && tick >= self.next_breath
            {
                start(world, mob, rt, Attack::Breath, id, Medium::Air, view);
                self.next_breath = tick + 8;
                self.align_since = None;
                steer(lane, 0.85 * SPEED, AirLeg::BreathPass);
                return;
            }
            if tick.saturating_sub(since) < 40 {
                let closing = self.tactic.target_air()
                    && velocity[0] * velocity[0] + velocity[2] * velocity[2] > 0.04
                    && f::length(offset(lane, view.position)) > 12.0;
                steer(
                    lane,
                    0.85 * SPEED,
                    if closing {
                        AirLeg::BreathPass
                    } else {
                        AirLeg::BreathAlign
                    },
                );
                return;
            }
            self.retry_breath = tick + 40;
        }
        self.align_since = None;
        if visible && !prey && major {
            let attack = if distance > 12.0 && distance <= 32.0 && ready(Attack::Orb) {
                Some(Attack::Orb)
            } else if distance <= 12.0 && ready(Attack::Roar) {
                Some(Attack::Roar)
            } else {
                None
            };
            if let Some(a) = attack {
                start(world, mob, rt, a, id, Medium::Air, view);
            }
        }
        if surface {
            steer(lane, 0.7, AirLeg::Surface);
            return;
        }
        let dive = f::dive(view, feet);
        let mut dest = f::predict(feet, velocity, 4.0, 12.0);
        dest[1] += if dive {
            0.0
        } else if ground {
            8.0
        } else {
            2.0
        };
        steer(
            dest,
            if dive { 3.5 * SPEED } else { 2.3 * SPEED },
            if dive { AirLeg::Dive } else { AirLeg::Chase },
        );
    }
}

#[derive(Clone, Copy)]
enum AirLeg {
    Chase,
    Dive,
    BreathAlign,
    BreathPass,
    Surface,
}

impl AirLeg {
    // VolitansAirCombatBehaviour.java:283-295; AirCombatMovementBehaviour.java:216-251;
    // DragonSurfaceAttackFlight.java:137-142.
    fn request(self) -> (bool, bool, f64, f::AirPurpose) {
        match self {
            Self::Chase => (false, false, 0.0, f::AirPurpose::Track),
            Self::Dive => (false, true, 0.0, f::AirPurpose::Dive),
            Self::BreathAlign => (true, false, 3.0, f::AirPurpose::Maneuver),
            Self::BreathPass => (false, false, 3.0, f::AirPurpose::Maneuver),
            Self::Surface => (false, false, 1.5, f::AirPurpose::Maneuver),
        }
    }
}

#[cfg(test)]
mod arrival_tests {
    use super::*;

    #[test]
    fn breath_requests_keep_three_block_arrival_in_both_modes() {
        assert_eq!(
            AirLeg::BreathAlign.request(),
            (true, false, 3.0, f::AirPurpose::Maneuver)
        );
        assert_eq!(
            AirLeg::BreathPass.request(),
            (false, false, 3.0, f::AirPurpose::Maneuver)
        );
        assert_eq!(
            AirLeg::Chase.request(),
            (false, false, 0.0, f::AirPurpose::Track)
        );
        assert_eq!(
            AirLeg::Dive.request(),
            (false, true, 0.0, f::AirPurpose::Dive)
        );
        assert_eq!(
            AirLeg::Surface.request(),
            (false, false, 1.5, f::AirPurpose::Maneuver)
        );
    }
}

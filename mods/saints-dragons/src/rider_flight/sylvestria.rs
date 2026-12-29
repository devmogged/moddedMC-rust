//! Sylvestria 1.0.0c mounted locomotion and controller selection.
use super::*;
use crate::visuals::AnimationLayers;
use moddedmc_api::{
    content::World,
    entities::{Entity, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW},
    mobs::{PLAYER_INPUT_JUMP, PLAYER_INPUT_SPRINT},
    tick_count,
};

pub(crate) const KIND: &str = "saintsdragons:sylvestria";

fn profile(speed: f64) -> Settings {
    Settings {
        base: speed,
        sprint: speed * 1.5,
        acceleration: 0.35,
        dive_multiplier: 2.75,
        dive_acceleration: 0.30,
        strafe: 0.4,
        drag: 0.45,
        ascend: 0.45,
        descend: 0.85,
        limit: 1.2,
    }
}

fn gait(strafe: f64, forward: f64, sprint: bool) -> &'static str {
    if strafe.abs() + forward.abs() <= 0.05 {
        "idle"
    } else if sprint {
        "run"
    } else {
        "walk"
    }
}

fn controls(raw: [f64; 3], air: bool, yaw: f32, target: f32) -> (f64, f64, f32) {
    let (side, forward, blend) = if air {
        (0.3, 0.8, 0.30)
    } else {
        (0.4, 0.7, 0.25)
    };
    let reverse = if raw[2] < 0.0 { 0.5 } else { 1.0 };
    let delta = (target - yaw + 180.0).rem_euclid(360.0) - 180.0;
    (
        raw[0] * side,
        raw[2] * forward * reverse,
        yaw + delta * blend,
    )
}

fn launch(s: &mut Session, now: u64, floor: f64) {
    s.airborne = true;
    s.takeoff_until = now + 23;
    s.takeoff_lift = floor;
    s.landing_blend_until = 0;
    s.water_flight = WaterFlight::default();
}

fn advance(
    s: &mut Session,
    now: u64,
    mut current: [f64; 3],
    mut i: Input,
    fall: f32,
    water: bool,
    roll_enabled: bool,
) -> Option<[f64; 3]> {
    s.tick = now;
    let pressed = i.up && !s.ascend_down;
    s.ascend_down = i.up;
    s.diving = false;
    if s.airborne && i.grounded && !i.wet && now >= s.takeoff_until {
        s.airborne = false;
        s.last_landing = Some(now);
        s.landing_lock_until = now + 21 + 2;
        s.landing_blend_until = 0;
        s.throttle = Throttle::default();
        s.roll = Roll::default();
        s.raevyx_pitch = RiderPitch::default();
    }
    if now < s.landing_lock_until {
        s.syl_clip = Some("landed");
        return None;
    }

    if i.wet {
        s.landing_blend_until = 0;
        s.raevyx_pitch = RiderPitch::default();
        s.roll = Roll::default();
        if s.airborne && now >= s.takeoff_until {
            if !s.water_flight.ready(current) {
                let lift = i.up || (i.forward > 0.01 && rider_pitch(&i, i.key_pitch) < -10.0);
                let key = i.key_pitch;
                let p = profile(i.flight_speed?);
                let candidate = velocity_with_pitch_mode(p, &mut s.throttle, current, i, None, key);
                let damped = s.water_flight.damp(candidate, s.throttle.speed, lift);
                s.throttle.speed = dot(damped, damped)
                    .sqrt()
                    .min(s.water_flight.budget.max(0.06));
                s.throttle.hold = 0;
                s.syl_clip = Some("fly_glide");
                return Some(damped);
            }
            s.airborne = false;
            s.throttle = Throttle::default();
            s.water_flight = WaterFlight::default();
        }
        if !s.airborne && i.up && !i.submerged && i.launch_clear {
            launch(s, now, 0.18);
        }
        if s.airborne {
            current[1] = current[1].max(s.takeoff_lift);
            s.syl_clip = Some("takeoff");
        } else {
            i.strafe = i.raw_strafe * 0.4;
            i.forward = i.raw_forward * 0.7 * if i.raw_forward < 0.0 { 0.5 } else { 1.0 };
            s.syl_clip = Some(if water {
                "swim"
            } else {
                gait(i.strafe, i.forward, i.sprint)
            });
        }
        return Some(rider_swim(current, &i, s.airborne));
    }

    if !s.airborne {
        if i.up && !i.grounded && (fall >= 1.0 || current[1] <= -0.08) {
            launch(s, now, 0.11);
            i.down = false;
        } else if pressed {
            // RideableFlyingDragon.canTakeoff() only excludes babies here.
            launch(s, now, 0.12);
            i.down = false;
        } else {
            s.syl_clip = Some(gait(i.strafe, i.forward, i.sprint));
            return None;
        }
    }
    let taking_off = now < s.takeoff_until;
    if taking_off {
        current[1] = current[1].max(s.takeoff_lift);
    }
    let wants_landing = !i.grounded
        && (-0.25..=8.0).contains(&i.terrain_altitude)
        && (i.down || (!i.key_pitch && i.pitch > 30.0));
    if wants_landing {
        s.landing_blend_until = now + 5;
    }
    let blend = now < s.landing_blend_until;
    s.raevyx_pitch.tick(&i, wants_landing);
    s.roll.tick(KIND, &i, true, false, blend, roll_enabled);
    s.diving = rider_diving(&i);
    s.syl_clip = Some(if taking_off {
        "takeoff"
    } else if blend {
        "landing"
    } else {
        "fly_glide"
    });
    let key = i.key_pitch;
    let p = profile(i.flight_speed?);
    let v = velocity_with_pitch_mode(
        p,
        &mut s.throttle,
        current,
        i,
        taking_off.then_some((0.03, 0.12)),
        key,
    );
    s.water_flight = WaterFlight {
        previous: v,
        previous_throttle: s.throttle.speed,
        ..WaterFlight::default()
    };
    Some(v)
}

fn simulation_age(s: &Session, world: usize, game: u64) -> Option<u64> {
    let (prior_world, prior_tick) = s.syl_world_tick?;
    (world == prior_world).then_some(())?;
    game.checked_sub(prior_tick)
}

fn resume(s: &mut Session, rider: i32, world: usize, game: u64, now: u64) {
    if let Some(elapsed) = simulation_age(s, world, game)
        && elapsed <= 1
        && s.rider == rider
        && now >= s.tick
    {
        // Preserve remaining ticks across a freeze. Shared readers expect host ticks.
        let paused = (now - s.tick).saturating_sub(elapsed);
        if paused != 0 {
            for until in [
                &mut s.takeoff_until,
                &mut s.landing_blend_until,
                &mut s.landing_lock_until,
            ] {
                if *until > s.tick {
                    *until = until.saturating_add(paused);
                }
            }
        }
    } else {
        *s = Session {
            rider,
            ..Default::default()
        };
    }
    s.tick = now;
    s.syl_world_tick = Some((world, game));
}

pub(super) fn travel(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(mobs), Some(entities), Some(view)) =
        (crate::MOBS.get(), crate::ENTITIES.get(), mob.view())
    else {
        return false;
    };
    let passengers = mobs.passengers(mob);
    let [rider_id] = passengers.as_slice() else {
        forget(mob.id());
        return false;
    };
    if crate::eggs::is_juvenile(mob)
        || crate::taming::visual_equipment(mob) & 1 == 0
        || !mobs.health(mob).is_some_and(|(hp, _)| hp > 0.0)
    {
        forget(mob.id());
        return false;
    }
    entities.with_entity(world, *rider_id, |rider| {
        if rider.vehicle() != Some(mob.id()) || !crate::taming::is_owner(mob, rider) {
            return false;
        }
        if crate::combat_sylvestria::ground_locked(mob) {
            crate::combat_sylvestria::hold(mob);
            rider.reset_fall_distance();
            mob.reset_fall_distance();
            return false;
        }
        let (Some(look), Some(body), Some(keys), Some((water, submerged, lava)),
             Some(speed)) = (
            rider.view(), rider.body(), mobs.player_input(rider), mob.water_contact(),
            mob.attribute_value("minecraft:flying_speed"),
        ) else { return false };
        if !speed.is_finite() || speed < 0.0 {
            return false;
        }
        let now = tick_count();
        let game = crate::visuals::display_tick(world);
        let world_id = world.id();
        let [ascend, down, accelerate] = crate::rider_actions::flight_movement(mob, rider);
        let up = ascend || keys & PLAYER_INPUT_JUMP != 0;
        let sprint = accelerate || keys & PLAYER_INPUT_SPRINT != 0;
        let key_pitch = crate::rider_actions::cinder_key_pitch(mob, rider);
        let wet = water || lava;
        let clear = wet && up && !submerged && mob.body().is_some_and(|b| {
            let lift = |mut v: [f64; 3]| { v[1] += 1.0; v };
            mob.collision_box_clear(lift(view.position), lift(b.min), lift(b.max)) == Some(true)
        });
        let altitude = if !view.on_ground && !wet && (down || look.pitch > 30.0) {
            crate::multipart::landing_altitude(world, mob, view)
        } else {
            f64::INFINITY
        };
        let fall = crate::EFFECTS.get().and_then(|e| e.fall_distance(mob)).unwrap_or(0.0);
        let roll_enabled = crate::config::gameplay("barrelRollEnabled");
        let (motion, yaw, locked, ground) = {
            let mut lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
            let all = lock.get_or_insert_with(HashMap::new);
            if now.is_multiple_of(100) {
                all.retain(|_, s| match s.syl_world_tick {
                    Some((id, tick)) => id != world_id || game.checked_sub(tick).is_some_and(|dt| dt <= 1),
                    None => now.saturating_sub(s.tick) <= 1,
                });
            }
            let s = all.entry(mob.id()).or_default();
            resume(s, rider.id(), world_id, game, now);
            let air = s.airborne || (up && !s.ascend_down && !wet)
                || (wet && up && !submerged && clear);
            let (strafe, forward, yaw) = controls(body.input, air, view.yaw, look.yaw);
            let input = Input {
                strafe, forward, yaw: f64::from(yaw), pitch: f64::from(look.pitch),
                sprint, up, down, grounded: view.on_ground, launch_clear: clear,
                near_terrain: altitude <= 8.0, terrain_altitude: altitude,
                raw_forward: body.input[2], raw_strafe: body.input[0],
                wet, submerged, key_pitch, flight_speed: Some(speed),
            };
            let motion = advance(s, now, view.motion, input, fall, water, roll_enabled);
            (motion, yaw, now < s.landing_lock_until, [strafe, 0.0, forward])
        };
        rider.reset_fall_distance();
        mob.reset_fall_distance();
        if locked {
            mob.change(&EntityChange {
                mask: SET_MOTION, motion: [0.0, view.motion[1], 0.0],
                ..Default::default()
            });
            return false;
        }
        mob.change(&EntityChange {
            mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
            yaw, body_yaw: yaw, head_yaw: yaw, ..Default::default()
        });
        if let Some(v) = motion {
            mob.move_by(v);
            mob.change(&EntityChange {
                mask: SET_MOTION, motion: v, ..Default::default()
            });
            return true;
        }
        mob.set_pitch(0.0);
        let (Ok(physics), Ok(lifecycle), Some(live)) = (
            moddedmc_api::mobs::require_physics(),
            moddedmc_api::mobs::require_lifecycle(),
            mob.attribute_value("minecraft:movement_speed"),
        ) else { return false };
        let Some(base) = lifecycle.attribute_base(mob, "minecraft:movement_speed")
        else { return false };
        let speed = if base <= 0.0 {
            0.0
        } else if sprint {
            crate::dragon_config::extra("sylvestria", "ground_run_speed", 0.35)
                .max(0.0) * live / base
        } else {
            live
        };
        if view.on_ground {
            let [x, y, z] = view.position;
            if let Some(f) = physics.block_slipperiness(world, crate::flight::cell([x, y - 0.5000001, z]))
                && f > 0.0
            {
                physics.move_relative(mob, ground, speed * 0.21600002 / f64::from(f).powi(3));
            }
        }
        // Native ground collision, gravity and friction still run.
        false
    }).unwrap_or(false)
}

fn layers(base: &'static str, trigger: Option<&'static str>, baby: bool) -> AnimationLayers {
    let mut out = AnimationLayers::default();
    let air = !baby && matches!(base, "takeoff" | "landing" | "fly_glide");
    if air {
        out.flight = Some(match trigger {
            Some(c @ ("clawing_air" | "feather_flare_air")) if base != "takeoff" => c,
            _ => base,
        });
    } else {
        out.movement = Some(match trigger {
            Some(c @ ("clawing" | "feather_flare" | "warning")) if !baby => c,
            _ if baby && matches!(base, "takeoff" | "landing" | "fly_glide" | "landed") => "idle",
            _ => base,
        });
    }
    out.interaction = trigger.filter(|c| *c == "eat" || (!baby && *c == "hurt"));
    out
}

pub(crate) fn display(
    world: World<'_>,
    mob: Entity<'_>,
    species: &str,
    incoming: &'static str,
) -> (&'static str, Option<AnimationLayers>) {
    let baby = species == "baby_sylvestria";
    let game = crate::visuals::display_tick(world);
    let world_id = world.id();
    let rider = crate::MOBS
        .get()
        .and_then(|m| m.passengers(mob).first().copied());
    let mounted = rider.and_then(|r| {
        let lock = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let s = lock.as_ref()?.get(&mob.id())?;
        (s.rider == r && simulation_age(s, world_id, game).is_some_and(|age| age <= 1))
            .then_some(s.syl_clip)
            .flatten()
    });
    let wet = mob.water_contact().is_some_and(|(water, _, _)| water);
    let base = if let Some(c) = mounted.filter(|_| !baby) {
        c
    } else if !baby && crate::flight::active(mob.id()) {
        if crate::flight::autonomous_takeoff(mob.id()) {
            "takeoff"
        } else if crate::flight::landing(mob.id()) == Some(true) {
            "landing"
        } else {
            "fly_glide"
        }
    } else if wet {
        "swim"
    } else {
        match incoming {
            "walk" | "run" | "idle" | "sit" | "down" | "up" | "sleep" | "fall_asleep"
            | "wake_up" => incoming,
            "prowl" if !baby && rider.is_none() && !crate::taming::is_tamed(mob) => "prowl",
            "dance" if baby => "dance",
            _ => "idle",
        }
    };
    let trigger = crate::baby::eating_clip(mob.id()).or(Some(incoming));
    let selected = layers(base, trigger, baby);
    let clip = selected
        .interaction
        .or(selected.flight)
        .or(selected.movement)
        .unwrap_or("idle");
    (clip, Some(selected))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> Input {
        Input {
            flight_speed: Some(0.75),
            terrain_altitude: f64::INFINITY,
            ..Default::default()
        }
    }

    #[test]
    fn released_axes_and_gaits() {
        assert_eq!(
            controls([1.0, 0.0, -1.0], false, 0.0, 80.0),
            (0.4, -0.35, 20.0)
        );
        assert_eq!(
            controls([1.0, 0.0, -1.0], true, 0.0, 80.0),
            (0.3, -0.4, 24.0)
        );
        assert_eq!(gait(0.0, 0.05, true), "idle");
        assert_eq!(gait(0.0, 0.7, false), "walk");
        assert_eq!(gait(0.0, 0.7, true), "run");
        assert_eq!(profile(0.75).sprint, 1.125);
    }

    #[test]
    fn launch_glide_and_touchdown() {
        let mut s = Session::default();
        let v = advance(
            &mut s,
            10,
            [0.0; 3],
            Input {
                grounded: true,
                up: true,
                ..input()
            },
            0.0,
            false,
            false,
        )
        .unwrap();
        assert!((v[1] - 0.12).abs() < 1e-9);
        assert_eq!(s.syl_clip, Some("takeoff"));
        advance(&mut s, 32, v, input(), 0.0, false, false);
        assert_eq!(s.syl_clip, Some("takeoff"));
        advance(&mut s, 33, v, input(), 0.0, false, false);
        assert_eq!(s.syl_clip, Some("fly_glide"));
        advance(
            &mut s,
            34,
            v,
            Input {
                down: true,
                terrain_altitude: 8.0,
                ..input()
            },
            0.0,
            false,
            false,
        );
        assert_eq!(s.syl_clip, Some("landing"));
        advance(
            &mut s,
            35,
            [0.0; 3],
            Input {
                grounded: true,
                ..input()
            },
            0.0,
            false,
            false,
        );
        assert_eq!(s.landing_lock_until, 58);
        assert_eq!(s.syl_clip, Some("landed"));
        assert!(!s.airborne);
    }

    #[test]
    fn frozen_host_ticks_do_not_end_a_glide_or_consume_landing_ticks() {
        let mut s = Session::default();
        resume(&mut s, 3, 10, 66, 99);
        s.airborne = true;
        s.syl_clip = Some("fly_glide");
        s.landing_blend_until = 101;
        resume(&mut s, 3, 10, 67, 230);
        assert!(s.airborne);
        assert_eq!(s.landing_blend_until, 231);
        let ground = || Input {
            grounded: true,
            ..input()
        };
        advance(&mut s, 230, [0.0; 3], ground(), 0.0, false, false);
        assert_eq!(s.syl_clip, Some("landed"));
        for delta in 1..=23 {
            let now = 500 + delta;
            resume(&mut s, 3, 10, 67 + delta, now);
            advance(&mut s, now, [0.0; 3], ground(), 0.0, false, false);
            assert_eq!(s.syl_clip == Some("landed"), delta < 23);
        }
    }

    #[test]
    fn discontinuous_rides_do_not_inherit_flight_or_landing_lock() {
        for (rider, world, game) in [(4, 10, 11), (3, 11, 11), (3, 10, 12), (3, 10, 9)] {
            let mut s = Session::default();
            resume(&mut s, 3, 10, 10, 100);
            s.airborne = true;
            s.landing_lock_until = 120;
            resume(&mut s, rider, world, game, 101);
            assert!(!s.airborne);
            assert_eq!(s.landing_lock_until, 0);
        }
    }

    #[test]
    fn wet_handoff_and_breach() {
        let mut s = Session {
            airborne: true,
            ..Default::default()
        };
        let wet = || Input {
            wet: true,
            submerged: true,
            ..input()
        };
        for t in 1..=55 {
            advance(&mut s, t, [0.0; 3], wet(), 0.0, true, false);
            assert!(s.airborne);
        }
        advance(&mut s, 56, [0.0; 3], wet(), 0.0, true, false);
        assert_eq!(s.syl_clip, Some("swim"));
        assert!(!s.airborne);
        advance(
            &mut s,
            57,
            [0.0; 3],
            Input {
                up: true,
                launch_clear: true,
                ..wet()
            },
            0.0,
            true,
            false,
        );
        assert!(!s.airborne);
        advance(
            &mut s,
            58,
            [0.0; 3],
            Input {
                wet: true,
                up: true,
                launch_clear: true,
                ..input()
            },
            0.0,
            true,
            false,
        );
        assert!(s.airborne);
        assert_eq!(s.takeoff_lift, 0.18);
    }

    #[test]
    fn action_uses_its_released_controller() {
        let a = layers("fly_glide", Some("clawing_air"), false);
        assert_eq!(a.flight, Some("clawing_air"));
        assert_eq!(a.movement, None);
        assert_eq!(a.air_action, None);
        let b = layers("walk", Some("feather_flare"), false);
        assert_eq!(b.movement, Some("feather_flare"));
        assert_eq!(b.flight, None);
        let c = layers("fly_glide", Some("hurt"), false);
        assert_eq!(c.flight, Some("fly_glide"));
        assert_eq!(c.interaction, Some("hurt"));
        assert_eq!(layers("fly_glide", None, true).flight, None);
    }
}

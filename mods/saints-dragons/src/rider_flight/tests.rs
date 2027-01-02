use super::*;

const IGNIVORUS: &str = "saintsdragons:ignivorus";
const RAEVYX: &str = "saintsdragons:raevyx";

fn ground() -> Input {
    Input {
        grounded: true,
        up: true,
        launch_clear: true,
        ..Default::default()
    }
}

#[test]
fn touchdown_locks_horizontal_controls_until_the_clip_and_transition_end() {
    // getLandedClip().recoveryTicks() + AnimationHelper.LANDED_TRANSITION_TICKS.
    for (kind, phase_two, ticks) in [
        (RAEVYX, false, 40),
        (crate::CINDERVANE, false, 36),
        (IGNIVORUS, false, 23),
        (IGNIVORUS, true, 22),
    ] {
        let mut s = Session::new(1, 0, true);
        for now in 0..2 {
            advance(
                &mut s,
                kind,
                now,
                [0.0; 3],
                Input::default(),
                None,
                phase_two,
            );
        }
        for now in 2..2 + ticks {
            let v = advance(
                &mut s,
                kind,
                now,
                [1.0, -0.08, 2.0],
                ground(),
                None,
                phase_two,
            );
            assert_eq!(v, Some([0.0, -0.08, 0.0]), "{kind} tick {now}");
            assert!(!s.airborne);
        }
        // DragonRideInputHandler resets ascend tracking while locked.
        let v = advance(&mut s, kind, 2 + ticks, [0.0; 3], ground(), None, phase_two).unwrap();
        assert!(s.airborne && v[1] > 0.0);
    }
}

#[test]
fn landing_request_is_distinct_from_ignivorus_roll_and_lingers_five_ticks() {
    for kind in [crate::CINDERVANE, IGNIVORUS, RAEVYX] {
        let mut s = Session::new(1, 0, true);
        let approach = |down, pitch, key_pitch, altitude| Input {
            down,
            pitch,
            key_pitch,
            terrain_altitude: altitude,
            near_terrain: altitude <= if kind == IGNIVORUS { 4.0 } else { 8.0 },
            ..Default::default()
        };
        for i in [
            approach(false, 30.0, false, 8.0),
            approach(false, 70.0, true, 6.0),
            approach(true, 0.0, true, 8.01),
        ] {
            advance(&mut s, kind, 0, [0.0; 3], i, None, false);
            assert_eq!(s.landing_blend_until, 0);
        }
        advance(
            &mut s,
            kind,
            1,
            [0.0; 3],
            approach(true, 0.0, true, 8.0),
            None,
            false,
        );
        assert_eq!(s.landing_blend_until, 6, "{kind}");
        assert!(!s.roll_landing);
        advance(
            &mut s,
            kind,
            2,
            [0.0; 3],
            approach(true, 0.0, true, 4.0),
            None,
            false,
        );
        assert_eq!(s.roll_landing, kind == IGNIVORUS);
        advance(
            &mut s,
            kind,
            3,
            [0.0; 3],
            approach(false, 0.0, false, 4.0),
            None,
            false,
        );
        assert_eq!(s.landing_blend_until, 7);
        assert_eq!(s.roll_landing, kind == IGNIVORUS);
        if kind == RAEVYX {
            assert!(s.raevyx_pitch.angle.abs() < 0.26);
        }
        advance(
            &mut s,
            kind,
            4,
            [0.0; 3],
            Input {
                wet: true,
                ..Default::default()
            },
            None,
            false,
        );
        assert_eq!(s.landing_blend_until, 0);
    }
}

#[test]
fn ignivorus_mount_preserves_flight_but_a_dry_fall_needs_ascend() {
    let idle = |s: &mut Session| {
        advance(
            s,
            IGNIVORUS,
            0,
            [0.0; 3],
            Input::default(),
            Some(0.0),
            false,
        )
    };
    let mut flying = Session::mounted(1, 0, true);
    assert!(idle(&mut flying).is_some());

    for mut s in [
        Session::mounted(1, 0, false),
        Session::from_contact(IGNIVORUS, 1, 0, false, false),
    ] {
        assert_eq!(idle(&mut s), None);
        assert!(!s.airborne);
        let input = Input {
            up: true,
            ..Default::default()
        };
        let fall = [0.0, -0.1, 0.0];
        let v = advance(&mut s, IGNIVORUS, 1, fall, input, Some(0.0), false).unwrap();
        assert!(s.airborne && v[1] > 0.0);
        assert_eq!(s.fall_recovery_until, 21);
    }
}

#[test]
fn ignivorus_takeoff_window_includes_tick_thirty() {
    let mut s = Session::from_contact(IGNIVORUS, 1, 0, true, false);
    let mut v = advance(&mut s, IGNIVORUS, 0, [0.0; 3], ground(), None, false).unwrap();
    for now in 1..=31 {
        let last = v[1];
        v = advance(
            &mut s,
            IGNIVORUS,
            now,
            v,
            Input {
                up: true,
                ..Default::default()
            },
            None,
            false,
        )
        .unwrap();
        let thrust = if now < 31 { 0.45 * 0.65 } else { 0.45 };
        assert!((v[1] - (last * 0.5 + thrust)).abs() < 1e-9, "tick {now}");
    }
}

#[test]
fn released_jump_preserves_the_takeoff_floor_after_moving() {
    let mut s = Session::from_contact(IGNIVORUS, 1, 0, true, false);
    let mut v = advance(&mut s, IGNIVORUS, 0, [0.0; 3], ground(), None, false).unwrap();
    let mut height = v[1];
    for now in 1..=32 {
        v = after_travel(&s, IGNIVORUS, now - 1, v);
        v = advance(&mut s, IGNIVORUS, now, v, Input::default(), None, false).unwrap();
        height += v[1];
        if (2..=31).contains(&now) {
            assert_eq!(v[1], 0.125);
        }
    }
    assert_eq!(v[1], 0.0625);
    assert!((height - 4.43875).abs() < 1e-9);
}

#[test]
fn raevyx_descends_then_damps_even_in_landing_blend() {
    let mut s = Session::from_contact(RAEVYX, 1, 0, false, false);
    let i = Input {
        down: true,
        terrain_altitude: 6.0,
        near_terrain: true,
        ..Default::default()
    };
    let v = advance(&mut s, RAEVYX, 0, [0.0; 3], i, None, false).unwrap();
    assert_eq!(s.landing_blend_until, 5);
    assert_eq!(v[1], -1.0);
    assert_eq!(after_travel(&s, RAEVYX, 0, v)[1], -0.6);
}

#[test]
fn launch_clears_opposing_descent_and_checks_clearance_only_for_breaches() {
    for kind in [RAEVYX, crate::CINDERVANE, IGNIVORUS] {
        let mut s = Session::from_contact(kind, 1, 0, true, false);
        let i = Input {
            forward: 1.0,
            down: true,
            pitch: 40.0,
            launch_clear: false,
            ..ground()
        };
        let v = advance(&mut s, kind, 0, [0.0; 3], i, None, false).unwrap();
        assert!(!s.diving && v[1] > 0.0);
        let mut s = Session::from_contact(kind, 1, 0, true, true);
        for (now, submerged, clear) in [(0, true, true), (1, false, false), (2, false, true)] {
            let i = Input {
                wet: true,
                submerged,
                launch_clear: clear,
                ..ground()
            };
            advance(&mut s, kind, now, [0.0; 3], i, None, false);
            assert_eq!(s.airborne, now == 2);
        }
        assert_eq!(after_travel(&s, kind, 2, [0.0; 3])[1], 0.45);
    }
}

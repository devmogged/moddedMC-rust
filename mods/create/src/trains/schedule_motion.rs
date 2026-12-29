//! Create 6.0.10 Navigation.tick: powered motion, curve braking and final approach.
use super::{carriage::Train, fuel};

/// A single forward schedule step. The caller still owns the exact physical
/// stop (including red signals, unavailable stations and buffer clearance).
pub(super) fn advance(
    train: &mut Train,
    speed: f64,
    stop: f64,
    turn: f64,
    braking: f64,
    backwards: bool,
) -> f64 {
    if stop <= 0.0 {
        return 0.0;
    }
    // Navigation.tick adds a quarter block to its *speed calculation*, not
    // to the legal travel distance. The caller still clips movement to stop.
    let distance = stop + 0.25;
    // The last short step clamps to the stop before going through the fuel
    // wrapper. A stationary train cannot creep just because its limits are zero.
    if distance - speed < 1.0 / 32.0 {
        return distance.max(1.0 / 32.0);
    }
    // Navigation burns fuel before choosing a target, also while slowing
    // down. The current paid item decides the powered limits for this tick.
    // The release scout used the acceleration of the train *before* the burn.
    // A last bamboo tick or a new bucket can change the cap and the next step,
    // but it cannot retroactively change the current braking horizon.
    let brake_acceleration = fuel::acceleration(train, false);
    let signed_speed = if backwards { -speed } else { speed };
    fuel::burn(train, backwards, signed_speed);
    let top = fuel::speed_limit(train, false);
    if let Some(next) = eased(distance, speed, top) {
        return next;
    }
    let top = top * train.throttle;
    let turning = fuel::speed_limit(train, true).min(top);
    let target = if distance <= braking {
        0.0
    } else if turn.is_finite() && turn <= turn_braking_distance(speed, turning, brake_acceleration)
    {
        turning
    } else {
        top
    };
    let step = fuel::acceleration(train, target > speed);
    speed + (target - speed).clamp(-step, step)
}

// Preserve the sign: a train below the turning limit still targets its straight
// speed on this tick. For a configured zero acceleration, infinity is a valid
// bound; matching speeds need no braking distance and must not yield NaN.
fn turn_braking_distance(speed: f64, turning: f64, acceleration: f64) -> f64 {
    let difference = speed.powi(2) - turning.powi(2);
    if difference == 0.0 {
        0.0
    } else {
        difference / (2.0 * acceleration)
    }
}

/// Approach the released distance-scaled top speed only from above. This
/// precedes throttle/turn limiting; a slow or stopped train must accelerate
/// normally rather than jumping up to an approach speed.
fn eased(distance: f64, speed: f64, top: f64) -> Option<f64> {
    let limit = top * distance / 10.0;
    (distance < 10.0 && speed > limit).then_some((speed + limit) * 0.5)
}

#[cfg(test)]
mod tests {
    use super::{eased, turn_braking_distance};

    #[test]
    fn curve_braking_preserves_underspeed_and_the_original_approach_acceleration() {
        assert_eq!(turn_braking_distance(0.5, 0.25, 0.03125), 3.0);
        assert_eq!(turn_braking_distance(0.25, 0.5, 0.03125), -3.0);
        assert_eq!(turn_braking_distance(0.25, 0.25, 0.0), 0.0);
        assert_eq!(turn_braking_distance(0.25, 0.5, 0.0), f64::NEG_INFINITY);
    }

    #[test]
    fn the_last_ten_blocks_ease_only_an_overspeed_approach() {
        assert_eq!(eased(10.0, 2.0, 1.0), None);
        assert_eq!(eased(5.0, 0.5, 1.0), None);
        assert_eq!(eased(5.0, 0.0, 1.0), None);
        assert_eq!(eased(5.0, 1.5, 1.0), Some(1.0));
        assert_eq!(eased(2.5, 1.0, 2.0), Some(0.75));
    }
}

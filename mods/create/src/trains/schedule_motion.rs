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
    fuel::burn(train, backwards);
    let top = fuel::speed_limit(train, false);
    if let Some(next) = eased(distance, speed, top) {
        return next;
    }
    let top = top * train.throttle;
    let turning = fuel::speed_limit(train, true).min(top);
    let target = if distance <= braking {
        0.0
    } else if turn
        <= fuel::braking_distance(train, (speed.powi(2) - turning.powi(2)).max(0.0).sqrt())
        || turn == 0.0
    {
        turning
    } else {
        top
    };
    let step = fuel::acceleration(train, target > speed);
    speed + (target - speed).clamp(-step, step)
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
    use super::eased;

    #[test]
    fn the_last_ten_blocks_ease_only_an_overspeed_approach() {
        assert_eq!(eased(10.0, 2.0, 1.0), None);
        assert_eq!(eased(5.0, 0.5, 1.0), None);
        assert_eq!(eased(5.0, 0.0, 1.0), None);
        assert_eq!(eased(5.0, 1.5, 1.0), Some(1.0));
        assert_eq!(eased(2.5, 1.0, 2.0), Some(0.75));
    }
}

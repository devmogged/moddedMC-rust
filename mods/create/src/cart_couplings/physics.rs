//! The released coupling solver uses a velocity correction first, then
//! collision-checked positional corrections alternating between both carts.
pub(super) type Vec3 = [f64; 3];

#[derive(Clone, Copy)]
pub(super) struct CartFrame {
    pub position: Vec3,
    pub motion: Vec3,
    pub axis: Option<Vec3>,
    pub speed: f64,
    pub movable: bool,
}

pub(super) fn minus(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn plus(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}

fn scale(a: Vec3, factor: f64) -> Vec3 {
    a.map(|n| n * factor)
}

fn clamp(a: Vec3, max: f64) -> Vec3 {
    let length = norm(a);
    if !length.is_finite() || max <= 0.0 {
        [0.0; 3]
    } else if length > max {
        scale(a, max / length)
    } else {
        a
    }
}

/// Intersect the local rail line with the sphere around the other cart.
/// Keep the nearest signed root so stretched and compressed links both
/// stay on the original side of a bend when there is a valid solution.
fn projected(away: Vec3, axis: Option<Vec3>, correction: f64) -> Vec3 {
    let Some(axis) = axis else {
        let length = norm(away);
        if length < 1.0e-4 {
            return [0.0; 3];
        }
        return scale(away, correction / length);
    };
    let along = dot(axis, away);
    if !along.is_finite() || along == 0.0 || correction == 0.0 {
        return [0.0; 3];
    }
    let radius = norm(away) - correction;
    let transverse = (dot(away, away) - along * along).max(0.0);
    let discriminant = radius * radius - transverse;
    if discriminant < 0.0 {
        scale(axis, along)
    } else {
        scale(axis, along - discriminant.sqrt().copysign(along))
    }
}

pub(super) fn soft(frames: [CartFrame; 2], length: f64) -> [Vec3; 2] {
    let delta = minus(frames[1].position, frames[0].position);
    let difference = f64::from((norm(delta) - length) as f32);
    if difference.abs() <= 1.0e-5 {
        return frames.map(|frame| frame.motion);
    }
    [0, 1].map(|index| {
        let me = frames[index];
        let other = frames[1 - index];
        let toward_other = minus(other.position, me.position);
        let adjusted = if me.movable {
            let weight = if other.movable { 0.5 } else { 1.0 };
            clamp(
                projected(toward_other, me.axis, difference * weight),
                me.speed,
            )
        } else {
            [0.0; 3]
        };
        clamp(plus(clamp(me.motion, 1.0), adjusted), me.speed)
    })
}

pub(super) fn hard(me: CartFrame, other: CartFrame, length: f64, first: bool) -> Vec3 {
    let delta = minus(other.position, me.position);
    let difference = f64::from((norm(delta) - length) as f32);
    if difference.abs() < 0.125 {
        return [0.0; 3];
    }
    let weight = if first && other.movable { 0.5 } else { 1.0 };
    clamp(
        projected(delta, me.axis, difference * weight),
        me.speed.min(f64::from(1.75_f32)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cart(x: f64, movable: bool) -> CartFrame {
        CartFrame {
            position: [x, 0.0, 0.0],
            motion: [0.0; 3],
            axis: Some([1.0, 0.0, 0.0]),
            speed: 0.4,
            movable,
        }
    }

    #[test]
    fn an_active_end_follows_a_powered_end_without_strafe_or_overstepping() {
        let a = cart(0.0, true);
        let b = cart(2.5, false);
        assert_eq!(soft([a, b], 2.0), [[0.4, 0.0, 0.0], [0.0; 3]]);
        assert_eq!(hard(a, b, 2.0, true), [0.4, 0.0, 0.0]);
        assert_eq!(hard(a, cart(2.05, true), 2.0, true), [0.0; 3]);
    }

    #[test]
    fn a_compressed_cart_separates_on_its_own_straight_rail() {
        assert_eq!(
            hard(cart(0.0, true), cart(1.5, true), 2.0, true),
            [-0.25, 0.0, 0.0]
        );
    }
}

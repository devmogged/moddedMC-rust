//! Released heat arithmetic awaiting exact solar light queries and the expanded pump state budget.
//!
//! Do not substitute block light for sky light or register a reduced pump state set.

/// Solar adds heat only after neighbor averaging and the overheat check.
pub fn solar_generation(heat: f32, sky: u8, dark: u8, advanced: bool, multiplier: f64) -> f32 {
    let strength = if advanced { 60. } else { 20. };
    let light = f32::from(sky) - 2. * f32::from(dark);
    (f64::from(light / 15. * strength) * multiplier
        - (f64::from(heat) - 20. * f64::from(strength) * multiplier).max(0.))
    .max(0.) as f32
}
/// Pump output after its destination's directional acceptance has been checked.
/// Returns (remaining pump heat, delivered heat). Source does not clamp a
/// negative destination headroom: an overheated destination can return heat.
pub fn pump_transfer(heat: f32, receiver: Option<(f32, f32)>) -> (f32, f32) {
    let Some((stored, capacity)) = receiver else {
        return (heat, 0.);
    };
    let moved = heat.min(capacity - stored);
    let remaining = heat - moved;
    (
        if remaining > 0. {
            (remaining - 4.).max(0.)
        } else {
            remaining
        },
        moved,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_solar_and_pump_boundaries() {
        assert_eq!(solar_generation(0., 15, 0, false, 1.), 20.);
        assert_eq!(solar_generation(0., 15, 0, true, 1.), 60.);
        assert_eq!(solar_generation(0., 15, 11, true, 1.), 0.);
        assert_eq!(solar_generation(410., 15, 0, false, 1.), 10.);
        assert_eq!(solar_generation(420., 15, 0, false, 1.), 0.);
        assert_eq!(pump_transfer(30., Some((9990., 10000.))), (16., 10.));
        assert_eq!(pump_transfer(30., Some((10005., 10000.))), (31., -5.));
        assert_eq!(pump_transfer(30., None), (30., 0.));
        assert_eq!(pump_transfer(30., Some((0., 10000.))), (0., 30.));
    }
}

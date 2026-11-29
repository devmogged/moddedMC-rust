//! Released heat arithmetic awaiting exact solar light queries and the expanded pump state budget.
//!
//! Do not substitute block light for sky light or register a reduced pump state set.

/// Molten corium solidifies before it can erode the block beneath it.
#[derive(Debug, PartialEq, Eq)]
pub enum CoriumChange {
    None,
    Solidify,
    ErodeBelow,
}

pub fn corium_change(
    molten: bool,
    solidify_roll: impl FnOnce() -> f32,
    resistance_and_roll: impl FnOnce() -> Option<(f32, i32)>,
) -> CoriumChange {
    if !molten {
        return CoriumChange::None;
    }
    // The released bytecode promotes the float draw to a double before comparing.
    if f64::from(solidify_roll()) < 0.05_f64 {
        return CoriumChange::Solidify;
    }
    if resistance_and_roll().is_some_and(|(resistance, roll)| resistance < roll as f32) {
        return CoriumChange::ErodeBelow;
    }
    CoriumChange::None
}

pub fn corium_heat(molten: bool, roll: f32) -> f32 {
    roll * if molten { 3000. } else { 100. }
}

/// Active rod destruction always leaves corium, even with explosions disabled.
/// The optional blast must run before corium placement, using TNT interaction.
#[derive(Debug, PartialEq)]
pub struct RodMeltdown {
    pub blast: Option<(f32, bool)>,
}

pub fn rod_meltdown(
    active: bool,
    overheated: bool,
    settings: &crate::config::Settings,
) -> Option<RodMeltdown> {
    if !active {
        return None;
    }
    let multiplier = if overheated {
        settings.overheat_explosion as f32
    } else {
        1.
    };
    let radius = settings.explosion_scale as f32 * multiplier;
    Some(RodMeltdown {
        blast: (radius > 0.).then_some((radius, settings.explosion_fire && multiplier > 0.)),
    })
}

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
    fn active_rod_meltdown_respects_explosion_configuration() {
        let mut settings = crate::config::DEFAULT;
        assert_eq!(rod_meltdown(false, false, &settings), None);
        assert_eq!(
            rod_meltdown(true, false, &settings),
            Some(RodMeltdown {
                blast: Some((2., true))
            })
        );
        assert_eq!(
            rod_meltdown(true, true, &settings),
            Some(RodMeltdown {
                blast: Some((1.8, true))
            })
        );
        settings.overheat_explosion = 0.;
        assert_eq!(
            rod_meltdown(true, true, &settings),
            Some(RodMeltdown { blast: None })
        );
        settings.explosion_fire = false;
        assert_eq!(
            rod_meltdown(true, false, &settings),
            Some(RodMeltdown {
                blast: Some((2., false))
            })
        );
    }
    #[test]
    fn released_corium_order_and_thresholds() {
        assert_eq!(corium_heat(true, 0.5), 1500.);
        assert_eq!(corium_heat(false, 0.5), 50.);
        assert_eq!(
            corium_change(false, || panic!(), || panic!()),
            CoriumChange::None
        );
        assert_eq!(
            corium_change(true, || 0.049, || panic!()),
            CoriumChange::Solidify
        );
        assert_eq!(
            corium_change(true, || 0.05, || Some((10.9, 11))),
            CoriumChange::ErodeBelow
        );
        assert_eq!(
            corium_change(true, || 0.05, || Some((11., 11))),
            CoriumChange::None
        );
        assert_eq!(corium_change(true, || 0.05, || None), CoriumChange::None);
    }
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

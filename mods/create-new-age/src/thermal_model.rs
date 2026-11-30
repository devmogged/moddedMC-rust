//! Released heat arithmetic and exact heat pump state space.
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

/// Source plate accepts heat from every direction except DOWN (the direction
/// from the accessing block to the plate). Its top is therefore isolated.
pub fn solar_accepts(from: u8) -> bool {
    (1..6).contains(&from)
}

/// Tick after the surrounding heat entities have been averaged. The overheat
/// decision precedes generation, not the resulting temperature. A caller must
/// replace the overheated plate with lava rather than commit its heat fields.
#[derive(Debug, PartialEq)]
pub struct SolarStep {
    pub heat: f32,
    pub last: f32,
    pub overheated: bool,
}

pub fn solar_step(
    averaged: f32,
    sky: u8,
    dark: u8,
    advanced: bool,
    multiplier: f64,
    overheating: f64,
) -> SolarStep {
    let last = solar_generation(averaged, sky, dark, advanced, multiplier);
    SolarStep {
        heat: averaged + last,
        last,
        overheated: overheating > 0. && f64::from(averaged) > 10000. * overheating,
    }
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

/// All 384 released states, independently of the current host carrier limit.
/// Face indices follow Down, Up, North, South, West, East.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PumpState {
    facing: u8,
    connections: u8,
}

impl PumpState {
    pub fn new(facing: u8, connections: u8) -> Option<Self> {
        (facing < 6 && connections < 64).then_some(Self {
            facing,
            connections,
        })
    }

    pub fn placed(clicked_face: u8, secondary_use: bool, connections: u8) -> Option<Self> {
        Self::new(
            if secondary_use {
                clicked_face
            } else {
                clicked_face ^ 1
            },
            connections,
        )
    }

    pub fn index(self) -> usize {
        usize::from(self.facing) * 64 + usize::from(self.connections)
    }

    pub fn facing(self) -> u8 {
        self.facing
    }

    pub fn connections(self) -> u8 {
        self.connections
    }

    /// Create IWrenchable rotates clockwise about the clicked face's axis.
    /// Both faces of an axis use the same rotation; connection flags stay put.
    pub fn wrenched(self, face: u8) -> Option<Self> {
        Self::new(wrench_facing(self.facing, face)?, self.connections)
    }

    /// Exact state selector and corresponding flattened resource, in the same
    /// face order as the released multipart model generator.
    pub fn selector(self) -> String {
        let faces = ["down", "up", "north", "south", "west", "east"];
        let mut properties = format!("facing={}", faces[usize::from(self.facing)]);
        for (i, face) in faces.iter().enumerate() {
            use std::fmt::Write;
            write!(properties, ",{face}={}", self.connections & (1 << i) != 0).unwrap();
        }
        format!("create_new_age:heat_pump[{properties}]")
    }

    pub fn model(self) -> String {
        format!("create_new_age:block/heat_pump/native_{}", self.index())
    }

    pub fn from_index(index: usize) -> Option<Self> {
        if index >= 384 {
            return None;
        }
        Self::new((index / 64) as u8, (index % 64) as u8)
    }

    /// The released pump inherits unrestricted visual connectivity.
    pub fn connects(self, from: u8) -> bool {
        from < 6
    }

    pub fn accepts(self, from: u8) -> bool {
        from < 6 && from != (self.facing ^ 1)
    }

    pub fn shape_mask(self) -> u8 {
        self.connections | (1 << self.facing)
    }

    /// The released outline/collision geometry is the same union of boxes
    /// as the pipe, with an unconditional arm on the output face.
    pub fn shape(self) -> Vec<moddedmc_api::content::ShapeBox> {
        crate::thermal::pipe_shape(self.shape_mask())
    }
}

pub fn wrench_facing(facing: u8, clicked: u8) -> Option<u8> {
    const CLOCKWISE: [[u8; 6]; 3] = [[3, 2, 0, 1, 4, 5], [0, 1, 5, 4, 2, 3], [4, 5, 2, 3, 1, 0]];
    if clicked >= 6 || facing >= 6 {
        return None;
    }
    Some(CLOCKWISE[usize::from(crate::machines::face_axis(clicked))][usize::from(facing)])
}

pub fn wrench_axis(axis: u8, clicked: u8) -> Option<u8> {
    let positive = *[5, 1, 3].get(usize::from(axis))?;
    Some(crate::machines::face_axis(wrench_facing(
        positive, clicked,
    )?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pump_state_space_is_complete() {
        let mut selectors = std::collections::HashSet::new();
        let mut models = std::collections::HashSet::new();
        for index in 0..384 {
            let state = PumpState::from_index(index).unwrap();
            assert_eq!(state.index(), index);
            for from in 0..6 {
                assert!(state.connects(from));
                assert_eq!(state.accepts(from), from != (state.facing ^ 1));
            }
            assert!(!state.connects(6));
            assert!(selectors.insert(state.selector()));
            assert!(models.insert(state.model()));
            let resource = format!(
                "{}/resources/assets/create_new_age/models/block/heat_pump/native_{index}.json",
                env!("CARGO_MANIFEST_DIR")
            );
            let model: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(resource).unwrap()).unwrap();
            assert_eq!(
                model["elements"].as_array().unwrap().len(),
                2 + 3 * state.connections.count_ones() as usize
            );
            assert_eq!(state.shape_mask(), state.connections | (1 << state.facing));
            let shape = state.shape();
            assert_eq!(shape.len(), 1 + state.shape_mask().count_ones() as usize);
            assert_eq!(shape[0].min, [4, 4, 4]);
            assert_eq!(shape[0].max, [12, 12, 12]);
            for (face, axis, high) in [
                (0, 1, false),
                (1, 1, true),
                (2, 2, false),
                (3, 2, true),
                (4, 0, false),
                (5, 0, true),
            ] {
                assert_eq!(
                    shape.iter().any(|b| if high {
                        b.max[axis] == 16
                    } else {
                        b.min[axis] == 0
                    }),
                    state.shape_mask() & (1 << face) != 0
                );
            }
            for face in 0..6 {
                assert_eq!(state.accepts(face), face != state.facing ^ 1);
            }
        }
        assert_eq!(PumpState::from_index(384), None);
        assert_eq!(
            PumpState::new(5, 1).unwrap().selector(),
            "create_new_age:heat_pump[facing=east,down=true,up=false,north=false,south=false,west=false,east=false]"
        );
        assert_eq!(PumpState::placed(0, false, 0), PumpState::new(1, 0));
        assert_eq!(PumpState::placed(0, true, 0), PumpState::new(0, 0));
        assert_eq!(PumpState::placed(6, false, 0), None);
    }
    #[test]
    fn pump_wrench_rotation_keeps_connections_and_cycles_about_axis() {
        for facing in 0..6 {
            let state = PumpState::new(facing, 37).unwrap();
            for face in 0..6 {
                let rotated = state.wrenched(face).unwrap();
                assert_eq!(rotated.connections(), 37);
                assert_eq!(Some(rotated), state.wrenched(face ^ 1));
                assert_eq!(
                    rotated == state,
                    crate::machines::face_axis(facing) == crate::machines::face_axis(face)
                );
                assert_eq!((0..4).fold(state, |s, _| s.wrenched(face).unwrap()), state);
            }
        }
        assert_eq!(
            PumpState::new(5, 0).unwrap().wrenched(1),
            PumpState::new(3, 0)
        );
        assert_eq!(
            PumpState::new(2, 0).unwrap().wrenched(5),
            PumpState::new(0, 0)
        );
    }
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

    #[test]
    fn solar_direction_and_tick_order() {
        assert!(!solar_accepts(0));
        assert!((1..6).all(solar_accepts));
        assert!(!solar_accepts(6));
        assert_eq!(
            solar_step(100., 15, 0, false, 1., 1.),
            SolarStep {
                heat: 120.,
                last: 20.,
                overheated: false
            }
        );
        assert_eq!(
            solar_step(100., 15, 11, true, 1., 1.),
            SolarStep {
                heat: 100.,
                last: 0.,
                overheated: false
            }
        );
        assert!(!solar_step(10000., 15, 0, true, 1., 1.).overheated);
        assert!(solar_step(10001., 15, 0, true, 1., 1.).overheated);
        assert!(!solar_step(10001., 15, 0, true, 1., 0.).overheated);
        // A large configured generation rate can cross the threshold this tick;
        // source checks the averaged temperature before adding generation.
        let step = solar_step(9999., 15, 0, true, 1000., 1.);
        assert!(step.heat > 10000. && !step.overheated);
    }
}

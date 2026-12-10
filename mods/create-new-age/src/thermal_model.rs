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

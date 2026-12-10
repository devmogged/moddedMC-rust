//! Create 6.0.10 VanillaFluidTargets.drainBlock, including cauldrons and honey.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Other,
    EmptyCauldron,
    LavaCauldron,
    WaterCauldron {
        level: u8,
    },
    /// A block with Create's LEVEL_HONEY property.
    Honey {
        level: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fluid {
    Water,
    Lava,
    Honey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drain {
    pub fluid: Fluid,
    pub amount: u32,
    pub resulting_block: Target,
}

/// VanillaFluidTargets.canProvideFluidWithoutCapability includes containers
/// which are empty or not full: the later drain check decides their output.
pub fn can_provide_without_capability(target: Target) -> bool {
    matches!(
        target,
        Target::EmptyCauldron
            | Target::LavaCauldron
            | Target::WaterCauldron { .. }
            | Target::Honey { .. }
    )
}

/// A draining plan, preserving SIMULATE semantics. The caller resolves the
/// resulting block selector and performs its UPDATE_ALL write when executing.
pub fn drain_block(target: Target, simulate: bool) -> Option<Drain> {
    let (fluid, amount, emptied) = match target {
        Target::Honey { level } if level >= 5 => (Fluid::Honey, 250, Target::Honey { level: 0 }),
        Target::LavaCauldron => (Fluid::Lava, 1000, Target::EmptyCauldron),
        Target::WaterCauldron { level: 3 } => (Fluid::Water, 1000, Target::EmptyCauldron),
        _ => return None,
    };
    Some(Drain {
        fluid,
        amount,
        resulting_block: if simulate { target } else { emptied },
    })
}

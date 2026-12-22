//! World-state decisions from Create 6.0.10 OpenEndedPipe.
//! Applying blocks, scheduling fluid ticks and playing collision effects is a host operation.

use super::world_liquids::lava_food_product;

/// A loaded block's fluid/replaceability information, as read by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FluidCell<'a> {
    pub loaded: bool,
    pub replaceable: bool,
    pub has_waterlogged_property: bool,
    /// None means empty; otherwise this is the still-fluid registry id.
    pub fluid: Option<&'a str>,
    pub source: bool,
}

/// Fluid capabilities that OpenEndedPipe.provideFluidToSpace checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FluidKind<'a> {
    pub id: &'a str,
    pub amount: u32,
    pub flowing: bool,
    pub has_block_state: bool,
    pub water_tag: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillDecision {
    Reject,
    /// FluidReactions.handlePipeSpillCollision runs even for a simulated fill.
    ReactWithExisting,
    /// The effect handler can consume a fluid that has no block form.
    EffectOnly,
    /// Accepted by the handler but no block should be placed.
    AcceptWithoutPlacing,
    /// The water source evaporates and the world plays the extinguish sound.
    Evaporate,
    Waterlog,
    PlaceSource,
}

/// OpenEndedPipe.provideFluidToSpace. Java's in-world mutation is deliberately
/// separate so a SIMULATE result never writes the world through this function.
pub fn plan_fill(
    cell: FluidCell<'_>,
    fluid: FluidKind<'_>,
    placement_enabled: bool,
    ultra_warm: bool,
    simulate: bool,
) -> FillDecision {
    if !cell.loaded
        || (!cell.has_waterlogged_property && !cell.replaceable)
        || fluid.amount == 0
        || fluid.id.is_empty()
        || !fluid.flowing
    {
        return FillDecision::Reject;
    }
    if !fluid.has_block_state {
        return FillDecision::EffectOnly;
    }
    if let Some(existing) = cell.fluid
        && existing != fluid.id
    {
        return FillDecision::ReactWithExisting;
    }
    if cell.source || (cell.has_waterlogged_property && fluid.id != "minecraft:water") {
        return FillDecision::Reject;
    }
    if simulate || !placement_enabled {
        return FillDecision::AcceptWithoutPlacing;
    }
    if ultra_warm && fluid.water_tag {
        return FillDecision::Evaporate;
    }
    if cell.has_waterlogged_property {
        FillDecision::Waterlog
    } else {
        FillDecision::PlaceSource
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainDecision {
    Reject,
    /// Emptying this block must also schedule the WATER fluid tick after one tick.
    RemoveWaterlogging,
    /// Source stays present because vanilla would regenerate it immediately.
    InfiniteSource,
    /// Replace the source with its flowing-level-14 state.
    ReplaceWithFlowing,
}

/// OpenEndedPipe.removeFluidFromSpace, after VanillaFluidTargets.drainBlock
/// checks cauldrons/honey. The caller must perform that special-target check first.
pub fn plan_source_drain(cell: FluidCell<'_>, would_regenerate: bool) -> DrainDecision {
    if !cell.loaded || (!cell.has_waterlogged_property && !cell.replaceable) {
        return DrainDecision::Reject;
    }
    if cell.fluid.is_none() || !cell.source {
        return DrainDecision::Reject;
    }
    if cell.has_waterlogged_property {
        return DrainDecision::RemoveWaterlogging;
    }
    if would_regenerate {
        DrainDecision::InfiniteSource
    } else {
        DrainDecision::ReplaceWithFlowing
    }
}

/// Create's stock PipeCollisionEvent.Spill results distinguish world source
/// identity from flow, and only the source-lava rule admits the water tag.
pub fn spill_product(
    pipe: &str,
    water_tag: bool,
    existing: &str,
    source: bool,
) -> Option<&'static str> {
    match (pipe, existing, source) {
        (_, "minecraft:lava", true) if water_tag => Some("minecraft:obsidian"),
        ("minecraft:water", "minecraft:lava", false) => Some("minecraft:cobblestone"),
        ("minecraft:lava", "minecraft:water", true) => Some("minecraft:stone"),
        ("minecraft:lava", "minecraft:water", false) => Some("minecraft:cobblestone"),
        ("minecraft:lava", food, _) | (food, "minecraft:lava", false) => lava_food_product(food),
        _ => None,
    }
}

#[cfg(test)]
mod spill_tests {
    use super::spill_product;

    #[test]
    fn food_fluid_spills_follow_the_distinct_world_lava_states() {
        for (food, block) in [
            ("create:honey", "create:limestone"),
            ("create:chocolate", "create:scoria"),
        ] {
            assert_eq!(
                spill_product("minecraft:lava", false, food, true),
                Some(block)
            );
            assert_eq!(
                spill_product("minecraft:lava", false, food, false),
                Some(block)
            );
            assert_eq!(
                spill_product(food, false, "minecraft:lava", false),
                Some(block)
            );
            assert_eq!(spill_product(food, false, "minecraft:lava", true), None);
        }
    }

    #[test]
    fn matching_world_spills_require_the_original_tag_and_source_rules() {
        assert_eq!(
            spill_product("minecraft:water", true, "minecraft:lava", true),
            Some("minecraft:obsidian")
        );
        assert_eq!(
            spill_product("minecraft:water", true, "minecraft:lava", false),
            Some("minecraft:cobblestone")
        );
        assert_eq!(
            spill_product("minecraft:lava", false, "minecraft:water", true),
            Some("minecraft:stone")
        );
        assert_eq!(
            spill_product("minecraft:lava", false, "minecraft:water", false),
            Some("minecraft:cobblestone")
        );
        assert_eq!(
            spill_product("other:tagged_water", true, "minecraft:lava", true),
            Some("minecraft:obsidian")
        );
        assert_eq!(
            spill_product("other:tagged_water", true, "minecraft:lava", false),
            None
        );
        assert_eq!(
            spill_product("other:untagged", false, "minecraft:lava", true),
            None
        );
        assert_eq!(
            spill_product("minecraft:lava", false, "other:tagged_water", true),
            None
        );
    }
}

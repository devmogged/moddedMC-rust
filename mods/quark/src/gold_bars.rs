//! GoldBarsModule: ZetaPaneBlock with the complete vanilla iron-bars properties.
use crate::{BlockSpec, register_pane_with_template};
use moddedmc_api::{RegistrationError, Registry, block_physics::BlockPhysics, content::Content};

const GOLD_BARS: BlockSpec = BlockSpec {
    path: "gold_bars",
    display_name: "Gold Bars",
    physical: "minecraft:iron_bars",
    material_template: "minecraft:iron_bars",
    sound_from: "minecraft:iron_bars",
    map_color: "none",
    hardness: 5.0,
    blast_resistance: 6.0,
    tool_required: true,
    pillar: false,
};

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_pane_with_template(
        content,
        physics,
        registry,
        GOLD_BARS.path,
        GOLD_BARS.display_name,
        &GOLD_BARS,
        GOLD_BARS.physical,
    )
}

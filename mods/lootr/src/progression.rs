//! The Fabric release's named advancement triggers.
use crate::variants::Variant;
use moddedmc_api::{RegistrationError, Registry, entities::Entity, mobs::Mobs};

const TRIGGERS: [&str; 16] = [
    "lootr:chest_opened",
    "lootr:barrel_opened",
    "lootr:cart_opened",
    "lootr:shulker_opened",
    "lootr:advancement",
    "lootr:score",
    "lootr:gravel_brushed",
    "lootr:sand_brushed",
    "lootr:pot_opened",
    "lootr:item_frame_looted",
    "lootr:trapped_chest",
    "lootr:copper_chest",
    "lootr:exposed_copper_chest",
    "lootr:weathered_copper_chest",
    "lootr:oxidized_copper_chest",
    "lootr:emergency_escape_hatch",
];

pub(crate) fn register(mobs: Mobs, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for id in TRIGGERS {
        mobs.register_criterion_trigger(registry, id)?;
    }
    Ok(())
}

fn container_trigger(kind: Variant) -> &'static str {
    match kind.id {
        "lootr:chest" => "lootr:chest_opened",
        "lootr:barrel" => "lootr:barrel_opened",
        id => id,
    }
}

/// Only the first actual open of an owner's claim fires the criterion.
/// Sneak-use clears a visual marker, not the claim.
pub(crate) fn opened(mobs: Mobs, player: Entity<'_>, kind: Variant) {
    mobs.fire_criterion_trigger(player, container_trigger(kind), "{}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::variants::VARIANTS;

    #[test]
    fn every_supported_container_has_its_own_registered_trigger() {
        let ids: Vec<_> = VARIANTS.into_iter().map(container_trigger).collect();
        assert_eq!(
            ids,
            [
                "lootr:chest_opened",
                "lootr:trapped_chest",
                "lootr:barrel_opened",
                "lootr:copper_chest",
                "lootr:exposed_copper_chest",
                "lootr:weathered_copper_chest",
                "lootr:oxidized_copper_chest",
            ]
        );
        assert!(ids.iter().all(|id| TRIGGERS.contains(id)));
    }
}

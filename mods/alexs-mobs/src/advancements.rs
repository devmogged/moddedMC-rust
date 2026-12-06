//! Award owner criteria after a custom taming transition has committed.
use moddedmc_api::{content::World, entities, mobs};

pub(super) fn award_owner(world: World<'_>, owner: [u8; 16], advancement: &str) {
    if let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require())
        && let Some(id) = mobs.by_uuid(world, &owner)
    {
        entities.with_entity(world, id, |player| {
            mobs.award_advancement(player, advancement, "tame");
        });
    }
}

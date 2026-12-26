//! Release creature classes that cannot be inferred from a vanilla network carrier.
use moddedmc_api::{entities::Entity, mobs};

// A vanilla network carrier is not evidence of an original Java mob's class.
pub(super) fn logical_kind(mobs: mobs::Mobs, entity: Entity<'_>) -> &'static str {
    mobs.kind(entity).unwrap_or_else(|| entity.registry_id())
}

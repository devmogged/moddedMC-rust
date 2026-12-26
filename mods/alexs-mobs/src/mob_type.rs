//! Release creature classes that cannot be inferred from a vanilla network carrier.
use moddedmc_api::{entities::Entity, mobs};

// A vanilla network carrier is not evidence of an original Java mob's class.
pub(super) fn logical_kind(mobs: mobs::Mobs, entity: Entity<'_>) -> &'static str {
    mobs.kind(entity).unwrap_or_else(|| entity.registry_id())
}

pub(super) fn arthropod(kind: &str, mob: Entity<'_>) -> bool {
    if kind.starts_with("alexsmobs:") {
        release_arthropod(kind)
    } else {
        mob.is_arthropod() == Some(true)
    }
}

fn release_arthropod(kind: &str) -> bool {
    matches!(
        kind,
        "alexsmobs:endergrade"
            | "alexsmobs:crimson_mosquito"
            | "alexsmobs:centipede_head"
            | "alexsmobs:centipede_body"
            | "alexsmobs:centipede_tail"
            | "alexsmobs:cockroach"
            | "alexsmobs:mantis_shrimp"
            | "alexsmobs:lobster"
            | "alexsmobs:leafcutter_ant"
            | "alexsmobs:tarantula_hawk"
            | "alexsmobs:triops"
            | "alexsmobs:fly"
            | "alexsmobs:warped_mosco"
    )
}

#[cfg(test)]
mod tests {
    use super::release_arthropod;

    #[test]
    fn crustaceans_and_insects_are_not_classified_by_their_carriers() {
        assert!(release_arthropod("alexsmobs:lobster"));
        assert!(release_arthropod("alexsmobs:mantis_shrimp"));
        assert!(release_arthropod("alexsmobs:leafcutter_ant"));
        assert!(!release_arthropod("alexsmobs:banana_slug"));
        assert!(!release_arthropod("alexsmobs:moose"));
    }
}

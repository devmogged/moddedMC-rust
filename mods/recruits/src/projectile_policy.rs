//! Upstream RecruitEvents prevents allied illager projectile impacts when configured.
use moddedmc_api::{abi::ENTITY_NON_LIVING, mobs::ProjectileImpact};

fn illager(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:pillager" | "minecraft:vindicator" | "minecraft:evoker" | "minecraft:illusioner"
    )
}

fn blocks_allied_illager_hit(
    shooter: &str,
    target_flags: u32,
    allied: impl FnOnce() -> bool,
) -> bool {
    // The upstream corpse integration is a separate precheck. This policy
    // implements only the illager rule, which receives living targets there.
    target_flags & ENTITY_NON_LIVING == 0 && illager(shooter) && allied()
}

pub(crate) fn impact(hit: ProjectileImpact<'_>) -> bool {
    let (Some(target), Some(owner), Some(entities), Some(mobs)) = (
        hit.target,
        hit.projectile.projectile_owner(),
        crate::ENTITIES.get(),
        crate::MOBS.get(),
    ) else {
        return false;
    };
    entities
        .with_entity(hit.world, owner, |shooter| {
            blocks_allied_illager_hit(shooter.type_id(), target.flags(), || {
                mobs.allied(shooter, target)
            })
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{ENTITY_NON_LIVING, blocks_allied_illager_hit};

    #[test]
    fn illager_friendly_fire_rule_requires_a_living_allied_target() {
        assert!(blocks_allied_illager_hit("minecraft:pillager", 0, || true));
        assert!(!blocks_allied_illager_hit("minecraft:pillager", 0, || {
            false
        }));
        assert!(!blocks_allied_illager_hit("minecraft:skeleton", 0, || true));
        assert!(!blocks_allied_illager_hit(
            "minecraft:pillager",
            ENTITY_NON_LIVING,
            || panic!("nonliving target reached alliance callback")
        ));
    }
}

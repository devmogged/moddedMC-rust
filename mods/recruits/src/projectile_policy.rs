//! Upstream RecruitEvents prevents allied illager projectile impacts when configured.
use moddedmc_api::mobs::ProjectileImpact;

fn illager(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:pillager" | "minecraft:vindicator" | "minecraft:evoker" | "minecraft:illusioner"
    )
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
            illager(shooter.type_id()) && mobs.allied(shooter, target)
        })
        .unwrap_or(false)
}

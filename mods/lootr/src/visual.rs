//! Publish visual opener state without sending another player's claim data.
use super::*;

pub(super) fn viewer(actor: Entity<'_>, mode: u8) -> Option<[u8; 16]> {
    let api = API.get()?;
    inventory_owner(api.mobs, actor, mode == 1 && POLICY.get()?.team_loot)
}

pub(super) fn publish(
    runtime: Runtime,
    world: World<'_>,
    pos: moddedmc_api::Pos,
    chest: &ChestData,
    archive: Option<&state::Archive>,
) {
    let Some(presentation) = runtime.api.presentation else {
        return;
    };
    if !chest.protected() {
        return;
    }
    let site = world.dimension_id().map(|dimension| state::Site {
        dimension: dimension.into(),
        position: position(pos),
    });
    let use_team =
        container_kind(runtime.api.content, world, pos).is_some_and(|kind| !kind.single_slot());
    let archive = archive.filter(|archive| {
        site.as_ref()
            .is_some_and(|site| archive.site_available(&chest.id, site))
    });
    let audience = archive.map_or_else(Vec::new, |archive| {
        archive
            .visual_owners(&chest.id)
            .filter_map(admin::uuid)
            .collect()
    });
    let schedule = archive.and_then(|archive| archive.schedule(&chest.id));
    let decay = schedule.is_some_and(|schedule| schedule.decay_at.is_some());
    let refresh = schedule.is_some_and(|schedule| schedule.refresh_at.is_some());
    let public = format!(r#"{{"claim_marker":"available","decay":{decay}}}"#);
    let selected = format!(r#"{{"claim_marker":"claimed","decay":{decay},"refresh":{refresh}}}"#);
    presentation.publish(
        world,
        pos,
        24,
        [&public, &selected],
        &audience,
        u8::from(use_team),
    );
}

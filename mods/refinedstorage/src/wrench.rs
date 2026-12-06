//! Released wrench rotation. State-only CAS preserves device contents.
use crate::{OPERATIONS, RUNTIME, blocks, network::Role, security_card, security_manager};
use moddedmc_api::{
    content::UNLOADED_STATE,
    interaction::{UseOnBlock, UseResult},
};

pub const ID: &str = "refinedstorage:wrench";
const TAG: &str = "c:tools/wrench";

fn next_face(role: Role, face: u8) -> Option<u8> {
    if face >= 6 {
        return None;
    }
    match role {
        Role::Controller
        | Role::Cable
        | Role::Storage
        | Role::NetworkReceiver
        | Role::NetworkTransmitter => None,
        Role::SecurityManager => match face {
            2 => Some(5),
            5 => Some(3),
            3 => Some(4),
            4 => Some(2),
            _ => None,
        },
        // OrientedDirection's vertical roll is not represented by the existing
        // six-state carrier. Advance to the next distinct represented direction.
        Role::Drive
        | Role::DiskInterface
        | Role::Grid
        | Role::CraftingGrid
        | Role::PatternGrid
        | Role::Monitor
        | Role::StorageMonitor
        | Role::AutocrafterManager => Some(match face {
            2 => 5,
            5 => 3,
            3 => 4,
            4 => 1,
            1 => 0,
            _ => 2,
        }),
        _ => Some((face + 1) % 6),
    }
}

pub fn use_on(ctx: &mut UseOnBlock<'_>) -> UseResult {
    let Some(api) = RUNTIME.get().copied() else {
        return UseResult::Pass;
    };
    if ctx.item != ID
        && !api
            .tags
            .is_some_and(|tags| tags.contains("item", TAG, ctx.item))
    {
        return UseResult::Pass;
    }
    let mut current = [UNLOADED_STATE];
    if !ctx.world.read(&[ctx.position], &mut current) {
        return UseResult::Pass;
    }
    let Some((definition, face)) = blocks::kind(api.content, current[0]) else {
        return UseResult::Pass;
    };
    let Some(entity) = ctx.player else {
        return UseResult::Fail;
    };
    if !moddedmc_api::mobs::require()
        .ok()
        .and_then(|mobs| mobs.game_mode(entity))
        .is_some_and(|mode| mode != 3)
    {
        return UseResult::Pass;
    }
    let Some(actor) = security_card::actor(entity) else {
        return UseResult::Fail;
    };
    let Ok(_guard) = OPERATIONS.lock() else {
        return UseResult::Fail;
    };
    if !security_manager::provider_can_build(
        api,
        ctx.world,
        ctx.position,
        definition.role,
        &actor.uuid,
    ) {
        ctx.action_bar("No permission to rotate this network device");
        return UseResult::Consume;
    }
    if ctx.sneaking {
        // Dismantling needs an atomic block-to-item transfer with all state;
        // do not fall through to placement or silently destroy stored items.
        ctx.action_bar("Wrench dismantling is not available yet");
        return UseResult::Consume;
    }
    if let Some(next) = next_face(definition.role, face).and_then(|face| {
        blocks::state(
            api.content,
            &definition,
            face,
            blocks::powered(api.content, current[0]),
        )
    }) && ctx.world.compare_state(ctx.position, current[0], next)
    {
        ctx.action_bar("Rotated network device");
    }
    UseResult::Consume
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direction_types_follow_release_for_represented_states() {
        assert_eq!(next_face(Role::Exporter, 2), Some(3));
        assert_eq!(next_face(Role::Exporter, 5), Some(0));
        assert_eq!(next_face(Role::SecurityManager, 2), Some(5));
        assert_eq!(next_face(Role::SecurityManager, 4), Some(2));
        assert_eq!(next_face(Role::Grid, 4), Some(1));
        assert_eq!(next_face(Role::Grid, 0), Some(2));
        assert_eq!(next_face(Role::Controller, 2), None);
        assert_eq!(next_face(Role::Cable, 2), None);
    }
}

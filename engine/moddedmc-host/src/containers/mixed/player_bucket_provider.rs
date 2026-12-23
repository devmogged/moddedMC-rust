//! Real carried bucket settlement from one opted-in physical fluid provider and owned cells.
use moddedmc_api::abi::{self, EntityRef, WorldRef};
use pumpkin_core::entity::EntityBase;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_util::GameMode;

use super::{ContentEntitySettlement, MenuTarget, PlayerEnd, decode_participant};
use crate::{content, fluid_world::live_provider, player_transactions};

pub(super) unsafe extern "C" fn fill(
    raw: WorldRef,
    actor: EntityRef,
    request: *const abi::PlayerBucketProviderEdit,
) -> bool {
    // SAFETY: the caller lends its world, actor and descriptor synchronously.
    let (Some(world), Some(player), Some(request)) = (unsafe {
        (
            content::world(raw),
            content::entity(actor).and_then(EntityBase::get_player),
            request.as_ref(),
        )
    }) else {
        return false;
    };
    if !content::in_world_tick(raw)
        || !std::ptr::eq(world, player.world().as_ref())
        || !matches!(
            player.gamemode.load(),
            GameMode::Survival | GameMode::Adventure
        )
        || request.local_count != 3
        || request.local_guards.is_null()
        || request.cells.is_null()
        || !(1..abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 3).contains(&request.cell_count)
    {
        return false;
    }
    let provider = &request.provider;
    if provider.insert
        || provider.components.len != 0
        || request.owned_amount == 0
        || provider.amount == 0
        || provider.amount.checked_add(request.owned_amount) != Some(1_000)
        || provider.fluid.ptr.is_null()
        || !(1..=1024).contains(&provider.fluid.len)
    {
        return false;
    }
    let Some(exterior) = super::linked::provider_contact(provider.position, provider.face) else {
        return false;
    };
    // SAFETY: all spans are bounded and non-null, and borrowed for this synchronous action.
    let (guards, cells, filled) = unsafe {
        (
            std::slice::from_raw_parts(request.local_guards, request.local_count),
            std::slice::from_raw_parts(request.cells, request.cell_count),
            content::filled_source_bucket(provider.fluid.str()),
        )
    };
    let (Some(filled), Some(owned)) = (filled, participants(raw, guards, cells)) else {
        return false;
    };
    let interaction = owned[0].position;
    if exterior != owned[2].position || !player.can_interact_with_block_at(&interaction, 1.0) {
        return false;
    }
    live_provider::settle_linked(raw, world, provider, owned.len(), |group| {
        content::block_owner(owned[0].expected.state.to_block()) != Some(group.owner)
            && group.archive.is_none()
            && player_transactions::transfer_player_bucket(
                world,
                player,
                &ItemStack::new(1, filled),
                &PlayerEnd::PlayerBucket { carried: true },
                MenuTarget::LinkedProvider {
                    owned: &owned,
                    group,
                },
            )
    })
}

fn participants(
    world: WorldRef,
    guards: &[abi::ContentEntityEdit],
    cells: &[abi::ContentEntityEdit],
) -> Option<Vec<ContentEntitySettlement>> {
    let mut owned = Vec::<ContentEntitySettlement>::with_capacity(guards.len() + cells.len());
    for (expect_unchanged, raw) in guards
        .iter()
        .map(|edit| (true, edit))
        .chain(cells.iter().map(|edit| (false, edit)))
    {
        let cell = decode_participant(raw)?;
        if !content::owns_block_in_tick(world, cell.expected.state)
            || (cell.expected.entity.as_ref() == Some(&cell.replacement)) != expect_unchanged
            || owned.iter().any(|prev| prev.position == cell.position)
        {
            return None;
        }
        owned.push(cell);
    }
    Some(owned)
}

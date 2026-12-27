//! Real carried bucket settlement from one opted-in physical fluid provider and owned cells.
use moddedmc_api::abi::{self, EntityRef, WorldRef};
use pumpkin_core::{entity::EntityBase, world::World};
use pumpkin_data::{Block, item_stack::ItemStack};
use pumpkin_util::GameMode;

use super::{
    ContentEntitySettlement, MenuTarget, NativeMenuTransfer, PlayerEnd, bucket_source,
    decode_participant, registered_bucket::RegisteredPayer,
};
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

/// A real front strike that draws its blank from a separate opted-in item face.
pub(super) unsafe extern "C" fn fill_registered(
    raw: WorldRef,
    actor: EntityRef,
    request: *const abi::PlayerRegisteredBucketProviderEdit,
) -> bool {
    // SAFETY: the caller lends its world, actor and complete descriptor synchronously.
    let (Some(world), Some(player), Some(request)) = (unsafe {
        (
            content::world(raw),
            content::entity(actor).and_then(EntityBase::get_player),
            request.as_ref(),
        )
    }) else {
        return false;
    };
    let provider = &request.provider;
    let max_owned = abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - request.guards.len() - 2;
    if !content::in_world_tick(raw)
        || !std::ptr::eq(world, player.world().as_ref())
        || !matches!(
            player.gamemode.load(),
            GameMode::Survival | GameMode::Adventure
        )
        || request.cells.is_null()
        || !(1..=max_owned).contains(&request.cell_count)
        || request.slot >= abi::MAX_CONTAINER_PAGE_SLOTS
        || provider.insert
        || provider.components.len != 0
        || request.owned_amount == 0
        || provider.amount == 0
        || provider.amount.checked_add(request.owned_amount) != Some(1_000)
        || provider.fluid.ptr.is_null()
        || !(1..=1024).contains(&provider.fluid.len)
    {
        return false;
    }
    // SAFETY: the occupied-cell span and fluid identifier are non-null, bounded and lent.
    let (Some(filled), Some(owned)) = (unsafe {
        (
            content::filled_source_bucket(provider.fluid.str()),
            participants(
                raw,
                &request.guards,
                std::slice::from_raw_parts(request.cells, request.cell_count),
            ),
        )
    }) else {
        return false;
    };
    let contact = super::linked::provider_contact;
    let item_position = content::block_pos(request.payer.position);
    if contact(provider.position, provider.face) != Some(owned[2].position)
        || contact(request.payer.position, request.payer.face) != Some(owned[3].position)
        || !player.can_interact_with_block_at(&owned[0].position, 1.0)
        || owned.iter().any(|cell| cell.position == item_position)
    {
        return false;
    }
    let Some(payer) = RegisteredPayer::prepare(&request.payer, request.slot) else {
        return false;
    };
    let consumer = content::block_owner(owned[0].expected.state.to_block());
    if consumer == Some(payer.owner) {
        return false;
    }
    live_provider::settle_linked(raw, world, provider, owned.len() + 1, |mut group| {
        let [tank] = group.cells.as_slice() else {
            return false;
        };
        if consumer == Some(group.owner)
            || group.archive.is_some()
            || tank.position == item_position
            || owned.iter().any(|cell| cell.position == tank.position)
        {
            return false;
        }
        let Some(debit) = payer.plan() else {
            return false;
        };
        group.cells.push(debit);
        player_transactions::transfer_player_bucket(
            world,
            player,
            &ItemStack::new(1, filled),
            &PlayerEnd::PlayerBucket { carried: false },
            MenuTarget::LinkedProvider {
                owned: &owned,
                group,
            },
        )
    })
}

/// An owned full fluid measure and a separate opted-in item payer.
pub(super) unsafe extern "C" fn fill_owned_registered(
    raw: WorldRef,
    actor: EntityRef,
    request: *const abi::PlayerOwnedRegisteredBucketEdit,
) -> bool {
    // SAFETY: the caller lends the world, actor and complete descriptor.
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
        || !std::ptr::eq(raw, request.payer.world)
        || !matches!(
            player.gamemode.load(),
            GameMode::Survival | GameMode::Adventure
        )
        || request.payer.face >= 6
        || request.slot >= abi::MAX_CONTAINER_PAGE_SLOTS
        || request.fluid.ptr.is_null()
        || !(1..=1024).contains(&request.fluid.len)
        || crate::containers::CONTENT_AUTOMATION.with(std::cell::Cell::get)
    {
        return false;
    }
    // SAFETY: the fluid identifier is bounded and borrowed synchronously.
    let fluid = unsafe { request.fluid.str() };
    let filled = match fluid {
        "minecraft:water" => &pumpkin_data::item::Item::WATER_BUCKET,
        "minecraft:lava" => &pumpkin_data::item::Item::LAVA_BUCKET,
        _ => return false,
    };
    let Some(mut owned) = participants(raw, &request.guards, std::slice::from_ref(&request.cell)) else {
        return false;
    };
    let payer_at = content::block_pos(request.payer.position);
    let (monitor, controller, external) = (
        owned[0].position,
        owned[1].position,
        owned[2].position,
    );
    if super::linked::provider_contact(request.payer.position, request.payer.face) != Some(external)
        || !super::machine_guard_facing(&owned[2], request.payer.face ^ 1)
        || !super::machine_neighbors(monitor, controller)
        || !super::machine_neighbors(controller, external)
        || !player.can_interact_with_block_at(&monitor, 1.0)
        || owned.iter().any(|cell| cell.position == payer_at)
        || !super::machine_neighbors(controller, owned[3].position)
    {
        return false;
    }
    let Some(payer) = RegisteredPayer::prepare(&request.payer, request.slot) else {
        return false;
    };
    if content::block_owner(owned[0].expected.state.to_block()) == Some(payer.owner) {
        return false;
    }
    // The host, not the consumer, chooses the registered after-image of its
    // exact plain blank. Cells compares this same preimage inside the saved
    // player/world fence; the ordinary result planner owns give versus drop.
    let Some(debit) = payer.plan() else {
        return false;
    };
    owned.push(debit);
    player_transactions::transfer_player_bucket(
        world,
        player,
        &ItemStack::new(1, filled),
        &PlayerEnd::PlayerBucket { carried: false },
        MenuTarget::Cells(&owned),
    )
}

/// One physical provider supplies the blank and fluid from a single saved image.
pub(super) unsafe extern "C" fn fill_joint(
    raw: WorldRef,
    actor: EntityRef,
    request: *const abi::PlayerJointBucketProviderEdit,
) -> bool {
    // SAFETY: the caller lends its world, actor and complete descriptor synchronously.
    let (Some(world), Some(player), Some(request)) = (unsafe {
        (
            content::world(raw),
            content::entity(actor).and_then(EntityBase::get_player),
            request.as_ref(),
        )
    }) else {
        return false;
    };
    let provider = &request.provider;
    let max_owned = abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - request.guards.len() - 1;
    if !content::in_world_tick(raw)
        || !std::ptr::eq(world, player.world().as_ref())
        || !matches!(
            player.gamemode.load(),
            GameMode::Survival | GameMode::Adventure
        )
        || request.cells.is_null()
        || !(1..=max_owned).contains(&request.cell_count)
        || request.slot >= abi::MAX_CONTAINER_PAGE_SLOTS
        || provider.insert
        || provider.components.len != 0
        || request.owned_amount == 0
        || provider.amount == 0
        || provider.amount.checked_add(request.owned_amount) != Some(1_000)
        || provider.fluid.ptr.is_null()
        || !(1..=1024).contains(&provider.fluid.len)
    {
        return false;
    }
    // SAFETY: borrowed cell span and fluid identifier are checked above.
    let (Some(filled), Some(owned)) = (unsafe {
        (
            content::filled_source_bucket(provider.fluid.str()),
            participants(
                raw,
                &request.guards,
                std::slice::from_raw_parts(request.cells, request.cell_count),
            ),
        )
    }) else {
        return false;
    };
    let position = content::block_pos(provider.position);
    if super::linked::provider_contact(provider.position, provider.face) != Some(owned[2].position)
        || !player.can_interact_with_block_at(&owned[0].position, 1.0)
        || owned.iter().any(|cell| cell.position == position)
    {
        return false;
    }
    let Some(payer) = RegisteredPayer::prepare(
        &abi::ItemCapacityWitness {
            world: raw,
            position: provider.position,
            face: provider.face,
            state: provider.state,
            incarnation: provider.incarnation,
            expected: provider.expected,
        },
        request.slot,
    ) else {
        return false;
    };
    let owner = payer.owner;
    if content::block_owner(owned[0].expected.state.to_block()) == Some(owner) {
        return false;
    }
    // SAFETY: raw and provider are synchronous, with the caller's exact descriptor.
    let Some(staged) = (unsafe { crate::fluid_world::plan_joint_cell(raw, world, provider) }) else {
        return false;
    };
    let Some(joint) = payer.plan_after(staged) else {
        return false;
    };
    if !player.can_interact_with_block_at(&owned[0].position, 1.0) {
        return false;
    }
    player_transactions::transfer_player_bucket(
        world,
        player,
        &ItemStack::new(1, filled),
        &PlayerEnd::PlayerBucket { carried: false },
        MenuTarget::LinkedProvider {
            owned: &owned,
            group: live_provider::ProviderGroup {
                owner,
                cells: vec![joint],
                archive: None,
            },
        },
    )
}

/// Continue the selected native or owned payer on a full measured network strike.
pub(super) unsafe extern "C" fn fill_network(
    raw: WorldRef,
    actor: EntityRef,
    request: *const abi::PlayerNetworkBucketProviderEdit,
) -> bool {
    // SAFETY: the caller lends its world, actor and complete descriptor synchronously.
    let (Some(world), Some(player), Some(request)) = (unsafe {
        (
            content::world(raw),
            content::entity(actor).and_then(EntityBase::get_player),
            request.as_ref(),
        )
    }) else {
        return false;
    };
    let provider = &request.provider;
    let has_native = usize::from(!request.native.is_null());
    let guard_count = 3 + has_native;
    let max_owned = abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - guard_count - 1 - has_native;
    if !content::in_world_tick(raw)
        || !std::ptr::eq(world, player.world().as_ref())
        || !matches!(
            player.gamemode.load(),
            GameMode::Survival | GameMode::Adventure
        )
        || request.guards.is_null()
        || request.guard_count != guard_count
        || request.cells.is_null()
        || !(1..=max_owned).contains(&request.cell_count)
        || provider.insert
        || provider.components.len != 0
        || request.owned_amount == 0
        || provider.amount == 0
        || provider.amount.checked_add(request.owned_amount) != Some(1_000)
        || provider.fluid.ptr.is_null()
        || !(1..=1024).contains(&provider.fluid.len)
    {
        return false;
    }
    // SAFETY: all spans are bounded and borrowed for this synchronous front action.
    let (Some(filled), Some(owned), native) = (unsafe {
        (
            content::filled_source_bucket(provider.fluid.str()),
            participants(
                raw,
                std::slice::from_raw_parts(request.guards, guard_count),
                std::slice::from_raw_parts(request.cells, request.cell_count),
            ),
            request.native.as_ref(),
        )
    }) else {
        return false;
    };
    if super::linked::provider_contact(provider.position, provider.face) != Some(owned[2].position)
        || !player.can_interact_with_block_at(&owned[0].position, 1.0)
    {
        return false;
    }
    let debit = if let Some(slot) = native {
        let Some(debit) = native_payer(world, slot, &owned) else {
            return false;
        };
        Some(debit)
    } else {
        None
    };
    let consumer = content::block_owner(owned[0].expected.state.to_block());
    let end = PlayerEnd::PlayerBucket { carried: false };
    let filled = ItemStack::new(1, filled);
    live_provider::settle_linked(
        raw,
        world,
        provider,
        owned.len() + has_native,
        |mut group| {
            let [tank] = group.cells.as_slice() else {
                return false;
            };
            if consumer == Some(group.owner)
                || group.archive.is_some()
                || owned.iter().any(|cell| cell.position == tank.position)
                || debit
                    .as_ref()
                    .is_some_and(|slot| content::block_pos(slot.position) == tank.position)
            {
                return false;
            }
            let target = if let Some(slot) = &debit {
                group.cells.extend_from_slice(&owned);
                MenuTarget::Bucket(slot, &group.cells)
            } else {
                return player_transactions::transfer_player_bucket(
                    world,
                    player,
                    &filled,
                    &end,
                    MenuTarget::LinkedProvider {
                        owned: &owned,
                        group,
                    },
                );
            };
            player_transactions::transfer_player_bucket(world, player, &filled, &end, target)
        },
    )
}

fn native_payer(
    world: &World,
    slot: &abi::LinkedItemSlot,
    owned: &[ContentEntitySettlement],
) -> Option<NativeMenuTransfer> {
    let pos = content::block_pos(slot.position);
    let state = world.get_block_state_id_if_loaded(&pos)?;
    let block = state.to_block();
    if !state.is_vanilla()
        || state.as_u32() != slot.state
        // A native compound requires an additional physical cell; it is not this payer.
        || block.id == Block::CHEST.id
        || block.id == Block::TRAPPED_CHEST.id
        || super::linked::provider_contact(slot.position, slot.face) != Some(owned[3].position)
        || owned.iter().any(|cell| cell.position == pos)
    {
        return None;
    }
    bucket_source(slot, owned, PlayerEnd::PlayerBucket { carried: false })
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

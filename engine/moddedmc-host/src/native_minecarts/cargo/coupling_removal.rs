//! Exact paid ordinary-cart link retirement in the actual native destruction path.
use std::{cell::Cell, ptr};

use moddedmc_api::abi::{self, Reg, WorldRef, code};
use pumpkin_core::{
    entity::{
        EntityBase,
        vehicle::minecart::{AbstractMinecart, MinecartType},
    },
    world::World,
};
use pumpkin_data::{item::Item, item_stack::ItemStack};
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use uuid::Uuid;

use super::{OWNERS, Registration};
use crate::{
    block_output, content, lock, native,
    saved_data::{self, TransferOutcome},
};

type Removal = (WorldRef, Uuid, usize);
thread_local! {
    static REMOVING: Cell<Option<Removal>> = const { Cell::new(None) };
}

pub unsafe extern "C" fn stage(
    raw: Reg,
    archive: u64,
    release: abi::NativeCartPreDestroyFn,
) -> i32 {
    // Only one ordinary link destruction owner may be installed. Cargo
    // marker owners and other existing click handlers are unaffected.
    if OWNERS.snapshot().is_some_and(|owners| {
        owners.iter().any(|owner| {
            owner
                .click
                .as_ref()
                .is_some_and(|click| click.removal.is_some())
        })
    }) {
        return code::DUPLICATE_ID;
    }
    // SAFETY: the real startup registration is borrowed by this call.
    let staging = unsafe { native::staging(raw) };
    let Some(click) = staging
        .native_cart_cargo
        .as_mut()
        .and_then(|owner| owner.click.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if click.archive != archive {
        return code::INVALID_DEFINITION;
    }
    if click.removal.is_some() {
        return code::DUPLICATE_ID;
    }
    click.removal = Some(release);
    code::OK
}

fn native_variant_absent(cart: &AbstractMinecart) -> bool {
    cart.get_entity()
        .get_custom_data(super::super::DATA_NAMESPACE, super::super::VARIANT_KEY)
        .is_none()
}

fn live_ordinary(world: &World, cart: &AbstractMinecart, owners: &[Registration]) -> bool {
    let actor = cart.get_entity();
    native_variant_absent(cart)
        && actor.is_alive()
        && !actor.is_removed()
        && !actor.has_vehicle()
        && ptr::eq(world, actor.world.load().as_ref())
        && world.level.is_chunk_loaded(&actor.chunk_pos.load())
        && world
            .get_entity_by_uuid(actor.entity_uuid)
            .is_some_and(|registered| ptr::eq(registered.get_entity(), actor))
        && {
            let markers = lock(actor.custom_data());
            owners
                .iter()
                .all(|owner| !markers.child_tags.contains_key(owner.marker.as_str()))
        }
}

pub(super) fn before_destroy(
    cart: &AbstractMinecart,
    world: &World,
    owners: &[Registration],
) -> bool {
    // The shipped native caller admits Rideable destruction. Other registered
    // logical variants and existing mounted cargo keep their prior path.
    if cart.minecart_type() != MinecartType::Rideable || !native_variant_absent(cart) {
        return true;
    }
    let mut handlers = owners.iter().filter_map(|owner| {
        owner
            .click
            .as_ref()?
            .removal
            .map(|release| (owner, release))
    });
    let Some((owner, release)) = handlers.next() else {
        return true;
    };
    // Defensive startup ambiguity or an unverified source must never make all
    // ordinary carts unbreakable. No new coupling settlement is attempted.
    if handlers.next().is_some() || !live_ordinary(world, cart, owners) {
        return true;
    }
    let raw = ptr::from_ref(world).cast();
    let base: &dyn EntityBase = cart;
    REMOVING.with(|active| {
        let previous = active.replace(Some((raw, cart.get_entity().entity_uuid, owner.owner)));
        // SAFETY: native destruction lends the exact live actor and world.
        let released = unsafe { release(raw, (&raw const base).cast()) };
        active.set(previous);
        released
    })
}

fn midpoint(world: &World, a: Vector3<f64>, b: Vector3<f64>) -> Option<Vector3<f64>> {
    let at = Vector3::new(
        f64::midpoint(a.x, b.x),
        f64::midpoint(a.y, b.y),
        f64::midpoint(a.z, b.z),
    );
    if ![at.x, at.y, at.z].into_iter().all(f64::is_finite) {
        return None;
    }
    let block = BlockPos::floored_v(at);
    (world.is_in_build_limit(block)
        && world.level.is_chunk_loaded(&block.chunk_position())
        && lock(&world.worldborder).contains_block(block.0.x, block.0.z))
    .then_some(at)
}

fn settle_exact(
    raw: WorldRef,
    world: &World,
    cart: &AbstractMinecart,
    peers: &[[u8; 16]],
    plan: &abi::NativeCartCouplingRemoval,
) -> Option<u8> {
    let owners = OWNERS.snapshot()?;
    let owner = owners.iter().find(|owner| {
        owner
            .click
            .as_ref()
            .is_some_and(|click| click.archive == plan.archive && click.removal.is_some())
    })?;
    let click = owner.click.as_ref()?;
    let actor = cart.get_entity();
    if !REMOVING.with(|active| active.get() == Some((raw, actor.entity_uuid, owner.owner)))
        || peers
            .iter()
            .any(|peer| Uuid::from_bytes(*peer) == actor.entity_uuid)
        || (peers.len() == 2 && peers[0] == peers[1])
        || saved_data::external_checkpoint().is_some()
    {
        return None;
    }

    // The gate pins entity lifecycle; exclusive mutation witnesses pin each
    // admitted physical endpoint. A busy live participant is a retry, not absent.
    let server = world.server.upgrade()?;
    let _gate = world.try_entity_checkpoint()?;
    let _mutation = actor.try_checkpoint_mutation()?;
    if cart.minecart_type() != MinecartType::Rideable || !live_ordinary(world, cart, &owners) {
        return None;
    }
    let neighbors = peers
        .iter()
        .enumerate()
        .filter_map(|(index, peer)| {
            world
                .get_entity_by_uuid(Uuid::from_bytes(*peer))
                .map(|actor| (index, actor))
        })
        .collect::<Vec<_>>();
    let mut guards = Vec::with_capacity(neighbors.len());
    let mut positions = Vec::with_capacity(neighbors.len());
    let mut mask = 0u8;
    let from = actor.pos.load();
    for (index, neighbor) in &neighbors {
        let Some(peer) = neighbor.cast_any().downcast_ref::<AbstractMinecart>() else {
            continue;
        };
        // The released absent-neighbor branch skips its refund. A marked or
        // registered logical peer is also outside this ordinary-link suffix.
        if !live_ordinary(world, peer, &owners) {
            continue;
        }
        let mutation = peer.get_entity().try_checkpoint_mutation()?;
        if !live_ordinary(world, peer, &owners) {
            continue;
        }
        let Some(position) = midpoint(world, from, peer.get_entity().pos.load()) else {
            continue;
        };
        guards.push(mutation);
        positions.push(position);
        mask |= 1u8 << *index;
    }
    // Keep unsupported relationships exactly as before; they receive no new
    // output. The actual native destruction remains admissible.
    if mask == 0 {
        return Some(0);
    }
    let item = Item::from_registry_key(&click.tools[0])?;
    if item == &Item::AIR || !content::owns_content_item(owner.owner, item.id) {
        return None;
    }
    let replacement = plan.replacements[usize::from(mask) - 1];
    if replacement.len == 0 {
        return None;
    }
    let archive = abi::OutputArchiveEdit {
        key: plan.archive,
        expected_present: true,
        expected: plan.expected,
        replacement,
    };
    commit_refunds(world, &server, positions, item, &archive)?;
    drop(guards);
    Some(mask)
}

fn commit_refunds(
    world: &World,
    server: &pumpkin_core::server::Server,
    positions: Vec<Vector3<f64>>,
    item: &'static Item,
    archive: &abi::OutputArchiveEdit,
) -> Option<()> {
    let edit = block_output::archive_edit(archive)?;
    let plans = block_output::plan_ground_items(
        world,
        positions.len(),
        positions
            .into_iter()
            .map(|position| Some((position, ItemStack::new(1, item)))),
    )?;
    let ids = plans
        .iter()
        .map(crate::menu_checkpoint::DropPlan::id)
        .collect::<Option<Vec<_>>>()?;
    let transfer = block_output::archive_drop_batch_transfer(edit, &plans)?;
    let mut storage = block_output::OutputAbsence {
        server,
        world,
        ids: &ids,
    };
    // The existing journal retires the selected exact graph and owns all midpoint publications.
    match saved_data::commit_persisted_archive_transfer(
        &saved_data::world_save_path(world),
        &transfer,
        &mut storage,
    ) {
        TransferOutcome::Rejected(_) => None,
        TransferOutcome::Applied => Some(()),
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("ordinary coupling refund requires recovery")
        }
    }
}

pub unsafe extern "C" fn settle(
    raw: WorldRef,
    cart: abi::EntityRef,
    plan: *const abi::NativeCartCouplingRemoval,
) -> u8 {
    // SAFETY: the actual world, cart and request descriptor are borrowed.
    let (Some(world), Some(cart), Some(plan)) = (unsafe {
        (
            content::world(raw),
            content::entity(cart)
                .and_then(|base| base.cast_any().downcast_ref::<AbstractMinecart>()),
            plan.as_ref(),
        )
    }) else {
        return 0;
    };
    if !(1..=2).contains(&plan.count)
        || plan.peers.is_null()
        || plan.expected.len == 0
        || plan.expected.len > abi::MAX_SAVED_DATA_BYTES
        || plan.expected.ptr.is_null()
    {
        return 0;
    }
    // SAFETY: count is bounded and the exact UUID array is borrowed for the call.
    let peers = unsafe { std::slice::from_raw_parts(plan.peers, plan.count) };
    settle_exact(raw, world, cart, peers, plan).map_or(0, |mask| mask + 1)
}

//! Guarded existing actor-item return and paid-output settlement entry points.

use super::{
    Edit, Entity, EntityBase, EntityRef, Image, InteractionEntity, ItemStack, MenuSave, NbtTag,
    PayloadKind, Player, Str, TransferEdit, World, WorldRef, abi, durable_actor_compare,
    give_split, managed_mob, parse_stack, payload_tag, publication, saved_data, sync_give,
};

pub(super) unsafe extern "C" fn settle_actor_item(
    raw: WorldRef,
    raw_actor: EntityRef,
    uuid: *const [u8; 16],
    raw_recipient: EntityRef,
    source: Str,
    payload: *const abi::ActorPayloadEdit,
) -> bool {
    // SAFETY: both the source handles and payload are borrowed for this call.
    let (Some((world, actor)), Some(payload)) =
        (unsafe { (actor_item_source(raw, raw_actor, uuid), payload.as_ref()) })
    else {
        return false;
    };
    let (Some(before), Some(after), Some(stack)) = (
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
        parse_stack(source),
    ) else {
        return false;
    };
    if before == after || payload.expected.len == 0 || stack.is_empty() {
        return false;
    }
    if raw_recipient.is_null() {
        return commit_actor_item_return(world, actor, (before, after), &stack, None).is_some();
    }
    // SAFETY: this is the non-null borrowed recipient supplied by the mod.
    let Some(player) =
        (unsafe { crate::content::entity(raw_recipient) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref())
        || player.get_entity().is_removed()
        || !player.get_entity().is_alive()
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            commit_actor_item_return(world, actor, (before, after), &stack, Some((player, save)))
        });
    sync_give(player, result)
}

pub(super) unsafe fn actor_item_source<'a>(
    raw: WorldRef,
    raw_actor: EntityRef,
    raw_uuid: *const [u8; 16],
) -> Option<(&'a World, &'a Entity)> {
    // SAFETY: the caller lends the world, native actor and UUID through its operation.
    let (world, actor, uuid) = unsafe {
        (
            crate::content::world(raw)?,
            crate::content::entity(raw_actor)?
                .cast_any()
                .downcast_ref::<InteractionEntity>()?,
            raw_uuid.as_ref()?,
        )
    };
    let actor = &actor.entity;
    (*uuid != [0; 16]
        && actor.entity_uuid.as_bytes() == uuid
        && !actor.is_removed()
        && std::ptr::eq(world, actor.world.load().as_ref())
        && saved_data::external_checkpoint().is_none())
    .then_some((world, actor))
}

pub(super) unsafe extern "C" fn retire_actor_to_ground(
    raw: WorldRef,
    actor: EntityRef,
    uuid: *const [u8; 16],
    expected: Str,
    sources: *const Str,
    count: usize,
) -> bool {
    if expected.len == 0
        || expected.len > abi::MAX_ENTITY_DATA_BYTES
        || expected.ptr.is_null()
        || !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&count)
        || sources.is_null()
    {
        return false;
    }
    // SAFETY: the source handles and bounded stack array are borrowed for this call.
    let Some((world, actor)) = (unsafe { actor_item_source(raw, actor, uuid) }) else {
        return false;
    };
    // SAFETY: the bounded payload and source descriptors are borrowed for this call.
    let (expected, sources) =
        unsafe { (expected.bytes(), std::slice::from_raw_parts(sources, count)) };
    let stacks = sources
        .iter()
        .map(|source| {
            if source.len == 0 || source.len > abi::MAX_STACK_BYTES || source.ptr.is_null() {
                return None;
            }
            // SAFETY: the source's borrowed length and pointer were just validated.
            Some(unsafe { source.bytes() }.to_vec())
        })
        .collect::<Option<Vec<_>>>();
    stacks.is_some_and(|stacks| {
        crate::entities::journal_actor_item_drops(world, actor, expected, stacks)
    })
}

fn actor_return_publication(
    world: &World,
    at: abi::Vec3,
    stack: ItemStack,
) -> Option<TransferEdit> {
    publication(&crate::stacks::ordinary_item_publication(world, at, stack)?)
}

fn commit_actor_item_return(
    world: &World,
    actor: &Entity,
    payload: (NbtTag, NbtTag),
    stack: &ItemStack,
    recipient: Option<(&Player, &MenuSave<'_>)>,
) -> Option<Vec<Edit>> {
    let (player, save, edits, remaining) = if let Some((player, save)) = recipient {
        let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
        let (edits, remaining) = give_split(&image, stack)?;
        (Some(player), Some(save), edits, remaining)
    } else {
        (None, None, Vec::new(), stack.item_count)
    };
    let output = if remaining == 0 {
        Vec::new()
    } else {
        let at = actor.pos.load();
        vec![actor_return_publication(
            world,
            abi::Vec3([at.x, at.y, at.z]),
            stack.copy_with_count(remaining),
        )?]
    };
    durable_actor_compare(
        world,
        actor,
        PayloadKind::Actor,
        player,
        &edits,
        Some(payload),
        Vec::new(),
        save,
        None,
        None,
        output,
    )?;
    Some(edits)
}

/// Settlement of a previously paid live-mob output; no inventory or mod archive participant.
pub unsafe extern "C" fn drop_paid_mob_stack(
    raw: WorldRef,
    raw_mob: EntityRef,
    uuid: *const [u8; 16],
    raw_payload: *const abi::ActorPayloadEdit,
    source: Str,
    height: f32,
) -> bool {
    if !(0.0..=4.0).contains(&height) || saved_data::external_checkpoint().is_some() {
        return false;
    }
    // SAFETY: the caller borrows the world, mob, UUID and edit for this operation.
    let (Some(world), Some(mob), Some(uuid), Some(payload)) = (unsafe {
        (
            crate::content::world(raw),
            crate::content::entity(raw_mob),
            uuid.as_ref(),
            raw_payload.as_ref(),
        )
    }) else {
        return false;
    };
    let actor = mob.get_entity();
    let (Some(kind), Some(living), Some(before), Some(after)) = (
        crate::mobs::registered_kind(mob),
        mob.get_living_entity(),
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
    ) else {
        return false;
    };
    if actor.entity_uuid.as_bytes() != uuid || before == after || payload.expected.len == 0 {
        return false;
    }
    let pos = actor.pos.load();
    let guard = managed_mob::Admission::new(kind, living, pos);
    let mut at = pos;
    at.y += f64::from(height);
    let Some(output) = crate::block_output::ground_drop_plans(world, at, &[source])
        .and_then(|mut plans| plans.pop())
        .and_then(|plan| publication(&plan))
    else {
        return false;
    };
    durable_actor_compare(
        world,
        actor,
        PayloadKind::ManagedMob(guard),
        None,
        &[],
        Some((before, after)),
        Vec::new(),
        None,
        None,
        None,
        vec![output],
    )
    .is_some()
}

//! Non-destructive capture of the actual native record during an owned item click.

use std::ptr;

use moddedmc_api::abi::{self, Str};
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    plugin::api::events::entity::{entity_spawn::EntitySpawnEvent, item_spawn::ItemSpawnEvent},
    world::World,
};
use pumpkin_data::{
    data_component_impl::CustomDataImpl, entity::EntityType, item_stack::ItemStack,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use uuid::Uuid;

use crate::{
    content::LivingSnapshotFields,
    interaction::TransactionHand,
    menu_checkpoint::{
        self, DropPlan,
        transfer::{Edit as TransferEdit, player::PlayerStorage},
    },
    saved_data,
};

use super::{
    Image, PublicationStorage, commit_actor_decision, direct_player_checkpoint,
    plan_ordinary_hand_exchange, player_spawn_transfer, prepare, publication, same, sync_give,
};

const MAX_CAPTURE_DEPTH: usize = 64;

fn charge(budget: &mut usize, amount: usize) -> Option<()> {
    *budget = budget.checked_sub(amount)?;
    Some(())
}

fn bound_compound(record: &NbtCompound, depth: usize, budget: &mut usize) -> Option<()> {
    if depth > MAX_CAPTURE_DEPTH {
        return None;
    }
    charge(budget, 8)?;
    for (key, value) in &record.child_tags {
        // A conservative bound covers Java modified UTF-8 and named-tag headers.
        charge(budget, key.len().checked_mul(3)?.checked_add(8)?)?;
        bound_tag(value, depth + 1, budget)?;
    }
    Some(())
}

fn bound_tag(value: &NbtTag, depth: usize, budget: &mut usize) -> Option<()> {
    if depth > MAX_CAPTURE_DEPTH {
        return None;
    }
    charge(budget, 16)?;
    match value {
        NbtTag::String(text) => charge(budget, text.len().checked_mul(3)?),
        NbtTag::ByteArray(values) => charge(budget, values.len()),
        NbtTag::IntArray(values) => charge(budget, values.len().checked_mul(4)?),
        NbtTag::LongArray(values) => charge(budget, values.len().checked_mul(8)?),
        NbtTag::Compound(record) => bound_compound(record, depth, budget),
        NbtTag::List(values) => {
            for child in values {
                bound_tag(child, depth + 1, budget)?;
            }
            Some(())
        }
        NbtTag::End
        | NbtTag::Byte(_)
        | NbtTag::Short(_)
        | NbtTag::Int(_)
        | NbtTag::Long(_)
        | NbtTag::Float(_)
        | NbtTag::Double(_) => Some(()),
    }
}

fn bounded_record(record: &NbtCompound) -> bool {
    let mut budget = abi::MAX_STACK_BYTES;
    bound_compound(record, 0, &mut budget).is_some()
}

fn canonical_stack(stack: &ItemStack) -> Option<ItemStack> {
    let nbt = stack.to_nbt()?;
    if !bounded_record(&nbt) {
        return None;
    }
    let bytes = Nbt::from(nbt).write_canonical();
    crate::stacks::read_exact_stack(Str::new(&bytes))
}

fn returned_card(
    before: &ItemStack,
    uuid: Uuid,
    record: NbtCompound,
    fields: &LivingSnapshotFields,
) -> Option<ItemStack> {
    if record.get_uuid("UUID") != Some(uuid) || !bounded_record(&record) {
        return None;
    }
    let mut output = before.copy_with_count(1);
    let mut custom = output
        .get_data_component::<CustomDataImpl>()
        .map_or_else(NbtCompound::new, |data| data.data.clone());
    custom.put_uuid(&fields.uuid, uuid);
    custom.put_compound(&fields.record, record);
    if !bounded_record(&custom) {
        return None;
    }
    output.set_data_component(CustomDataImpl::new(custom));
    canonical_stack(&output).filter(|roundtrip| same(&output, roundtrip))
}

fn capture_record(target: &dyn EntityBase) -> Option<NbtCompound> {
    let actor = target.get_entity();
    let mut record = NbtCompound::new();
    if target.get_player().is_some() {
        // The released item never copies the full saved data of a player.
        record.put_string("id", "minecraft:player".into());
        record.put_uuid("UUID", actor.entity_uuid);
    } else {
        target.write_nbt(&mut record);
        if let Some(kind) = crate::mobs::registered_kind(target) {
            if crate::mobs::selector_kind(actor) != Some(kind) {
                return None;
            }
            // Keep the native image; only identify the actual logical root type.
            record.put_string("id", kind.into());
        } else if let Some(kind) = target.named_entity_type() {
            record.put_string("id", kind.into());
        }
        record.get_string("id")?;
        if record.get_uuid("UUID") != Some(actor.entity_uuid) {
            return None;
        }
    }
    bounded_record(&record).then_some(record)
}

fn admitted(world: &World, player: &Player, target: &dyn EntityBase) -> bool {
    let actor = target.get_entity();
    let source = player.get_entity();
    !ptr::eq(source, actor)
        && !player.is_spectator()
        && player.living_entity.is_alive()
        && !source.is_removed()
        && !actor.is_removed()
        && actor.entity_type != &EntityType::ARMOR_STAND
        && target
            .get_living_entity()
            .is_some_and(pumpkin_core::entity::living::LivingEntity::is_alive)
        && actor.get_vehicle().is_none()
        && !actor.has_passengers()
        && ptr::eq(world, player.world().as_ref())
        && ptr::eq(world, actor.world.load().as_ref())
        && world
            .get_entity_by_id(source.entity_id)
            .is_some_and(|live| ptr::eq(live.get_entity(), source))
        && world
            .get_entity_by_id(actor.entity_id)
            .is_some_and(|live| ptr::eq(live.get_entity(), actor))
        && player.can_interact_with_entity(target, 1.0)
}

fn capture_overflow(world: &World, player: &Player, stack: ItemStack) -> Option<TransferEdit> {
    let server = world.server.upgrade()?;
    if stack.is_empty()
        || stack.item_count != 1
        || stack.get_max_stack_size() != 1
        || server.plugin_manager.has_handlers::<EntitySpawnEvent>()
        || server.plugin_manager.has_handlers::<ItemSpawnEvent>()
        || !ptr::eq(world, player.world().as_ref())
    {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(world)?;
    let entity = player.prepare_drop_entity(Uuid::new_v4(), stack);
    // This returned capture has the released immediate pickup and thrower.
    entity.set_pickup_delay(0);
    entity.set_thrower(player.get_entity().entity_uuid);
    let mut record = NbtCompound::new();
    entity.write_nbt(&mut record);
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    publication(&DropPlan { dimension, record })
}

fn settle_capture(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    before: &ItemStack,
    hand: TransactionHand,
    fields: &LivingSnapshotFields,
) -> Option<Vec<super::Edit>> {
    let server = world.server.upgrade()?;
    if server.player_data_storage.save_root()
        != Some(world.level.level_folder.root_folder.as_path())
        || saved_data::external_checkpoint().is_some()
    {
        return None;
    }
    let actor = target.get_entity();
    let player_actor = player.get_entity();
    if ptr::eq(actor, player_actor) {
        return None;
    }
    server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let _gate = world.try_entity_checkpoint()?;
            // Both actual participants stay indexed and current. Never block on
            // participant locks while holding the lifecycle and save fences.
            let (first, second) = if player_actor.entity_uuid < actor.entity_uuid {
                (player_actor, actor)
            } else {
                (actor, player_actor)
            };
            let _first = first.try_checkpoint_mutation()?;
            let _second = second.try_checkpoint_mutation()?;
            if !admitted(world, player, target) || !hand.matches(player, hand.slot, before) {
                return None;
            }
            let mut image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let record = capture_record(target)?;
            let output = returned_card(before, actor.entity_uuid, record, fields)?;
            // The released capture debits even in Creative; insertion happens
            // after debit, and may return into an earlier empty main slot.
            let (edits, remaining) =
                plan_ordinary_hand_exchange(&mut image, hand.slot, before, &output, false)?;
            let publications = match remaining {
                0 => Vec::new(),
                1 => vec![capture_overflow(world, player, output)?],
                _ => return None,
            };
            let prepared = prepare(player.inventory(), &edits)?;
            let path = saved_data::world_save_path(world);
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, &prepared, save, &edits, path.clone())?;
            let persisted = server
                .player_data_storage
                .save_menu_preimage(
                    &checkpoint.player,
                    checkpoint.before_order,
                    checkpoint.before_nbt,
                )
                .ok()?;
            if Image::from_nbt(checkpoint.player, &persisted)?.encode()? != checkpoint.before {
                return None;
            }
            // Observation is not a target edit: the durable decision contains only
            // the player's exact slots and the optional real loose card.
            let transfer = player_spawn_transfer(
                checkpoint.player,
                checkpoint.before,
                checkpoint.after,
                publications,
            );
            let mut storage = PlayerStorage(&server.player_data_storage);
            let mut storage = PublicationStorage {
                world,
                server: &server,
                edits: &transfer.edits,
                inner: &mut storage,
            };
            commit_actor_decision(&path, &transfer, &mut storage)?;
            player.menu_checkpoint.store(metadata);
            prepared.commit(&edits);
            for edit in &edits {
                hand.mirror(edit.slot, &edit.replacement);
            }
            Some(edits)
        })
}

pub fn bind(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    before: &ItemStack,
    hand: TransactionHand,
    fields: &LivingSnapshotFields,
) -> bool {
    if before.is_empty()
        || before.item_count != 1
        || before.get_max_stack_size() != 1
        || !canonical_stack(before).is_some_and(|roundtrip| same(before, &roundtrip))
    {
        return false;
    }
    let result = settle_capture(world, player, target, before, hand, fields);
    sync_give(player, result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn complete_native_capture_and_existing_item_mark_are_preserved() -> Result<(), &'static str> {
        let uuid = Uuid::new_v4();
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", uuid);
        record.put_string("id", "minecraft:cow".into());
        record.put_float("Health", 10.0);
        record.put_string("variant", "minecraft:warm".into());
        let mut actual_nested = NbtCompound::new();
        actual_nested.put_int("NativeWitness", 77);
        record.put_compound("data", actual_nested);
        let mut before = ItemStack::new(1, &Item::DIAMOND_SWORD);
        let mut custom = NbtCompound::new();
        custom.put_int("ItemWitness", 20490);
        before.set_data_component(CustomDataImpl::new(custom.clone()));
        let fields = LivingSnapshotFields {
            uuid: "BoundEntityUUID".into(),
            record: "BoundEntityTag".into(),
        };
        let filled =
            returned_card(&before, uuid, record.clone(), &fields).ok_or("complete native card")?;
        let captured = filled
            .get_data_component::<CustomDataImpl>()
            .ok_or("actual custom compound")?;
        assert_eq!(captured.data.get_int("ItemWitness"), Some(20490));
        assert_eq!(captured.data.get_uuid("BoundEntityUUID"), Some(uuid));
        assert_eq!(captured.data.get_compound("BoundEntityTag"), Some(&record));
        assert_eq!(filled.item, before.item);
        assert_eq!(filled.item_count, 1);
        assert_eq!(
            before
                .get_data_component::<CustomDataImpl>()
                .map(|data| &data.data),
            Some(&custom)
        );
        Ok(())
    }

    #[test]
    fn oversized_or_overdeep_native_records_are_refused_not_truncated() {
        let mut huge = NbtCompound::new();
        huge.put(
            "large",
            NbtTag::ByteArray(vec![0; abi::MAX_STACK_BYTES].into_boxed_slice()),
        );
        assert!(!bounded_record(&huge));
        let mut nested = NbtCompound::new();
        for _ in 0..=MAX_CAPTURE_DEPTH {
            let mut outer = NbtCompound::new();
            outer.put_compound("next", nested);
            nested = outer;
        }
        assert!(!bounded_record(&nested));
    }
}

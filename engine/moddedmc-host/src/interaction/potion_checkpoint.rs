//! Journal vanilla consumption with the exact source record.
use crate::{
    block_output::archive_edit,
    content,
    menu_checkpoint::{
        self, DropPlan,
        transfer::{
            Edit, ReplayError, Storage, Target, Transfer,
            block::{ConsumableSource, ContentEntitySettlement, decode_participant, wait},
            entity::{self, LiveEntityStorage},
            player::{
                PlayerStorage, consumption_image, potion_image, vitals_image, write_potion_image,
            },
        },
    },
    saved_data::{self, TransferOutcome},
};
use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::{
    entity::{
        EntityBase,
        interaction::InteractionEntity,
        living::{ConsumptionFeedback, LivingEntity},
        mob::zombie::zombie_villager::ZombieVillagerEntity,
        projectile::splash_potion::SplashPotionEntity,
        r#type::load_entity_from_nbt,
    },
    item::potion::PotionContents,
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::{
    data_component_impl::FoodImpl, effect::StatusEffect, item::Item, item_stack::ItemStack,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::vector3::Vector3;
use uuid::Uuid;

enum Source {
    Archive(Option<Edit>),
    Placed(ConsumableSource),
}

pub unsafe extern "C" fn finish(
    raw_world: WorldRef,
    raw: EntityRef,
    stack: Str,
    creative: bool,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: this entry point forwards the original call's borrowed inputs.
    unsafe { finish_inner(raw_world, raw, stack, creative, archive, true) }
}

pub unsafe extern "C" fn finish_consumable(
    raw_world: WorldRef,
    raw: EntityRef,
    stack: Str,
    creative: bool,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: this entry point forwards the original call's borrowed inputs.
    unsafe { finish_inner(raw_world, raw, stack, creative, archive, false) }
}

pub unsafe extern "C" fn finish_placed(
    raw_world: WorldRef,
    raw: EntityRef,
    stack: Str,
    source: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: v1 supplies a single descriptor and accounts for its own remainder.
    unsafe { finish_placed_cells(raw_world, raw, stack, source, 1, false) }
}

pub unsafe extern "C" fn finish_placed_cells(
    raw_world: WorldRef,
    raw: EntityRef,
    stack: Str,
    source: *const abi::ContentEntityEdit,
    count: usize,
    return_food_container: bool,
) -> bool {
    // SAFETY: forward the same borrowed source descriptors.
    unsafe {
        finish_placed_source(
            raw_world,
            raw,
            stack,
            source,
            count,
            None,
            return_food_container,
        )
    }
}

pub unsafe extern "C" fn finish_placed_archive_cells(
    raw_world: WorldRef,
    raw: EntityRef,
    stack: Str,
    source: *const abi::ContentEntityEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
    return_food_container: bool,
) -> bool {
    // SAFETY: the archive descriptor belongs to the caller through this call.
    let Some(archive) = (unsafe { archive.as_ref() }) else {
        return false;
    };
    // SAFETY: forward the same borrowed source descriptors.
    unsafe {
        finish_placed_source(
            raw_world,
            raw,
            stack,
            source,
            count,
            Some(archive),
            return_food_container,
        )
    }
}

fn guarded_archive(
    world: WorldRef,
    source: &[ContentEntitySettlement],
    archive: &abi::OutputArchiveEdit,
) -> Option<Edit> {
    let owner = content::owner(source.first()?.expected.state)?;
    if !content::in_owned_tick(world, owner)
        || !archive.expected_present
        || archive.expected.len == 0
        || archive.replacement.len == 0
        || source.iter().any(|cell| {
            content::owner(cell.expected.state) != Some(owner)
                || cell.expected.entity.as_ref() != Some(&cell.replacement)
        })
    {
        return None;
    }
    let edit = archive_edit(archive)?;
    let Target::Archive(key) = &edit.target else {
        return None;
    };
    let module = crate::module(owner)?;
    key.split_once(':')
        .is_some_and(|(namespace, _)| namespace == module.id)
        .then_some(edit)
}

unsafe fn finish_placed_source(
    raw_world: WorldRef,
    raw: EntityRef,
    stack: Str,
    source: *const abi::ContentEntityEdit,
    count: usize,
    archive: Option<&abi::OutputArchiveEdit>,
    return_food_container: bool,
) -> bool {
    if !content::in_world_tick(raw_world)
        || saved_data::external_checkpoint().is_some()
        || source.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
    {
        return false;
    }
    // SAFETY: the world, target and count initialized descriptors are borrowed for this call.
    let (Some(world), Some(base), Some(cells), Some(stack)) = (
        unsafe { content::world(raw_world) },
        unsafe { content::entity(raw) },
        unsafe { std::slice::from_raw_parts(source, count) }
            .iter()
            .map(decode_participant)
            .collect::<Option<Vec<_>>>(),
        crate::stacks::read_stack(stack),
    ) else {
        return false;
    };
    let actor = base.get_entity();
    if stack.item_count != 1
        || base
            .get_living_entity()
            .is_none_or(|living| !living.is_alive())
        || actor.is_removed()
        || !std::ptr::eq(world, actor.world.load().as_ref())
    {
        return false;
    }
    let archive = if let Some(archive) = archive {
        let Some(edit) = guarded_archive(raw_world, &cells, archive) else {
            return false;
        };
        Some(edit)
    } else {
        None
    };
    let source = ConsumableSource { cells, archive };
    if let Some(player) = base.get_player() {
        if player.is_creative()
            || player.is_spectator()
            || crate::interaction::has_staged_hand_use(player)
        {
            return false;
        }
        if return_food_container {
            return crate::player_transactions::finish_placed_food(world, player, &stack, source);
        }
    } else if return_food_container {
        return false;
    }
    finish_source(world, base, stack, false, Source::Placed(source), false)
}

pub unsafe extern "C" fn describe(stack: Str, ticks: *mut u32, out: abi::Sink) -> bool {
    let Some((duration, remainder)) = crate::stacks::read_stack(stack).as_ref().and_then(|stack| {
        if stack.item == &Item::SPLASH_POTION && stack.item_count == 1 {
            Some((1, ItemStack::EMPTY.clone()))
        } else {
            LivingEntity::checkpointed_consumable_info(stack)
        }
    }) else {
        return false;
    };
    if ticks.is_null() {
        return false;
    }
    let remainder = remainder
        .to_nbt()
        .map_or_default(|saved| Nbt::from(saved).write_canonical());
    // SAFETY: the caller provides a writable duration output for this call.
    unsafe { ticks.write(duration) };
    // SAFETY: the sink is borrowed and the remainder lives through the call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&remainder)) };
    true
}

unsafe fn finish_inner(
    raw_world: WorldRef,
    raw: EntityRef,
    stack: Str,
    creative: bool,
    archive: *const abi::OutputArchiveEdit,
    potion_only: bool,
) -> bool {
    if stack.len == 0
        || stack.ptr.is_null()
        || !content::in_world_tick(raw_world)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: world, entity and archive descriptor are borrowed for this call.
    let (Some(world), Some(base), Some(archive), Some(stack)) = (
        unsafe { content::world(raw_world) },
        unsafe { content::entity(raw) },
        unsafe { archive.as_ref() },
        crate::stacks::read_stack(stack),
    ) else {
        return false;
    };
    let path = saved_data::world_save_path(world);
    let archive = if creative {
        if !archive.expected_present
            || archive.expected.len == 0
            || archive.expected.len != archive.replacement.len
            || archive.expected.len > abi::MAX_SAVED_DATA_BYTES
            || archive.expected.ptr.is_null()
            || archive.replacement.ptr.is_null()
        {
            return false;
        }
        let Some(key) = saved_data::output_archive_key(archive.key) else {
            return false;
        };
        // SAFETY: both bounded images remain borrowed while the callback runs.
        let (before, after) = unsafe { (archive.expected.bytes(), archive.replacement.bytes()) };
        if before != after
            || saved_data::pickup_archive_image(&path, &key).as_deref() != Some(before)
        {
            return false;
        }
        None
    } else {
        let Some(edit) = archive_edit(archive).filter(|edit| edit.before.is_some()) else {
            return false;
        };
        Some(edit)
    };
    finish_source(
        world,
        base,
        stack,
        creative,
        Source::Archive(archive),
        potion_only,
    )
}

fn finish_source(
    world: &World,
    base: &dyn EntityBase,
    stack: ItemStack,
    creative: bool,
    source: Source,
    potion_only: bool,
) -> bool {
    if !potion_only && stack.item == &Item::SPLASH_POTION {
        return commit_native_use(
            world,
            base,
            stack,
            creative,
            source,
            SplashPotionEntity::fixed_impact_record,
        )
        .is_some();
    }
    if !potion_only
        && stack.item == &Item::GOLDEN_APPLE
        && let Some(villager) = base.cast_any().downcast_ref::<ZombieVillagerEntity>()
    {
        // A registered mob may use this vanilla carrier without being a
        // vanilla zombie villager. Placed automation must not convert it.
        if matches!(&source, Source::Placed(_)) && crate::mobs::registered_kind(base).is_some() {
            return false;
        }
        return villager.can_cure()
            && commit_native_use(
                world,
                base,
                stack,
                creative,
                source,
                |world, target, item| {
                    InteractionEntity::queued_consumption_record(world, target, &item)
                },
            )
            .is_some();
    }
    if !potion_only
        && (needs_native_damage(base, &stack) || LivingEntity::consumable_uses_world(&stack))
    {
        if let (Some(player), Some(food)) =
            (base.get_player(), stack.get_data_component::<FoodImpl>())
            && !player.can_eat(food.can_always_eat)
        {
            return false;
        }
        return commit_native_use(
            world,
            base,
            stack,
            creative,
            source,
            |world, target, item| {
                InteractionEntity::queued_consumption_record(world, target, &item)
            },
        )
        .is_some();
    }
    let Some(feedback) = commit_potion(world, base, &stack, creative, source, potion_only) else {
        return false;
    };
    if let Some(living) = base.get_living_entity() {
        living.publish_consumption_feedback(base, feedback);
        living.notify_checkpointed_potion(base, &stack);
    }
    true
}

fn needs_native_damage(base: &dyn EntityBase, item: &ItemStack) -> bool {
    let Some(living) = base.get_living_entity() else {
        return false;
    };
    let inverted = living.is_inverted_heal_and_harm();
    PotionContents::read_potion_effects(item)
        .iter()
        .any(|(effect, ..)| {
            *effect
                == if inverted {
                    &StatusEffect::INSTANT_HEALTH
                } else {
                    &StatusEffect::INSTANT_DAMAGE
                }
        })
}

fn commit_native_use(
    world: &World,
    base: &dyn EntityBase,
    stack: ItemStack,
    creative: bool,
    source: Source,
    prepare: impl FnOnce(&std::sync::Arc<World>, &dyn EntityBase, ItemStack) -> Option<NbtCompound>,
) -> Option<()> {
    if creative
        != base
            .get_player()
            .is_some_and(pumpkin_core::entity::player::Player::is_creative)
    {
        return None;
    }
    let world = content::shared(world)?;
    let mut record = prepare(&world, base, stack)?;
    if creative {
        let splash = load_entity_from_nbt(&record, Vector3::default(), &world)?;
        return world.spawn_entity(splash).then_some(());
    }
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    let plan = DropPlan {
        dimension: menu_checkpoint::dimension_key(&world)?,
        record,
    };
    match source {
        Source::Archive(archive) => {
            crate::block_output::commit_archive_drop(&world, archive?, &plan)
        }
        Source::Placed(source) => {
            let publication = crate::player_transactions::publication(&plan)?;
            settle_placed(&world, source, Some(publication)).then_some(())
        }
    }
}

fn settle(world: &World, source: Source, actor: Option<Edit>, storage: &mut impl Storage) -> bool {
    let archive = match source {
        Source::Archive(archive) => archive,
        Source::Placed(source) => return settle_placed(world, source, actor),
    };
    let edits: Vec<_> = archive.into_iter().chain(actor).collect();
    if edits.is_empty() {
        return true;
    }
    let transfer = Transfer {
        id: Uuid::new_v4(),
        edits,
    };
    match saved_data::commit_persisted_archive_transfer(
        &saved_data::world_save_path(world),
        &transfer,
        storage,
    ) {
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::Applied => true,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("potion checkpoint requires recovery")
        }
    }
}

fn settle_placed(world: &World, source: ConsumableSource, output: Option<Edit>) -> bool {
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    settle_placed_fenced(world, &gate, source, output, None)
}

// Placed Alchemy uses both existing storage participants under one entity
// checkpoint. Reacquiring the gate or routing mob records to cell storage
// would refuse a valid animal drink.
struct PlacedActor<'a, 'world, 'gate> {
    actor: &'a mut LiveEntityStorage<'world, 'gate>,
    cells: &'a mut dyn Storage,
}

impl Storage for PlacedActor<'_, '_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if *target == Target::Entity(self.actor.id) {
            self.actor.read(target)
        } else {
            self.cells.read(target)
        }
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if edit.target == Target::Entity(self.actor.id) {
            self.actor.apply(edit)
        } else {
            self.cells.apply(edit)
        }
    }
}

fn settle_placed_fenced(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    source: ConsumableSource,
    output: Option<Edit>,
    entity: Option<&mut LiveEntityStorage<'_, '_>>,
) -> bool {
    source.with_fenced(world, gate, |server, mut edits, storage| {
        edits.extend(output);
        let transfer = Transfer {
            id: Uuid::new_v4(),
            edits,
        };
        let path = saved_data::world_save_path(world);
        let result = if let Some(actor) = entity {
            crate::player_transactions::commit_with_publications(
                &path,
                &transfer,
                world,
                server,
                &mut PlacedActor {
                    actor,
                    cells: storage,
                },
            )
        } else {
            crate::player_transactions::commit_with_publications(
                &path, &transfer, world, server, storage,
            )
        };
        match result {
            TransferOutcome::Rejected(_) => false,
            TransferOutcome::Applied => true,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("placed consumable requires recovery")
            }
        }
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "keep both settlement paths with the prepared potion"
)]
fn commit_potion(
    world: &World,
    base: &dyn EntityBase,
    stack: &ItemStack,
    creative: bool,
    source: Source,
    potion_only: bool,
) -> Option<ConsumptionFeedback> {
    let server = world.server.upgrade()?;
    let living = base.get_living_entity()?;
    let actor = base.get_entity();
    if actor.is_removed() || !std::ptr::eq(world, actor.world.load().as_ref()) {
        return None;
    }
    let prepared = if potion_only {
        living.prepare_potion_checkpoint(base, stack)?
    } else {
        living.prepare_checkpointed_consumable(base, stack)?
    };
    if actor.is_removed() || !std::ptr::eq(world, actor.world.load().as_ref()) {
        return None;
    }
    if let Some(player) = base.get_player() {
        let data = &server.player_data_storage;
        if data.save_root()? != world.level.level_folder.root_folder.as_path() {
            return None;
        }
        let id = player.gameprofile.id;
        let food = !potion_only && stack.get_data_component::<FoodImpl>().is_some();
        let image = |nbt: &NbtCompound| {
            if food {
                consumption_image(nbt, true)
            } else {
                Some(vitals_image(nbt))
            }
        };
        return data.with_transfer_save(player, |save| {
            living.with_consumption_checkpoint(base, prepared, |before, after, actual_creative| {
                if creative != actual_creative || image(&save.nbt) != image(before) {
                    return false;
                }
                let (Some(before), Some(after)) = (image(before), image(after)) else {
                    return false;
                };
                let before = Nbt::from(before).write_canonical();
                let after = Nbt::from(after).write_canonical();
                let actor = if before == after {
                    None
                } else {
                    let Ok(saved) =
                        data.save_menu_preimage(&id, save.before_order, save.nbt.clone())
                    else {
                        return false;
                    };
                    if image(&saved)
                        .is_none_or(|saved| Nbt::from(saved).write_canonical() != before)
                    {
                        return false;
                    }
                    Some(Edit {
                        target: if food {
                            Target::PlayerConsumption(id)
                        } else {
                            Target::PlayerVitals(id)
                        },
                        before: Some(before.to_vec()),
                        after: Some(after.to_vec()),
                    })
                };
                settle(world, source, actor, &mut PlayerStorage(data))
            })
        });
    }
    if creative || actor.get_vehicle().is_some() || actor.has_passengers() {
        return None;
    }
    let gate = world.try_entity_checkpoint()?;
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let mut storage = LiveEntityStorage {
        server: &server,
        world,
        gate: &gate,
        pos,
        id,
        dimension: menu_checkpoint::dimension_key(world)?,
    };
    living.with_consumption_checkpoint(base, prepared, |before, after, _| {
        let attempt = || {
            let local = [pos];
            for level in server.worlds.load().iter() {
                let (live, dormant) = level.entity_uuid_locations(id)?;
                let expected = if std::ptr::eq(world, level.as_ref()) {
                    &local[..]
                } else {
                    &[]
                };
                if !dormant.is_empty() || live != expected {
                    return None;
                }
            }
            wait(&server, world.flush_entity_checkpoint(&gate, pos)).ok()?;
            let record = world.checkpointed_entity_record(&gate, pos, id)?;
            if potion_image(&record) != potion_image(before) {
                return None;
            }
            let mut next = record.clone();
            write_potion_image(&mut next, &potion_image(after));
            let actor = (potion_image(before) != potion_image(after)).then_some(Edit {
                target: Target::Entity(id),
                before: Some(entity::encode(&storage.dimension, id, &record)?),
                after: Some(entity::encode(&storage.dimension, id, &next)?),
            });
            Some(match source {
                Source::Placed(source) => {
                    settle_placed_fenced(world, &gate, source, actor, Some(&mut storage))
                }
                Source::Archive(_) => settle(world, source, actor, &mut storage),
            })
        };
        attempt().unwrap_or(false)
    })
}

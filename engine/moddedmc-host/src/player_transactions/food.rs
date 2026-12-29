//! Guarded archive-backed and placed food settlement.

use super::{
    Edit, EntityBase, EntityRef, Image, ItemStack, Player, Storage, Str, Target, Transfer,
    TransferEdit, Uuid, World, WorldRef, abi, apply_archive_slot_edits, commit_with_publications,
    complete_archive, menu_checkpoint, parse_stack, plan_give, prepare, saved_data, sync_give,
};

/// Project hunger and saturation with the native eating rules.
fn food_balance(level: u8, saturation: f32, nutrition: u8, saturation_added: f32) -> (u8, f32) {
    let level = level.saturating_add(nutrition).min(20);
    (
        level,
        (saturation + saturation_added).clamp(0.0, f32::from(level)),
    )
}

unsafe extern "C" fn food_archive_record(ctx: *mut std::ffi::c_void, key: u64, value: Str) {
    // SAFETY: the planner receives the pointer to this synchronous output.
    let result = unsafe { &mut *ctx.cast::<Option<Vec<u8>>>() };
    if key == 0 && (1..=abi::MAX_SAVED_DATA_BYTES).contains(&value.len) && !value.ptr.is_null() {
        // SAFETY: the nonempty bounded bytes live for this call.
        *result = Some(unsafe { value.bytes() }.to_vec());
    }
}

enum FoodSource {
    Archive(TransferEdit),
    Placed(menu_checkpoint::transfer::block::ConsumableSource),
}

pub unsafe extern "C" fn finish_food_archive(
    raw: WorldRef,
    player: EntityRef,
    food: Str,
    key: u64,
    expected: Str,
    context: *mut std::ffi::c_void,
    plan: abi::FoodArchivePlanFn,
) -> i32 {
    // SAFETY: the world, player and food are borrowed for this call.
    let (Some(world), Some(player), Some(stack)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
        parse_stack(food),
    ) else {
        return 0;
    };
    if expected.len == 0
        || expected.len > abi::MAX_SAVED_DATA_BYTES
        || expected.ptr.is_null()
        || context.is_null()
    {
        return -2;
    }
    finish_food(world, player, &stack, |remainder| {
        let bytes = remainder
            .to_nbt()
            .map_or_default(|nbt| pumpkin_nbt::Nbt::from(nbt).write_canonical());
        let mut replacement = None::<Vec<u8>>;
        let sink = abi::Sink {
            ctx: (&raw mut replacement).cast(),
            put: food_archive_record,
        };
        // SAFETY: the planner context and remainder are valid until it returns.
        let result = unsafe { plan(context, Str::new(&bytes), sink) };
        let replacement = replacement.filter(|_| matches!(result, 1 | 2))?;
        let archive = crate::block_output::archive_edit(&abi::OutputArchiveEdit {
            key,
            expected_present: true,
            expected,
            replacement: Str::new(&replacement),
        })?;
        Some((FoodSource::Archive(archive), result == 2))
    })
}

pub fn finish_placed_food(
    world: &World,
    player: &Player,
    stack: &ItemStack,
    source: menu_checkpoint::transfer::block::ConsumableSource,
) -> bool {
    finish_food(world, player, stack, |remainder| {
        (!remainder.is_empty()).then_some((FoodSource::Placed(source), true))
    }) == 1
}

fn finish_food(
    world: &World,
    player: &Player,
    stack: &ItemStack,
    plan: impl FnOnce(&ItemStack) -> Option<(FoodSource, bool)>,
) -> i32 {
    use pumpkin_core::entity::living::LivingEntity;
    use pumpkin_data::data_component_impl::{
        ConsumableImpl, FoodImpl, OminousBottleAmplifierImpl, PotionContentsImpl,
        SuspiciousStewEffectsImpl,
    };

    let (Some(food), Some(consumable)) = (
        stack.get_data_component::<FoodImpl>(),
        stack.get_data_component::<ConsumableImpl>(),
    ) else {
        return 0;
    };
    let Ok(nutrition) = u8::try_from(food.nutrition) else {
        return 0;
    };
    if stack.item_count != 1
        || nutrition == 0
        || !food.saturation.is_finite()
        || food.saturation < 0.0
        || player.is_spectator()
        || !player.living_entity.is_alive()
        || !player.can_eat(food.can_always_eat)
    {
        return 0;
    }
    let pending = (!consumable.effects.is_empty()
        || stack.get_data_component::<PotionContentsImpl>().is_some()
        || stack
            .get_data_component::<OminousBottleAmplifierImpl>()
            .is_some()
        || stack
            .get_data_component::<SuspiciousStewEffectsImpl>()
            .is_some())
    .then_some(stack);
    if crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
    {
        return -2;
    }
    let prepared = if pending.is_some() {
        let Some(prepared) = player.living_entity.prepare_consumption(player, stack) else {
            return -1;
        };
        Some(prepared)
    } else {
        None
    };
    let creative = player.is_creative();
    let remainder = LivingEntity::detached_use_remainder(stack, creative);
    let Some((source, give)) = plan(&remainder) else {
        return -2;
    };
    let Some((edits, feedback)) = commit_food(
        world,
        player,
        source,
        (nutrition, food.saturation, food.can_always_eat),
        (give && !remainder.is_empty()).then_some(&remainder),
        prepared,
        creative,
    ) else {
        return -2;
    };
    sync_give(player, Some(edits));
    player.send_health();
    if let Some(feedback) = feedback {
        player
            .living_entity
            .publish_consumption_feedback(player, feedback);
    }
    player
        .living_entity
        .publish_checkpointed_food(player, stack);
    1
}

#[expect(
    clippy::too_many_lines,
    reason = "compare and publish all participants under the same fences"
)]
fn commit_food(
    world: &World,
    player: &Player,
    source: FoodSource,
    nutrition: (u8, f32, bool),
    remainder: Option<&ItemStack>,
    consumption: Option<pumpkin_core::entity::living::PreparedConsumption>,
    creative: bool,
) -> Option<(
    Vec<Edit>,
    Option<pumpkin_core::entity::living::ConsumptionFeedback>,
)> {
    use crate::menu_checkpoint::transfer::player::{
        PlayerStorage, food_image, meal_image, vitals_image, write_vitals_image,
    };
    use pumpkin_core::data::player_server::PENDING_FOOD_EFFECTS;

    let server = world.server.upgrade()?;
    let storage = &server.player_data_storage;
    if storage.save_root()? != world.level.level_folder.root_folder {
        return None;
    }
    let id = player.gameprofile.id;
    let (nutrition, saturation_modifier, always_edible) = nutrition;
    storage.with_transfer_save(player, |save| {
        let mut image = Image::from_nbt(id, &save.nbt)?;
        let (edits, publications) = match remainder {
            Some(stack) => plan_give(world, player, &image, stack, true)?,
            None => (Vec::new(), Vec::new()),
        };
        let gate = if publications.is_empty() && matches!(source, FoodSource::Archive(_)) {
            None
        } else {
            Some(world.try_entity_checkpoint()?)
        };
        let effects_checkpoint = player.try_food_effects_checkpoint()?;
        if effects_checkpoint.is_some() || save.nbt.get(PENDING_FOOD_EFFECTS).is_some() {
            return None;
        }
        let settle = |living: Option<(
            &pumpkin_nbt::compound::NbtCompound,
            &pumpkin_nbt::compound::NbtCompound,
        )>| {
            let prepared = prepare(player.inventory(), &edits)?;
            if !prepared.matches_image(&image)
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
                || !player.living_entity.is_alive()
                || player.is_creative() != creative
                || !player.can_eat(always_edible)
                || player.get_entity().is_removed()
                || !std::ptr::eq(world, player.world().as_ref())
            {
                return None;
            }
            let level = player.hunger_manager.level.load();
            let saturation = player.hunger_manager.saturation.load();
            if save.nbt.get_int("foodLevel")? != i32::from(level)
                || save.nbt.get_float("foodSaturationLevel")?.to_bits() != saturation.to_bits()
            {
                return None;
            }
            let (next_level, next_saturation) =
                food_balance(level, saturation, nutrition, saturation_modifier);
            let image_for = if living.is_some() {
                meal_image
            } else {
                food_image
            };
            let before = image_for(id, &save.nbt)?;
            let mut nbt = save.nbt.clone();
            apply_archive_slot_edits(&mut image, &edits)?;
            image.revision = image.revision.checked_add(1)?;
            image.write_nbt(&mut nbt)?;
            nbt.put_int("foodLevel", i32::from(next_level));
            nbt.put_float("foodSaturationLevel", next_saturation);
            if let Some((before, after)) = living {
                if vitals_image(&save.nbt) != vitals_image(before)
                    || before
                        .get("Pos")
                        .is_some_and(|position| save.nbt.get("Pos") != Some(position))
                {
                    return None;
                }
                write_vitals_image(&mut nbt, &vitals_image(after));
                for key in ["Pos", "fall_distance"] {
                    if let Some(value) = after.get(key) {
                        nbt.put(key, value.clone());
                    }
                }
                if after.get_bool("moddedmc:dismount") == Some(true) {
                    nbt.child_tags.remove("RootVehicle");
                }
            }
            let after = image_for(id, &nbt)?;
            let metadata = menu_checkpoint::metadata(&nbt)?;
            let persisted = storage
                .save_menu_preimage(&id, save.before_order, save.nbt.clone())
                .ok()?;
            if image_for(id, &persisted)? != before {
                return None;
            }
            let commit = |mut participants: Vec<TransferEdit>, target: &mut dyn Storage| {
                participants.push(TransferEdit {
                    target: if living.is_some() {
                        Target::PlayerMeal(id)
                    } else {
                        Target::PlayerFood(id)
                    },
                    before: Some(before),
                    after: Some(after),
                });
                participants.extend(publications);
                let transfer = Transfer {
                    id: Uuid::new_v4(),
                    edits: participants,
                };
                complete_archive(commit_with_publications(
                    &saved_data::world_save_path(world),
                    &transfer,
                    world,
                    &server,
                    target,
                ))
                .is_some()
            };
            match source {
                FoodSource::Archive(archive) => commit(vec![archive], &mut PlayerStorage(storage)),
                FoodSource::Placed(source) => {
                    source.with_fenced(world, gate.as_ref()?, |_, participants, target| {
                        commit(participants, target)
                    })
                }
            }
            .then_some(())?;
            player.menu_checkpoint.store(metadata);
            prepared.commit(&edits);
            player.hunger_manager.set_level(next_level);
            player.hunger_manager.set_saturation(next_saturation);
            Some(())
        };
        if let Some(consumption) = consumption {
            let feedback = player.living_entity.with_consumption_checkpoint(
                player,
                consumption,
                |before, after, _| settle(Some((before, after))).is_some(),
            )?;
            Some((edits, Some(feedback)))
        } else {
            let _mutation = player.get_entity().try_checkpoint_mutation()?;
            settle(None)?;
            Some((edits, None))
        }
    })
}

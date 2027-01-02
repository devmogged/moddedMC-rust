//! `moddedmc:mobs`: mod mob types carried by vanilla mobs. A spawned mob's custom data
//! (`data.moddedmc`) names its type and holds the mod's state, so both are saved with it.

#[cfg(test)]
mod attribute_restore_tests;
mod vanilla_target_melee;
mod village_lifecycle;

pub use vanilla_target_melee::{
    apply_foreign_target_melee, target_primary_melee_table, vanilla_target_melee_table,
};

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::Cursor,
    ptr,
    sync::{
        Arc, LazyLock, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::Ordering,
    },
};

use moddedmc_api::abi::{self, EntityRef, Reg, Sink, Str, Vec3, WorldRef, code};
use pumpkin_core::{
    entity::mob::{EmbeddedMobExperience, EmbeddedMobProfile, spawn::EntitySpawnReason},
    entity::{
        EntityBase, NativeBabyScale,
        ai::{
            goal::breed::{EmbedderBreeding, install_embedder_breeding},
            pathfinder::NavigationTarget,
        },
        attributes::ModifierOperation,
        sound_overrides::{AlternateMobSounds, MobSoundOverrides, SoundOverride},
        r#type::{from_type, load_entity},
    },
    world::{
        World, install_structure_entity_loader,
        natural_spawner::{
            EmbedderSpawn, EmbedderSpawnPackLimits, EmbedderSpawns, FIRST_EMBEDDER_SPAWN_CATEGORY,
            MAX_SPAWN_CATEGORIES, install_embedder_spawn_categories, install_embedder_spawns,
            install_embedder_structure_spawns, pool,
        },
    },
};
use pumpkin_data::{
    attributes::Attributes,
    biome::Biome,
    data_component_impl::combat::attribute_from_name,
    entity::{EntityPose, EntityType, MobCategory, SpawnLocation},
    structure_registry::{biome_tag, full_id},
    structures::StructureKeys,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, deserializer::NbtReadHelperJava, tag::NbtTag};
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use pumpkin_util::text::TextComponent;
use uuid::Uuid;

use crate::{
    MAX_STATE_BYTES,
    content::{entity, shared, world},
    native,
};

pub static MOBS: abi::MobsV1 = abi::MobsV1 {
    size: size_of::<abi::MobsV1>(),
    add_mob,
    spawn,
    kind,
    state,
    set_state,
    on_death: crate::mob_ai::on_death,
    uuid,
    by_uuid,
    health,
    heal,
    passengers,
    tame_effect,
    set_no_gravity,
    set_on_fire,
    reset_hurt_cooldown,
    player_input,
    game_mode,
    message,
    make_persistent,
    add_spawn,
    open_trades,
    award_advancement,
    kill_credit,
    player_sleeping,
    award_experience,
    award_stat,
    boolean_gamerule,
    last_hurt_mob,
    last_hurt_by_mob,
    on_merchant_close: crate::mob_ai::on_merchant_close,
    pet_owner,
    team,
    allied,
    set_seat_offset,
    set_dismount_offsets,
    rig_bone_position,
    active_raid,
    raid_member,
    spawn_controlled_projectile: crate::entities::spawn_controlled_projectile,
    step_controlled_projectile: crate::entities::step_controlled_projectile,
    hurt_from: crate::entities::hurt_from,
    on_projectile_impact: crate::entities::on_projectile_impact,
    step_effect_projectile: crate::entities::step_effect_projectile,
    power_beam_wires: crate::beam_wires::power,
    set_multipart_regions,
    on_spawned,
    replace_trade_offers,
    movement_collided,
    step_controlled_projectile_hit: crate::entities::step_controlled_projectile_hit,
    age,
    set_age,
    love_ticks,
    set_love_ticks,
    is_breeding_food,
    villager_workstation,
    villager_ensure_offers,
    villager_advance_career,
    villager_cycle_offers,
    villager_saved_update,
    add_breeding_goal: crate::mob_ai::add_breeding_goal,
    feed_breeding,
    set_egg_lay_table,
    on_bred,
    step_controlled_projectile_contact: crate::entities::step_controlled_projectile_contact,
    step_controlled_projectile_with_margin: crate::entities::step_controlled_projectile_with_margin,
    on_death_tick: crate::mob_ai::on_death_tick,
    take_riding_jump,
    set_ground_side_dismount,
    on_death_drops_journaled: crate::mob_ai::on_death_drops_journaled,
    compare_state_archive,
    start_bed_sleep,
    stop_bed_sleep,
    mob_sleeping,
    on_villager_work,
    register_criterion_trigger,
    fire_criterion_trigger,
    death_source: crate::mob_ai::death_source,
    register_custom_stat,
    custom_stat,
    increment_custom_stat,
    on_advancement_completed,
    spawn_conversion,
    add_carrier_breeding_goal: crate::mob_ai::add_carrier_breeding_goal,
    configure_stable_seats,
    mount_stable_seat,
    stable_passenger_seat,
    mob_clicked_hit,
    step_effect_projectile_contact: crate::entities::step_effect_projectile_contact,
    projectile_knockback,
    try_random_teleport,
    try_cure_zombie_villager,
    apply_instant_effect,
    spawn_falling_block,
    ready_for_shearing,
    tame_status,
    on_spawn_context,
    spawn_with_reason,
    configure_raider_patrol,
    raid_wave_leader,
    close_to_village,
    villager_poi: village_lifecycle::villager_poi,
    set_villager_alarm: village_lifecycle::set_villager_alarm,
    raid_environment_allows_start,
    configure_raider_patrol_state,
    controlled_projectile_block_callback: crate::entities::controlled_projectile_block_callback,
    controlled_projectile_may_interact: crate::entities::controlled_projectile_may_interact,
    previous_projectile_hit: crate::entities::previous_projectile_hit,
    workstation_profession,
    cycle_current_villager_offers,
    spawn_pool_weight,
    native_angry,
    update_native_pet,
    remember_attacker,
    set_rider_offset,
    leash_holder,
    ordered_to_sit,
    controlling_passenger,
    can_spawn_falling_block,
    biome_spawn_entries,
    biome_spawner_position,
    set_persistent,
};

static ADVANCEMENT_COMPLETED: Mutex<Vec<abi::AdvancementCompletedFn>> = Mutex::new(Vec::new());

unsafe extern "C" fn on_advancement_completed(
    reg: Reg,
    callback: abi::AdvancementCompletedFn,
) -> i32 {
    // SAFETY: registration is borrowed during the mod's register call.
    let staging = unsafe { native::staging(reg) };
    if staging.advancement_completed.is_some() {
        return code::DUPLICATE_ID;
    }
    staging.advancement_completed = Some(callback);
    code::OK
}

pub fn register_advancement_completed(callback: Option<abi::AdvancementCompletedFn>) {
    if let Some(callback) = callback {
        ADVANCEMENT_COMPLETED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(callback);
    }
}

pub struct AdvancementCompletedHandler;

impl pumpkin_core::plugin::EventRwHandler<
    pumpkin_core::plugin::api::events::player::player_advancement_done::PlayerAdvancementDoneEvent
> for AdvancementCompletedHandler {
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<pumpkin_core::server::Server>,
        event: &'a mut pumpkin_core::plugin::api::events::player::player_advancement_done::PlayerAdvancementDoneEvent,
    ) -> pumpkin_core::plugin::BoxFuture<'a, ()> {
        Box::pin(async move {
            let callbacks = ADVANCEMENT_COMPLETED.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let world = event.player.world();
            let player: &dyn EntityBase = event.player.as_ref();
            let id = &event.advancement_id;
            for callback in callbacks {
                // SAFETY: the world, entity and ID are borrowed through this call.
                unsafe { callback(Arc::as_ptr(&world).cast(), ptr::from_ref(&player).cast(), Str::new(id.as_bytes())) };
            }
        })
    }
}

static CUSTOM_STATISTICS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub fn register_custom_statistics(ids: Vec<String>) {
    CUSTOM_STATISTICS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend(ids);
}

pub fn custom_stat_ids() -> BTreeSet<String> {
    CUSTOM_STATISTICS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn custom_stat_registered(id: &str) -> bool {
    CUSTOM_STATISTICS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(id)
}

unsafe extern "C" fn register_custom_stat(reg: Reg, id: Str) -> i32 {
    // SAFETY: registration and string are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    if !crate::valid_id(id) || id.starts_with("minecraft:") {
        return code::INVALID_DEFINITION;
    }
    if custom_stat_registered(id) || staging.custom_statistics.iter().any(|key| key == id) {
        return code::DUPLICATE_ID;
    }
    staging.custom_statistics.push(id.to_owned());
    code::OK
}

unsafe extern "C" fn custom_stat(raw: EntityRef, id: Str) -> i32 {
    // SAFETY: player and string are borrowed for this call.
    let (player, id) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        unsafe { id.str() },
    );
    let Some(player) = player.filter(|_| custom_stat_registered(id)) else {
        return -1;
    };
    player
        .stats
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_named_custom(id)
}

unsafe extern "C" fn increment_custom_stat(raw: EntityRef, id: Str, amount: i32) -> i32 {
    // SAFETY: player and string are borrowed for this call.
    let (player, id) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        unsafe { id.str() },
    );
    let Some(player) = player.filter(|_| amount >= 0 && custom_stat_registered(id)) else {
        return -1;
    };
    let mut stats = player.stats.lock().unwrap_or_else(PoisonError::into_inner);
    // The engine now returns None for a zero amount; the ABI still answers with the current value.
    stats
        .increment_named_custom(id, amount)
        .unwrap_or_else(|| stats.get_named_custom(id))
}

const NAMED_STATISTICS_CHANNEL: &str = "moddedmc:named_statistics";
const NAMED_STATISTICS_VERSION: u8 = 1;
const MAX_NAMED_STATISTICS_PAYLOAD: usize = 256 * 1024;

pub struct NamedStatisticsHandler;

impl
    pumpkin_core::plugin::EventRwHandler<
        pumpkin_core::plugin::api::events::player::player_custom_payload::PlayerCustomPayloadEvent,
    > for NamedStatisticsHandler
{
    fn handle<'a>(
        &'a self,
        _: &'a Arc<pumpkin_core::server::Server>,
        event: &'a mut pumpkin_core::plugin::api::events::player::player_custom_payload::PlayerCustomPayloadEvent,
    ) -> pumpkin_core::plugin::BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != NAMED_STATISTICS_CHANNEL
                || event.data.as_ref() != [NAMED_STATISTICS_VERSION]
            {
                return;
            }
            let payload = {
                let ids = crate::lock(&CUSTOM_STATISTICS);
                let stats = crate::lock(&event.player.stats);
                named_statistics_payload(&ids, |id| stats.get_named_custom(id))
            };
            if let Some(payload) = payload {
                pumpkin_core::entity::player::JavaPlayer(&event.player)
                    .send_custom_payload(NAMED_STATISTICS_CHANNEL, &payload)
                    .await;
            }
        })
    }
}

fn named_statistics_payload(
    ids: &BTreeSet<String>,
    count: impl Fn(&str) -> i32,
) -> Option<Vec<u8>> {
    let values: BTreeMap<_, _> = ids.iter().map(|id| (id, count(id))).collect();
    let mut payload = vec![NAMED_STATISTICS_VERSION];
    serde_json::to_writer(&mut payload, &values).ok()?;
    (payload.len() <= MAX_NAMED_STATISTICS_PAYLOAD).then_some(payload)
}

static VILLAGER_WORK: Mutex<Vec<abi::VillagerWorkFn>> = Mutex::new(Vec::new());

unsafe extern "C" fn on_villager_work(reg: Reg, callback: abi::VillagerWorkFn) -> i32 {
    // SAFETY: registration is borrowed during the mod's register call.
    let staging = unsafe { native::staging(reg) };
    if staging.villager_work.is_some() {
        return code::DUPLICATE_ID;
    }
    staging.villager_work = Some(callback);
    code::OK
}

pub fn register_villager_work(callback: Option<abi::VillagerWorkFn>) {
    if let Some(callback) = callback {
        let mut callbacks = VILLAGER_WORK.lock().unwrap_or_else(PoisonError::into_inner);
        if callbacks.is_empty() {
            pumpkin_core::entity::passive::villager::install_work_observer(villager_work);
        }
        callbacks.push(callback);
    }
}

fn villager_work(villager: &dyn EntityBase, restocked: bool) {
    let callbacks = VILLAGER_WORK
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let world = villager.get_entity().world.load_full();
    for callback in callbacks {
        // SAFETY: borrowed world and entity live through the synchronous callback.
        unsafe {
            callback(
                Arc::as_ptr(&world).cast(),
                ptr::from_ref(&villager).cast(),
                restocked,
            );
        }
    }
}

unsafe extern "C" fn start_bed_sleep(raw: EntityRef, bed: abi::Pos) -> bool {
    // SAFETY: the entity is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    base.get_mob().is_some_and(|mob| {
        mob.get_mob_entity()
            .start_bed_sleep(base, crate::content::block_pos(bed))
    })
}

unsafe extern "C" fn stop_bed_sleep(raw: EntityRef) -> bool {
    // SAFETY: the entity is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let Some(mob) = base.get_mob() else {
        return false;
    };
    if !mob.get_mob_entity().is_bed_sleeping() {
        return false;
    }
    base.cast_any()
        .downcast_ref::<pumpkin_core::entity::passive::villager::VillagerEntity>()
        .map_or_else(
            || mob.get_mob_entity().stop_bed_sleep(base),
            |villager| {
                villager.wake_up();
                true
            },
        )
}

unsafe extern "C" fn mob_sleeping(raw: EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_mob)
        .map_or(-1, |mob| i32::from(mob.get_mob_entity().is_bed_sleeping()))
}

unsafe extern "C" fn register_criterion_trigger(reg: Reg, id: Str) -> i32 {
    use pumpkin_core::entity::player::advancement::trigger::custom_trigger_registered;
    // SAFETY: registration and string are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    if !crate::valid_id(id) {
        return code::INVALID_DEFINITION;
    }
    if custom_trigger_registered(id) || staging.criterion_triggers.iter().any(|key| key == id) {
        return code::DUPLICATE_ID;
    }
    staging.criterion_triggers.push(id.to_owned());
    code::OK
}

unsafe extern "C" fn fire_criterion_trigger(raw: EntityRef, id: Str, payload: Str) -> bool {
    // SAFETY: player and strings are borrowed for this call.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    // SAFETY: the payload is borrowed for this call.
    let Ok(payload) = serde_json::from_slice(unsafe { payload.bytes() }) else {
        return false;
    };
    // SAFETY: the trigger id is borrowed for this call.
    let id = unsafe { id.str() };
    player.trigger_custom_criterion(id, &payload)
}

unsafe extern "C" fn set_egg_lay_table(reg: Reg, kind: Str, table: Str) -> i32 {
    // SAFETY: registration and identifiers are borrowed for the call.
    let (staging, kind, table) = unsafe { (native::staging(reg), kind.str(), table.str()) };
    let Some(mob) = staging
        .mobs
        .iter_mut()
        .find(|mob| mob.id == kind && mob.carrier == &EntityType::CHICKEN)
    else {
        return code::INVALID_DEFINITION;
    };
    if !crate::valid_id(table) {
        return code::INVALID_DEFINITION;
    }
    if mob.egg_lay_table.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.egg_lay_table = Some(table.to_owned());
    code::OK
}

pub fn install_egg_laying() -> bool {
    pumpkin_core::entity::passive::chicken::install_embedder_egg_lay_table(|entity| {
        let kind = registered_kind(entity)?;
        types().get(kind)?.egg_lay_table.clone()
    })
}

unsafe extern "C" fn feed_breeding(
    raw: EntityRef,
    player: EntityRef,
    stack: abi::StackRef,
) -> bool {
    // SAFETY: all handles are borrowed from the current entity-use callback.
    let (Some(base), Some(player), Some(stack)) = (
        unsafe { entity(raw) },
        unsafe { entity(player) }.and_then(EntityBase::get_player),
        unsafe { crate::interaction::stack(stack) },
    ) else {
        return false;
    };
    if registered_kind(base).is_none() {
        return false;
    }
    let Some(mob) = base.get_mob() else {
        return false;
    };
    let world = base.get_entity().world.load();
    let Some(player) = world.get_player_by_uuid(player.gameprofile.id) else {
        return false;
    };
    if mob.has_logical_breeding() {
        mob.logical_breeding_interact(&player, stack)
    } else {
        mob.as_animal()
            .is_some_and(|animal| animal.animal_interact_with_food(&player, stack))
    }
}

pub static JUVENILE_RETENTION: abi::JuvenileRetentionV1 = abi::JuvenileRetentionV1 {
    size: size_of::<abi::JuvenileRetentionV1>(),
    enable: enable_juvenile_retention,
    retain: retain_juvenile,
};

const unsafe extern "C" fn enable_juvenile_retention(reg: Reg) {
    // SAFETY: the mod owns this live registration.
    unsafe { native::staging(reg) }.juvenile_retention = true;
}

unsafe extern "C" fn retain_juvenile(raw: EntityRef, apply: bool) -> bool {
    // SAFETY: the entity is borrowed for the call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_mob)
        .is_some_and(|mob| pumpkin_core::entity::ageable::retain_juvenile(mob, apply))
}

unsafe extern "C" fn age(raw: EntityRef, out: *mut i32) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: the entity is borrowed for this call.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    let age = if mob.has_logical_breeding() {
        mob.get_entity().age.load(Ordering::Relaxed)
    } else if let Some(ageable) = mob.as_ageable() {
        ageable.get_age()
    } else {
        return false;
    };
    // Native breeding stores the parents' cooldown separately from growth.
    // The mod API exposes Java's single signed age, with babies taking priority.
    let age = if age < 0 {
        age
    } else {
        age.max(
            mob.get_mob_entity()
                .breeding_cooldown
                .load(Ordering::Relaxed),
        )
    };
    // SAFETY: the caller provides a writable output for this call.
    unsafe { out.write(age) };
    true
}

#[derive(Clone, Copy)]
enum SignedAgeOwner {
    Logical,
    Native { can_be_a_baby: bool },
}

fn apply_signed_age(
    age: i32,
    owner: SignedAgeOwner,
    set: impl FnOnce(i32),
    cooldown: &AtomicI32,
) -> bool {
    if age < 0
        && matches!(
            owner,
            SignedAgeOwner::Native {
                can_be_a_baby: false
            }
        )
    {
        return false;
    }
    set(age);
    // The native ageable clock already represents both growth and breeding.
    // Its cooldown setter would call set_age again, erasing a negative age.
    // Logical breeding owns a separate stored cooldown on every carrier.
    if matches!(owner, SignedAgeOwner::Logical) {
        cooldown.store(age.max(0), Ordering::Relaxed);
    }
    true
}

unsafe extern "C" fn set_age(raw: EntityRef, age: i32) -> bool {
    // SAFETY: the entity is borrowed for this call.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    let cooldown = &mob.get_mob_entity().breeding_cooldown;
    if mob.has_logical_breeding() {
        apply_signed_age(
            age,
            SignedAgeOwner::Logical,
            |age| mob.get_entity().set_age(age),
            cooldown,
        )
    } else if let Some(ageable) = mob.as_ageable() {
        apply_signed_age(
            age,
            SignedAgeOwner::Native {
                can_be_a_baby: ageable.can_be_a_baby(),
            },
            |age| ageable.set_age(age),
            cooldown,
        )
    } else {
        false
    }
}

unsafe extern "C" fn ready_for_shearing(raw: EntityRef) -> bool {
    // SAFETY: the entity is borrowed for the duration of this call.
    (unsafe { entity(raw) })
        .and_then(EntityBase::get_mob)
        .and_then(|mob| mob.as_shearable())
        .is_some_and(pumpkin_core::entity::shearable::Shearable::ready_for_shearing)
}

unsafe extern "C" fn love_ticks(raw: EntityRef, out: *mut i32) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: the entity is borrowed for this call.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    if !mob.has_logical_breeding() && mob.as_animal().is_none() {
        return false;
    }
    // SAFETY: the caller provides a writable output for this call.
    unsafe { out.write(mob.get_mob_entity().love_ticks.load(Ordering::Relaxed)) };
    true
}

unsafe extern "C" fn set_love_ticks(raw: EntityRef, ticks: i32) -> bool {
    if ticks < 0 {
        return false;
    }
    // SAFETY: the entity is borrowed for this call.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    if !mob.has_logical_breeding() && mob.as_animal().is_none() {
        return false;
    }
    if ticks > 0
        && (!mob.get_mob_entity().is_breeding_ready()
            || ((mob.has_logical_breeding() || mob.as_ageable().is_some())
                && mob.get_entity().age.load(Ordering::Relaxed) != 0))
    {
        return false;
    }
    mob.get_mob_entity().set_love_ticks(ticks, None);
    true
}

unsafe extern "C" fn is_breeding_food(raw: EntityRef, item: Str) -> bool {
    // SAFETY: the entity and item ID are borrowed for this call.
    let Some(animal) = (unsafe { entity(raw) })
        .and_then(EntityBase::get_mob)
        .and_then(|mob| mob.as_animal())
    else {
        return false;
    };
    // SAFETY: the item identifier is borrowed for the call.
    let Some(item) = pumpkin_data::item::Item::from_registry_key(unsafe { item.str() }) else {
        return false;
    };
    animal.is_food(&pumpkin_data::item_stack::ItemStack::new(1, item))
}

#[allow(clippy::too_many_lines)] // Keep the saved-merchant validate-and-commit sequence together.
unsafe extern "C" fn villager_saved_update(
    raw: WorldRef,
    at: Vec3,
    saved: Str,
    workstation: Str,
    advance: bool,
    out: Sink,
) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    if saved.len > abi::MAX_STACK_BYTES || !at.0.into_iter().all(f64::is_finite) {
        return false;
    }
    // SAFETY: world, saved bytes and workstation are borrowed for this call.
    let (Some(world), bytes, workstation) = (unsafe {
        (
            world(raw).and_then(shared),
            saved.bytes(),
            workstation.str(),
        )
    }) else {
        return false;
    };
    let [x, y, z] = at.0;
    if !world.is_loaded(&BlockPos::new(
        x.floor() as i32,
        y.floor() as i32,
        z.floor() as i32,
    )) {
        return false;
    }
    let mut reader = Cursor::new(bytes);
    let Ok(nbt) = Nbt::read(&mut NbtReadHelperJava::new(&mut reader)) else {
        return false;
    };
    let mut saved = nbt.root_tag;
    if reader.position() != bytes.len() as u64
        || saved.get_uuid("UUID").is_none()
        || saved.get_string("id").and_then(vanilla) != Some(&EntityType::VILLAGER)
        || saved.child_tags.contains_key("Passengers")
        || saved.get_compound("VillagerData").is_none()
    {
        return false;
    }
    let mut input = saved.clone();
    input.put_list("Pos", at.0.into_iter().map(NbtTag::Double).collect());
    let mob = load_entity(&EntityType::VILLAGER, Vector3::new(x, y, z), &input, &world);
    if storage_kind(mob.as_ref()) != Some("minecraft:villager") || !mob.get_entity().is_alive() {
        return false;
    }
    let Some(villager) = mob
        .get_mob()
        .and_then(|mob| mob.cast_any().downcast_ref::<VillagerEntity>())
    else {
        return false;
    };
    let old_data = *villager
        .villager_data
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let old_count = villager
        .offers
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .len();
    let old_recipes = match saved.get("Offers") {
        Some(_) => {
            let Some(recipes) = saved
                .get_compound("Offers")
                .and_then(|offers| offers.get_list("Recipes"))
            else {
                return false;
            };
            if recipes.len() != old_count {
                return false;
            }
            recipes.to_vec()
        }
        None if old_count == 0 => Vec::new(),
        None => return false,
    };
    if !workstation.is_empty() {
        let Some(block) = pumpkin_data::Block::from_name(
            workstation
                .strip_prefix("minecraft:")
                .unwrap_or(workstation),
        ) else {
            return false;
        };
        villager.set_merchant_workstation(block.default_state.id.as_u16());
    }
    let profession_changed = villager
        .villager_data
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .profession_enum()
        != old_data.profession_enum();
    let has_offers = villager.ensure_merchant_offers();
    let advanced = advance && has_offers && villager.advance_merchant_career_if_eligible();
    let new_data = *villager
        .villager_data
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if profession_changed || advanced {
        saved.put_compound("VillagerData", new_data.write_nbt());
    }
    if profession_changed || (old_count == 0 && has_offers) || advanced {
        let mut generated = NbtCompound::new();
        mob.write_nbt(&mut generated);
        if let Some(offers) = generated.get_compound("Offers") {
            let Some(recipes) = offers.get_list("Recipes") else {
                return false;
            };
            if recipes.len()
                != villager
                    .offers
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .len()
            {
                return false;
            }
            let mut combined = saved.get_compound("Offers").cloned().unwrap_or_default();
            if !profession_changed && old_count != 0 {
                let Some(additions) = recipes.get(old_count..) else {
                    return false;
                };
                let mut all = old_recipes;
                all.extend_from_slice(additions);
                combined.put_list("Recipes", all);
            } else {
                combined.put_list("Recipes", recipes.to_vec());
            }
            saved.put_compound("Offers", combined);
        } else if profession_changed {
            saved.child_tags.remove("Offers");
        }
    }
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the sink and bytes are live for this synchronous call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn villager_workstation(raw: EntityRef, block: Str) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    // SAFETY: the entity and block ID are borrowed for the call.
    let (Some(mob), block) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_mob),
        unsafe { block.str() },
    ) else {
        return false;
    };
    let Some(villager) = mob.cast_any().downcast_ref::<VillagerEntity>() else {
        return false;
    };
    let Some(block) =
        pumpkin_data::Block::from_name(block.strip_prefix("minecraft:").unwrap_or(block))
    else {
        return false;
    };
    villager.set_merchant_workstation(block.default_state.id.as_u16())
}

unsafe extern "C" fn workstation_profession(state: u32, out: Sink) -> bool {
    use pumpkin_data::{poi_type::PoiType, villager::VillagerProfession};
    let Some(poi) = u16::try_from(state).ok().and_then(PoiType::from_state_id) else {
        return false;
    };
    let profession =
        VillagerProfession::from_held_job_site(poi).unwrap_or(VillagerProfession::None);
    let name = format!("minecraft:{}", profession.to_name());
    // SAFETY: the caller borrows its sink, and the profession name lives through this call.
    unsafe { (out.put)(out.ctx, 0, Str::from(name.as_str())) };
    true
}

unsafe extern "C" fn villager_ensure_offers(raw: EntityRef) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    // SAFETY: the entity is borrowed for the call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_mob)
        .and_then(|mob| mob.cast_any().downcast_ref::<VillagerEntity>())
        .is_some_and(VillagerEntity::ensure_merchant_offers)
}

unsafe extern "C" fn villager_advance_career(raw: EntityRef) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    // SAFETY: the entity is borrowed for the call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_mob)
        .and_then(|mob| mob.cast_any().downcast_ref::<VillagerEntity>())
        .is_some_and(VillagerEntity::advance_merchant_career_if_eligible)
}

unsafe extern "C" fn villager_cycle_offers(raw: EntityRef, player: EntityRef) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    // SAFETY: the entities are borrowed for the call.
    let (Some(mob), Some(player)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_mob),
        unsafe { entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let Some(villager) = mob.cast_any().downcast_ref::<VillagerEntity>() else {
        return false;
    };
    let Some(player) = player.world().get_player_by_uuid(player.gameprofile.id) else {
        return false;
    };
    villager.cycle_merchant_offers(&player)
}

unsafe extern "C" fn cycle_current_villager_offers(raw: EntityRef) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    use pumpkin_inventory::merchant::merchant_screen_handler::MerchantScreenHandler;
    use pumpkin_util::math::boundingbox::BoundingBox;

    // SAFETY: the player is borrowed for the synchronous action.
    let Some(player) = (unsafe { entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    if player.is_spectator() || !player.living_entity.is_alive() {
        return false;
    }
    let world = player.world();
    let Some(player) = world.get_player_by_uuid(player.gameprofile.id) else {
        return false;
    };
    let current = crate::lock(&player.current_screen_handler).clone();
    let sync_id = {
        let screen = crate::lock(&current);
        let Some(merchant) = screen.as_any().downcast_ref::<MerchantScreenHandler>() else {
            return false;
        };
        if let Some(cycle) = merchant.managed_cycle_action() {
            drop(screen);
            cycle(player.as_ref());
            return true;
        }
        if merchant.has_active_offer() {
            return false;
        }
        screen.sync_id()
    };
    let pos = player.get_entity().pos.load();
    let range = Vector3::new(8.0, 8.0, 8.0);
    let bounds = BoundingBox::new(pos - range, pos + range);
    world
        .get_entities_of_type_at_box(&bounds, |kind| *kind == EntityType::VILLAGER)
        .into_iter()
        .any(|entity| {
            let Some(villager) = entity
                .get_mob()
                .and_then(|mob| mob.cast_any().downcast_ref::<VillagerEntity>())
            else {
                return false;
            };
            let matching =
                *crate::lock(&villager.trading_player) == Some((player.gameprofile.id, sync_id));
            matching && villager.cycle_merchant_offers(&player)
        })
}

pub static VILLAGER_REPUTATION: abi::VillagerReputationV1 = abi::VillagerReputationV1 {
    size: size_of::<abi::VillagerReputationV1>(),
    reputation: villager_reputation,
};

pub static MERCHANT_OFFERS: abi::MerchantOffersV1 = abi::MerchantOffersV1 {
    size: size_of::<abi::MerchantOffersV1>(),
    count: merchant_offer_count,
    accept_use: accept_merchant_offer_use,
};

fn merchant_offers(
    base: &dyn EntityBase,
) -> Option<&Mutex<Vec<pumpkin_protocol::java::client::play::MerchantOffer>>> {
    use pumpkin_core::entity::passive::{
        villager::VillagerEntity, wandering_trader::WanderingTraderEntity,
    };
    let entity = base.get_mob()?.cast_any();
    if let Some(villager) = entity.downcast_ref::<VillagerEntity>() {
        villager.ensure_merchant_offers();
        return Some(&villager.offers);
    }
    let trader = entity.downcast_ref::<WanderingTraderEntity>()?;
    if crate::lock(&trader.offers).is_empty() {
        trader.generate_trades();
    }
    Some(&trader.offers)
}

unsafe extern "C" fn merchant_offer_count(raw: EntityRef) -> usize {
    // SAFETY: the merchant is borrowed for this call.
    unsafe { entity(raw) }
        .and_then(merchant_offers)
        .map_or(0, |offers| crate::lock(offers).len())
}

unsafe extern "C" fn accept_merchant_offer_use(
    raw: EntityRef,
    index: usize,
    ctx: *mut std::ffi::c_void,
    accept: abi::MerchantOfferAccept,
) -> bool {
    // SAFETY: the merchant and receiver are borrowed for this call.
    let Some(offers) = (unsafe { entity(raw) }).and_then(merchant_offers) else {
        return false;
    };
    let mut offers = crate::lock(offers);
    let Some(offer) = offers.get_mut(index) else {
        return false;
    };
    let (Some(cost), Some(result), Some(next)) = (
        offer.base_cost_a.0.to_nbt(),
        offer.output.0.to_nbt(),
        offer.uses.checked_add(1),
    ) else {
        return false;
    };
    let cost = Nbt::from(cost).write_canonical();
    let result = Nbt::from(result).write_canonical();
    if cost.len() > abi::MAX_STACK_BYTES || result.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the encoded stacks and receiver context are live for this synchronous callback.
    if unsafe { accept(ctx, Str::new(&cost), Str::new(&result)) } {
        offer.uses = next;
        true
    } else {
        false
    }
}

unsafe extern "C" fn villager_reputation(raw: EntityRef, player: EntityRef, out: *mut i32) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    // SAFETY: both entity references are borrowed for the call.
    let (Some(mob), Some(player)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_mob),
        unsafe { entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let Some(villager) = mob.cast_any().downcast_ref::<VillagerEntity>() else {
        return false;
    };
    if out.is_null()
        || !villager.get_entity().is_alive()
        || !player.get_entity().is_alive()
        || !std::sync::Arc::ptr_eq(
            &villager.get_entity().world.load_full(),
            &player.get_entity().world.load_full(),
        )
    {
        return false;
    }
    // SAFETY: the caller provides writable storage for the duration of the call.
    unsafe { out.write(villager.get_player_reputation(player)) };
    true
}

unsafe extern "C" fn movement_collided(raw: EntityRef) -> bool {
    // SAFETY: the entity is borrowed for this call.
    let Some(mob) = (unsafe { entity(raw) }) else {
        return false;
    };
    let base = mob.get_entity();
    base.horizontal_collision.load(Ordering::Relaxed)
        || base.vertical_collision.load(Ordering::Relaxed)
}

unsafe extern "C" fn set_multipart_regions(
    raw: EntityRef,
    regions: *const abi::MultipartRegion,
    len: usize,
) -> bool {
    // SAFETY: the entity and region slice are borrowed from the SDK for this call.
    let Some(mob) = (unsafe { entity(raw) }) else {
        return false;
    };
    if (registered_kind(mob).is_none() && !crate::native_entity::damageable(mob))
        || len > 64
        || (len != 0 && regions.is_null())
    {
        return false;
    }
    let regions = if len == 0 {
        &[]
    } else {
        // SAFETY: the SDK supplies a readable slice of len regions for this call.
        unsafe { std::slice::from_raw_parts(regions, len) }
    };
    let mut bounds = Vec::with_capacity(len);
    for region in regions {
        if !(0.0..=16.0).contains(&region.damage_multiplier)
            || !(0..3).all(|i| {
                region.min[i].is_finite()
                    && region.max[i].is_finite()
                    && region.min[i] >= -64.0
                    && region.max[i] <= 64.0
                    && region.min[i] < region.max[i]
            })
        {
            return false;
        }
        bounds.push((
            pumpkin_util::math::boundingbox::BoundingBox {
                min: Vector3::new(region.min[0], region.min[1], region.min[2]),
                max: Vector3::new(region.max[0], region.max[1], region.max[2]),
            },
            region.damage_multiplier,
        ));
    }
    let base = mob.get_entity();
    let had_regions = !base
        .multipart_regions()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .is_empty();
    let active = base.replace_multipart_regions(bounds);
    base.world
        .load()
        .track_multipart_entity(base.entity_id, active);
    if had_regions || len != 0 {
        crate::player_actions::multipart_regions(mob, regions);
    }
    true
}

unsafe extern "C" fn active_raid(raw_world: WorldRef, raw_mob: EntityRef) -> bool {
    // SAFETY: both handles are borrowed for the call.
    let (Some(world), Some(mob)) = (unsafe { world(raw_world) }, unsafe { entity(raw_mob) }) else {
        return false;
    };
    world.raids.try_lock().is_ok_and(|raids| {
        raids
            .get_raid_at(&mob.get_entity().block_pos.load())
            .is_some_and(|raid| !raid.is_stopped())
    })
}

unsafe extern "C" fn raid_member(raw_world: WorldRef, raw_entity: EntityRef) -> bool {
    // SAFETY: handles are borrowed for the call.
    let (Some(world), Some(entity)) = (unsafe { world(raw_world) }, unsafe { entity(raw_entity) })
    else {
        return false;
    };
    let Some(raider) = entity.get_mob().and_then(|mob| mob.as_raider()) else {
        return false;
    };
    // Entity-added hooks can run while a command holds the raid registry.
    raider.raid_id().is_some()
        && std::ptr::eq(entity.get_entity().world.load().as_ref(), world)
        && world
            .raids
            .try_lock()
            .is_ok_and(|raids| raids.active_raid_for(raider).is_some())
}

unsafe extern "C" fn configure_raider_patrol(
    raw: EntityRef,
    target: abi::Pos,
    leader: bool,
    can_join_raid: bool,
) -> bool {
    // SAFETY: the caller borrows the entity for this call.
    unsafe { configure_raider_patrol_impl(raw, target, leader, can_join_raid, true) }
}

unsafe extern "C" fn configure_raider_patrol_state(
    raw: EntityRef,
    target: abi::Pos,
    leader: bool,
    can_join_raid: bool,
) -> bool {
    // SAFETY: the caller borrows the entity for this call.
    unsafe { configure_raider_patrol_impl(raw, target, leader, can_join_raid, false) }
}

unsafe fn configure_raider_patrol_impl(
    raw: EntityRef,
    target: abi::Pos,
    leader: bool,
    can_join_raid: bool,
    equip_banner: bool,
) -> bool {
    use pumpkin_core::entity::mob::raider::create_ominous_banner;
    use pumpkin_data::data_component_impl::EquipmentSlot;

    // SAFETY: the entity comes from a borrowed host handle.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let Some(raider) = base.get_mob().and_then(|mob| mob.as_raider()) else {
        return false;
    };
    let entity = base.get_entity();
    let world = entity.world.load();
    if !raider.get_mob_entity().living_entity.is_alive()
        || raider.raid_id().is_some()
        || (leader && !raider.can_be_leader())
        || (!leader && raider.is_patrol_leader())
        || !valid_world_position(target, world.dimension.min_y, world.get_top_y())
    {
        return false;
    }
    if leader && equip_banner {
        let living = &raider.get_mob_entity().living_entity;
        let Ok(mut equipment) = living.entity_equipment.try_lock() else {
            return false;
        };
        let banner = create_ominous_banner();
        equipment.put(&EquipmentSlot::HEAD, banner.clone());
        drop(equipment);
        raider.set_patrol_leader(true);
        living.send_equipment_changes(&[(EquipmentSlot::HEAD, banner)]);
    } else if leader {
        raider.set_patrol_leader(true);
    }
    raider.set_patrol_target(crate::content::block_pos(target));
    raider.set_can_join_raid(can_join_raid);
    true
}

const fn valid_world_position(target: abi::Pos, min_y: i32, top_y: i32) -> bool {
    target.x.unsigned_abs() < 30_000_000
        && target.z.unsigned_abs() < 30_000_000
        && target.y >= min_y
        && target.y <= top_y
}

unsafe extern "C" fn raid_wave_leader(raw: EntityRef) -> bool {
    // SAFETY: the entity comes from a borrowed host handle.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let Some(raider) = base.get_mob().and_then(|mob| mob.as_raider()) else {
        return false;
    };
    if raider.raid_id().is_none() {
        return false;
    }
    let entity = base.get_entity();
    let world = entity.world.load();
    world.raids.try_lock().is_ok_and(|raids| {
        raids.active_raid_for(raider).is_some_and(|raid| {
            !raid.is_over()
                && raid.group_to_leader_map.get(&raider.get_wave()) == Some(&entity.entity_uuid)
        })
    })
}

unsafe extern "C" fn close_to_village(raw: WorldRef, pos: abi::Pos, sections: u32) -> i32 {
    use pumpkin_world::poi::PoiStorage;

    // SAFETY: the world comes from a borrowed host handle.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let Ok(sections) = i32::try_from(sections) else {
        return -1;
    };
    if sections > PoiStorage::MAX_VILLAGE_DISTANCE {
        return -1;
    }
    let Some(pos) = loaded_world_position(world, pos) else {
        return -1;
    };
    i32::from(world.is_close_to_village(&pos, sections))
}

unsafe extern "C" fn raid_environment_allows_start(raw: WorldRef, pos: abi::Pos) -> i32 {
    use pumpkin_data::environment_attribute::EnvironmentAttribute;

    // SAFETY: the world comes from a borrowed host handle.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    let Some(pos) = loaded_world_position(world, pos) else {
        return -1;
    };
    i32::from(
        world
            .environment_attributes()
            .get_value_bool(EnvironmentAttribute::GameplayCanStartRaid, &pos),
    )
}

fn loaded_world_position(world: &World, pos: abi::Pos) -> Option<BlockPos> {
    if !valid_world_position(pos, world.get_bottom_y(), world.get_top_y()) {
        return None;
    }
    let pos = crate::content::block_pos(pos);
    world.is_loaded(&pos).then_some(pos)
}

unsafe extern "C" fn rig_bone_position(
    raw: EntityRef,
    bone: Str,
    reporter: *const [u8; 16],
    out: *mut Vec3,
) -> bool {
    // SAFETY: entity, bone, optional reporter UUID and output are borrowed for the call.
    let (Some(base), bone, reporter, Some(out)) =
        (unsafe { (entity(raw), bone.str(), reporter.as_ref(), out.as_mut()) })
    else {
        return false;
    };
    let Some(position) = crate::player_actions::rig_bone_position(base, bone, reporter) else {
        return false;
    };
    *out = Vec3(position);
    true
}

unsafe extern "C" fn tame_status(raw: EntityRef, family: u8) -> i32 {
    // SAFETY: entity is borrowed for the call.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return -1;
    };
    match family {
        abi::tame_family::ABSTRACT_HORSE if mob.as_abstract_horse().is_some() => {
            i32::from(mob.is_tamed())
        }
        abi::tame_family::TAMABLE_ANIMAL => {
            mob.as_tamable().map_or(-1, |pet| i32::from(pet.is_tame()))
        }
        _ => -1,
    }
}

unsafe extern "C" fn leash_holder(raw: EntityRef) -> i32 {
    // SAFETY: the caller borrows the entity until this returns.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_mob)
        .and_then(|mob| mob.get_entity().get_leash_holder())
        .map_or(0, |holder| holder.get_entity().entity_id)
}

unsafe extern "C" fn ordered_to_sit(raw: EntityRef) -> bool {
    // SAFETY: the caller borrows the entity until this returns.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_mob)
        .is_some_and(pumpkin_core::entity::mob::Mob::ordered_to_sit)
}

unsafe extern "C" fn controlling_passenger(raw: EntityRef) -> i32 {
    // SAFETY: the caller borrows the entity until this returns.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_controlling_passenger)
        .map_or(0, |rider| rider.get_entity().entity_id)
}

unsafe extern "C" fn pet_owner(raw: EntityRef, out: *mut [u8; 16]) -> bool {
    // SAFETY: entity and output are borrowed for the call.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(owner) = base
        .get_mob()
        .and_then(pumpkin_core::entity::mob::Mob::get_owner_uuid)
    else {
        return false;
    };
    *out = *owner.as_bytes();
    true
}

unsafe extern "C" fn native_angry(raw: EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this synchronous observation.
    (unsafe { entity(raw) })
        .and_then(EntityBase::get_mob)
        .and_then(pumpkin_core::entity::mob::Mob::as_neutral)
        .map_or(-1, |mob| i32::from(mob.is_angry()))
}

unsafe extern "C" fn update_native_pet(
    raw: EntityRef,
    owner: *const [u8; 16],
    sitting: bool,
) -> bool {
    // SAFETY: both the logical mob and the UUID are borrowed for the call.
    let (Some(base), Some(owner)) = (
        (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some()),
        unsafe { owner.as_ref() },
    ) else {
        return false;
    };
    let Some(mob) = base.get_mob() else {
        return false;
    };
    let owner = uuid::Uuid::from_bytes(*owner);
    if owner.is_nil() {
        return false;
    }
    let Some(pet) = mob.as_tamable() else {
        // AbstractHorse overrides Mob's owner and tame queries. Its logical
        // sitting flag alone can't make the owner visible to goals or the SDK.
        if let Some(horse) = mob.as_abstract_horse() {
            if horse.get_owner() != Some(owner) {
                horse.set_owner(Some(owner));
            }
            if !mob.is_tamed() {
                horse.set_tamed(true);
            }
        }
        mob.get_mob_entity().set_logical_pet(owner, sitting);
        return true;
    };
    if pet.get_owner() != Some(owner) {
        pet.set_owner(Some(owner));
    }
    if !pet.is_tame() {
        pet.set_tame(true);
    }
    if pet.is_ordered_to_sit() != sitting {
        pet.set_ordered_to_sit(sitting);
    }
    if pet.is_in_sitting_pose() != sitting {
        pet.set_in_sitting_pose(sitting);
    }
    true
}

unsafe extern "C" fn team(raw: EntityRef, out: Sink) -> bool {
    // SAFETY: the entity and sink are borrowed for this call.
    let Some(name) = (unsafe { entity(raw) }).and_then(EntityBase::get_team_name) else {
        return false;
    };
    // SAFETY: the sink copies the borrowed name synchronously.
    unsafe { (out.put)(out.ctx, 0, Str::new(name.as_bytes())) };
    true
}

unsafe extern "C" fn allied(raw: EntityRef, other: EntityRef) -> bool {
    // SAFETY: both entities are borrowed for the call.
    let (Some(base), Some(other)) = (unsafe { entity(raw) }, unsafe { entity(other) }) else {
        return false;
    };
    base.is_allied_to(other)
}

unsafe extern "C" fn set_seat_offset(raw: EntityRef, index: usize, offset: Vec3) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if registered_kind(base).is_none()
        || index >= 16
        || !offset.0.iter().all(|v| v.is_finite() && v.abs() <= 64.0)
    {
        return false;
    }
    base.get_entity().set_custom_seat(index, offset.0);
    true
}

unsafe extern "C" fn set_rider_offset(raw: EntityRef, vehicle: i32, offset: Vec3) -> bool {
    // SAFETY: the rider is borrowed for the call.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    base.get_entity().set_rider_offset(vehicle, offset.0)
}

unsafe extern "C" fn configure_stable_seats(
    raw: EntityRef,
    offsets: *const Vec3,
    count: usize,
) -> bool {
    // SAFETY: the mob handle is borrowed for the call.
    let Some(base) = (unsafe { entity(raw) }).filter(|b| registered_kind(*b).is_some()) else {
        return false;
    };
    if count == 0 || count > 16 || offsets.is_null() || base.get_entity().is_removed() {
        return false;
    }
    // SAFETY: the caller supplies count borrowed Vec3 values.
    let offsets = unsafe { std::slice::from_raw_parts(offsets, count) };
    if !offsets
        .iter()
        .all(|v| v.0.iter().all(|n| n.is_finite() && n.abs() <= 64.0))
    {
        return false;
    }
    let base = base.get_entity();
    if !base.configure_stable_seats(count) {
        return false;
    }
    for (index, offset) in offsets.iter().enumerate() {
        base.set_custom_seat(index, offset.0);
    }
    true
}

unsafe extern "C" fn mount_stable_seat(raw: EntityRef, rider: EntityRef, seat: usize) -> bool {
    // SAFETY: both handles are borrowed for this call.
    let (Some(base), Some(rider)) = (
        (unsafe { entity(raw) }).filter(|b| registered_kind(*b).is_some()),
        unsafe { entity(rider) },
    ) else {
        return false;
    };
    let base = base.get_entity();
    if base.is_removed()
        || rider.get_entity().is_removed()
        || !Arc::ptr_eq(&base.world.load(), &rider.get_entity().world.load())
    {
        return false;
    }
    crate::entities::start_riding_in_exact_seat(rider, base, true, seat)
}

unsafe extern "C" fn stable_passenger_seat(raw: EntityRef, rider: i32) -> i32 {
    // SAFETY: the handle is borrowed for this call.
    (unsafe { entity(raw) })
        .filter(|b| registered_kind(*b).is_some())
        .and_then(|b| b.get_entity().passenger_seat(rider))
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(-1)
}

unsafe extern "C" fn mob_clicked_hit(raw: EntityRef, out: *mut Vec3) -> bool {
    // SAFETY: the handle is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }).filter(|b| registered_kind(*b).is_some()) else {
        return false;
    };
    let Some(hit) = crate::native_entity::clicked_hit_for(base.get_entity().entity_id) else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    // SAFETY: the caller supplies a non-null writable output.
    unsafe { out.write(Vec3(hit)) };
    true
}

unsafe extern "C" fn set_dismount_offsets(
    raw: EntityRef,
    offsets: *const Vec3,
    count: usize,
) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if registered_kind(base).is_none() || count > 512 || (count != 0 && offsets.is_null()) {
        return false;
    }
    let offsets = if count == 0 {
        &[]
    } else {
        // SAFETY: a nonempty input is borrowed from the mod for the call.
        unsafe { std::slice::from_raw_parts(offsets, count) }
    };
    if !offsets
        .iter()
        .all(|v| v.0.iter().all(|n| n.is_finite() && n.abs() <= 64.0))
    {
        return false;
    }
    base.get_entity()
        .set_custom_dismount(offsets.iter().map(|v| v.0).collect());
    true
}

unsafe extern "C" fn set_ground_side_dismount(raw: EntityRef) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if registered_kind(base).is_none() {
        return false;
    }
    base.get_entity().set_ground_side_dismount();
    true
}

unsafe extern "C" fn last_hurt_mob(raw: EntityRef, timestamp: *mut i64) -> i32 {
    // SAFETY: the entity is borrowed for this call.
    let Some((id, game_time)) = (unsafe { entity(raw) })
        .and_then(EntityBase::get_living_entity)
        .and_then(pumpkin_core::entity::living::LivingEntity::get_last_hurt_mob)
    else {
        return -1;
    };
    // SAFETY: a non-null output slot is writable for the call.
    if let Some(out) = unsafe { timestamp.as_mut() } {
        *out = game_time;
    }
    id
}

unsafe extern "C" fn last_hurt_by_mob(raw: EntityRef, timestamp: *mut i64) -> i32 {
    // SAFETY: the entity is borrowed for this call.
    let Some((id, game_time)) = (unsafe { entity(raw) })
        .and_then(EntityBase::get_living_entity)
        .and_then(pumpkin_core::entity::living::LivingEntity::get_last_hurt_by_mob_game_time)
    else {
        return -1;
    };
    // SAFETY: a non-null output slot is writable for the call.
    if let Some(out) = unsafe { timestamp.as_mut() } {
        *out = game_time;
    }
    id
}

unsafe extern "C" fn remember_attacker(raw: EntityRef, attacker: EntityRef) -> bool {
    // SAFETY: both handles are borrowed for this call.
    let (Some(victim), Some(attacker)) = (unsafe { entity(raw) }, unsafe { entity(attacker) })
    else {
        return false;
    };
    let Some(living) = victim.get_living_entity() else {
        return false;
    };
    if attacker.get_living_entity().is_none() {
        return false;
    }
    living.set_last_hurt_by_mob(Some(attacker));
    true
}

unsafe extern "C" fn kill_credit(raw: EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_living_entity)
        .and_then(pumpkin_core::entity::living::LivingEntity::get_kill_credit)
        .map_or(-1, |credit| credit.get_entity().entity_id)
}

unsafe extern "C" fn player_sleeping(raw: EntityRef) -> i32 {
    // SAFETY: the entity is borrowed for this call.
    unsafe { entity(raw) }
        .and_then(EntityBase::get_player)
        .map_or(-1, |player| i32::from(player.is_sleeping()))
}

unsafe extern "C" fn award_experience(raw: WorldRef, position: Vec3, amount: u32) -> bool {
    if amount == 0 || !position.0.iter().all(|v| v.is_finite()) {
        return false;
    }
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return false;
    };
    let [x, y, z] = position.0;
    pumpkin_core::entity::experience_orb::ExperienceOrbEntity::spawn(
        &world,
        Vector3::new(x, y, z),
        amount,
    );
    true
}

pub fn custom_stat_id(stat: &str) -> Option<i32> {
    static STATS: std::sync::OnceLock<Option<serde_json::Value>> = std::sync::OnceLock::new();
    STATS
        .get_or_init(|| serde_json::from_str(include_str!("../../pumpkin/assets/stats.json")).ok())
        .as_ref()
        .and_then(|stats| stats["minecraft:custom"]["entries"][stat]["id"].as_i64())
        .and_then(|id| i32::try_from(id).ok())
}

unsafe extern "C" fn award_stat(raw: EntityRef, category: Str, stat: Str, amount: i32) -> bool {
    use pumpkin_data::statistic::StatisticCategory;
    // SAFETY: all inputs are borrowed for this call.
    let (Some(player), Some(category), stat) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        StatisticCategory::from_registry_key(unsafe { category.str() }),
        unsafe { stat.str() },
    ) else {
        return false;
    };
    if amount <= 0 {
        return false;
    }
    let Some(id) = stat_id(category, stat) else {
        return false;
    };
    player.increment_stat(category, id, amount);
    true
}

pub fn stat_id(category: pumpkin_data::statistic::StatisticCategory, stat: &str) -> Option<i32> {
    use pumpkin_data::statistic::StatisticCategory;
    match category {
        StatisticCategory::Custom => custom_stat_id(stat),
        StatisticCategory::Killed | StatisticCategory::KilledBy => {
            EntityType::from_name(stat.strip_prefix("minecraft:").unwrap_or(stat))
                .map(|kind| i32::from(kind.id))
        }
        StatisticCategory::Mined => {
            pumpkin_data::Block::from_registry_key(stat).map(|block| i32::from(block.id.as_u16()))
        }
        _ => pumpkin_data::item::Item::from_registry_key(stat).map(|item| i32::from(item.id)),
    }
}

unsafe extern "C" fn boolean_gamerule(raw: WorldRef, rule: Str) -> i32 {
    use pumpkin_data::game_rules::{GameRule, GameRuleValue};
    static RULES: LazyLock<HashMap<String, GameRule>> = LazyLock::new(|| {
        GameRule::all()
            .iter()
            .map(|rule| (rule.to_string(), rule.clone()))
            .collect()
    });
    // SAFETY: both inputs are borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return -1;
    };
    // SAFETY: the string is borrowed for this call.
    let name = unsafe { rule.str() };
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let Some(rule) = RULES.get(name) else {
        return -1;
    };
    match world.get_game_rule(rule) {
        GameRuleValue::Bool(value) => i32::from(value),
        GameRuleValue::Int(_) => -1,
    }
}

pub static MOB_LOOT: abi::MobLootV1 = abi::MobLootV1 {
    size: size_of::<abi::MobLootV1>(),
    suppress: suppress_loot,
    select_default: select_default_loot,
    killer_looting_bonus: register_killer_looting_bonus,
    append_death: append_death_loot,
    defer_death_drops,
    prepare_delayed_items,
    on_kill: crate::mob_ai::on_kill,
    set_immediate_death_drop_flags,
    finish_barter,
    drop_paid_stack: crate::player_transactions::drop_paid_mob_stack,
    release_deferred_item,
};

unsafe extern "C" fn release_deferred_item(raw: EntityRef, position: Vec3, velocity: Vec3) -> bool {
    // SAFETY: the mod borrows this entity during its synchronous death callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let actor = base.get_entity();
    if !crate::mob_ai::in_death_tick(actor.entity_id) || registered_kind(base).is_none() {
        return false;
    }
    let origin = actor.pos.load();
    let [x, y, z] = position.0;
    let at = Vector3::new(x, y, z);
    let [x, y, z] = velocity.0;
    let motion = Vector3::new(x, y, z);
    [at.x - origin.x, at.y - origin.y, at.z - origin.z]
        .into_iter()
        .all(|axis| axis.is_finite() && axis.abs() <= 16.0)
        && velocity
            .0
            .into_iter()
            .all(|axis| axis.is_finite() && axis.abs() <= 4.0)
        && base
            .get_living_entity()
            .is_some_and(|living| living.release_one_deferred_item(at, motion))
}

unsafe extern "C" fn finish_barter(raw: EntityRef, table: Str) -> bool {
    use pumpkin_core::world::loot::{LootContextParameters, generate_loot_from_handle};
    use pumpkin_data::data_component_impl::EquipmentSlot;
    use pumpkin_data::item_stack::ItemStack;

    if table.len == 0 || table.len > 256 {
        return false;
    }
    // SAFETY: the synchronous mob tick supplies the mob handle and the table id.
    let (Some(base), Ok(table)) = (
        unsafe { entity(raw) },
        std::str::from_utf8(unsafe { table.bytes() }),
    ) else {
        return false;
    };
    let (Some(living), Some(_)) = (base.get_living_entity(), base.get_mob()) else {
        return false;
    };
    if living.held_item(base).is_empty() {
        return false;
    }
    let entity = base.get_entity();
    let world = entity.world.load();
    let drops = world.get_loot_table(table).map_or_else(Vec::new, |table| {
        let params = LootContextParameters {
            world: Some(&world),
            this_entity: Some(base),
            ..Default::default()
        };
        generate_loot_from_handle(&table, pumpkin_util::random::get_seed() as i64, &params)
    });
    let mutation = entity.checkpoint_mutation();
    crate::equipment::apply_living_equipment(
        living,
        &EquipmentSlot::MAIN_HAND,
        ItemStack::EMPTY.clone(),
        false,
    );
    drop(mutation);
    for stack in drops {
        if !stack.is_empty() {
            entity.spawn_at_location(stack);
        }
    }
    true
}

unsafe extern "C" fn append_death_loot(raw: EntityRef, table: Str) -> bool {
    // SAFETY: the entity and table id are borrowed for this callback.
    let (Some(base), table) = ((unsafe { entity(raw) }), unsafe { table.str() }) else {
        return false;
    };
    let (Some(mob), Some(kind)) = (base.get_mob(), registered_kind(base)) else {
        return false;
    };
    if !crate::mob_ai::in_death_callback(base.get_entity().entity_id)
        || !crate::valid_id(table)
        || table.split_once(':').map(|(ns, _)| ns) != kind.split_once(':').map(|(ns, _)| ns)
    {
        return false;
    }
    let mut extra = mob
        .get_mob_entity()
        .extra_death_loot_tables
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if extra.len() >= 16 || extra.iter().any(|id| id == table) {
        return false;
    }
    extra.push(table.to_owned());
    true
}

unsafe extern "C" fn defer_death_drops(
    raw: EntityRef,
    flags: u8,
    pickup_delay: u8,
    experience: u16,
) -> bool {
    use abi::death_drop_flags as f;
    // SAFETY: the entity is borrowed for this callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    flags & !f::ALL == 0
        && flags & (f::UNLIMITED_LIFETIME | f::EXTENDED_LIFETIME)
            != f::UNLIMITED_LIFETIME | f::EXTENDED_LIFETIME
        && base.get_living_entity().is_some_and(|living| {
            living.defer_death_loot(pumpkin_core::entity::living::DeathDropOptions {
                no_gravity: flags & f::NO_GRAVITY != 0,
                glowing: flags & f::GLOWING != 0,
                unlimited_lifetime: flags & f::UNLIMITED_LIFETIME != 0,
                extended_lifetime: flags & f::EXTENDED_LIFETIME != 0,
                pickup_delay,
                experience_override: (experience != u16::MAX).then_some(experience),
                immediate_experience: flags & f::IMMEDIATE_EXPERIENCE != 0,
            })
        })
}

unsafe extern "C" fn set_immediate_death_drop_flags(raw: EntityRef, flags: u8) -> bool {
    use abi::item_entity_flags as f;
    // SAFETY: the entity is borrowed for this callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    if flags == 0
        || flags & !f::ALL != 0
        || !crate::mob_ai::in_death_callback(base.get_entity().entity_id)
    {
        return false;
    }
    base.get_living_entity().is_some_and(|living| {
        living.set_immediate_death_drop_options(
            pumpkin_core::entity::living::ImmediateDeathDropOptions {
                glowing: flags & f::GLOWING != 0,
                extended_lifetime: flags & f::EXTENDED_LIFETIME != 0,
            },
        )
    })
}

unsafe extern "C" fn prepare_delayed_items(raw: EntityRef, out: *mut abi::Pos) -> bool {
    // SAFETY: the entity and writable output are borrowed for this call.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(living) = base
        .get_living_entity()
        .filter(|_| registered_kind(base).is_some())
    else {
        return false;
    };
    let entity = base.get_entity();
    let world = entity.world.load();
    let pos = entity.block_pos.load();
    let min = world.dimension.min_y;
    let max = min + world.dimension.height - 2;
    let mut cell = abi::Pos {
        x: pos.0.x,
        y: pos.0.y.clamp(min, max),
        z: pos.0.z,
    };
    while let Some(state) = world.get_block_state_if_loaded(&crate::content::block_pos(cell)) {
        if state.replaceable() {
            let position = Vector3::new(
                f64::from(cell.x) + 0.5,
                f64::from(cell.y),
                f64::from(cell.z) + 0.5,
            );
            if living.move_delayed_death_items(position) {
                *out = cell;
                return true;
            }
            return false;
        }
        if cell.y == max {
            break;
        }
        cell.y += 1;
    }
    false
}

unsafe extern "C" fn register_killer_looting_bonus(reg: Reg, kind: Str, bonus: u32) -> i32 {
    // SAFETY: the registration and kind are borrowed for this callback.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    if bonus == 0 || bonus > i32::MAX as u32 {
        return code::INVALID_DEFINITION;
    }
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.killer_looting_bonus.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.killer_looting_bonus = Some(bonus);
    code::OK
}

pub fn killer_looting_bonus(base: &dyn EntityBase) -> u32 {
    registered_kind(base)
        .and_then(|kind| types().get(kind).and_then(|mob| mob.killer_looting_bonus))
        .unwrap_or(0)
}

unsafe extern "C" fn select_default_loot(raw: EntityRef, table: Str) -> bool {
    // SAFETY: the entity and table id are borrowed for this callback.
    let (Some(base), table) = ((unsafe { entity(raw) }), unsafe { table.str() }) else {
        return false;
    };
    let (Some(mob), Some(kind)) = (base.get_mob(), registered_kind(base)) else {
        return false;
    };
    let Some((namespace, path)) = kind.split_once(':') else {
        return false;
    };
    if !crate::valid_id(table) || !table.starts_with(&format!("{namespace}:entities/")) {
        return false;
    }
    let expected = format!("{namespace}:entities/{path}");
    let mut loot = mob
        .get_mob_entity()
        .death_loot_table
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if loot.as_deref() != Some(expected.as_str()) {
        return false;
    }
    *loot = Some(table.to_owned());
    true
}

unsafe extern "C" fn suppress_loot(raw: EntityRef) -> bool {
    // SAFETY: the entity is borrowed for this callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    registered_kind(base).is_some() && suppress_native_loot(base)
}

pub fn suppress_native_loot(base: &dyn EntityBase) -> bool {
    let Some(mob) = base.get_mob() else {
        return false;
    };
    *mob.get_mob_entity()
        .death_loot_table
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some("minecraft:empty".to_owned());
    true
}

pub static MOB_STORAGE: abi::MobStorageV1Clone =
    mob_storage_prefix(size_of::<abi::MobStorageV1Clone>());

pub static MOB_STORAGE_V2: abi::MobStorageV2 = abi::MobStorageV2 {
    base: mob_storage_prefix(size_of::<abi::MobStorageV2>()),
    storable_mob,
    restore_archive: restore_mob_archive,
};

pub static MOB_STORAGE_V3: abi::MobStorageV3 = abi::MobStorageV3 {
    base: abi::MobStorageV2 {
        base: mob_storage_prefix(size_of::<abi::MobStorageV3>()),
        storable_mob,
        restore_archive: restore_mob_archive,
    },
    snapshot_living_root,
};

const fn mob_storage_prefix(size: usize) -> abi::MobStorageV1Clone {
    abi::MobStorageV1Clone {
        base: abi::MobStorageV1Lookup {
            base: abi::MobStorageV1Transfer {
                base: abi::MobStorageV1 {
                    size,
                    save: save_mob,
                    restore: restore_mob,
                },
                transfer: transfer_mob,
            },
            lookup: lookup_mob,
        },
        clone_snapshot: clone_mob_snapshot,
    }
}

unsafe extern "C" fn storable_mob(raw: EntityRef) -> u8 {
    // SAFETY: the entity is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return 0;
    };
    let entity = base.get_entity();
    let kind = entity.entity_type;
    if !kind.saveable
        || kind.attributes.is_empty()
        || kind == &EntityType::PLAYER
        || base.get_living_entity().is_none()
        || !entity.is_alive()
        || entity.is_removed()
        || entity.has_vehicle()
        || entity.has_passengers()
        || entity.pose.load() == EntityPose::Sleeping
        || (entity.get_custom_data(NAMESPACE, TYPE_KEY).is_some()
            && registered_kind(base).is_none())
    {
        return 0;
    }
    if kind.is_enemy || kind.category == &MobCategory::MONSTER {
        2
    } else {
        1
    }
}

fn snapshot_carrier(kind: &str) -> Option<&'static EntityType> {
    types().get(kind).map(|entry| entry.carrier).or_else(|| {
        vanilla(kind.strip_prefix("minecraft:")?)
            .filter(|ty| ty.saveable && *ty != &EntityType::PLAYER && !ty.attributes.is_empty())
    })
}

// Serialize transfers so two simultaneous recalls cannot move the same UUID twice.
static TRANSFER: Mutex<()> = Mutex::new(());

unsafe extern "C" fn lookup_mob(
    raw: WorldRef,
    id: *const [u8; 16],
    out_chunk: *mut [i32; 2],
    out_dimension: Sink,
) -> i32 {
    if id.is_null() || out_chunk.is_null() {
        return -1;
    }
    // SAFETY: the caller borrows the world and UUID for this call.
    let Some(server) = (unsafe { world(raw) }).and_then(|world| world.server.upgrade()) else {
        return -1;
    };
    // SAFETY: the caller supplies a readable UUID for this call.
    let id = Uuid::from_bytes(unsafe { *id });
    let Ok(transfer) = TRANSFER.try_lock() else {
        return -1;
    };
    let worlds = server.worlds.load();
    // A tree cannot disappear between two world observations while it is moving.
    let Some(gates) = worlds
        .iter()
        .map(|level| level.try_entity_checkpoint())
        .collect::<Option<Vec<_>>>()
    else {
        return -1;
    };
    let mut found = None;
    for level in worlds.iter() {
        let Some((live, dormant)) = level.entity_uuid_locations(id) else {
            return -1;
        };
        for (status, locations) in [(1, live), (2, dormant)] {
            for chunk in locations {
                let Some(dimension) = crate::menu_checkpoint::dimension_key(level) else {
                    return -1;
                };
                if found
                    .replace((status, [chunk.x, chunk.y], dimension))
                    .is_some()
                {
                    return -1;
                }
            }
        }
    }
    let Some((status, chunk, dimension)) = found else {
        return 0;
    };
    drop(gates);
    drop(transfer);
    // SAFETY: outputs are borrowed for this synchronous call; sink copies bytes.
    unsafe {
        *out_chunk = chunk;
        (out_dimension.put)(out_dimension.ctx, 0, Str::new(dimension.as_bytes()));
        status
    }
}

unsafe extern "C" fn transfer_mob(raw: EntityRef, destination: WorldRef, at: Vec3) -> i32 {
    // SAFETY: entity and destination are live for this call.
    let (Some(base), Some(destination)) = (
        unsafe { entity(raw) },
        unsafe { world(destination) }.and_then(shared),
    ) else {
        return -1;
    };
    let Some(kind) = registered_kind(base) else {
        return -1;
    };
    let Some(carrier) = types().get(kind).map(|ty| ty.carrier) else {
        return -1;
    };
    let Ok(_lock) = TRANSFER.try_lock() else {
        return -1;
    };
    let original = base.get_entity();
    let source = original.world.load_full();
    let [x, y, z] = at.0;
    let cell = BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
    if Arc::ptr_eq(&source, &destination)
        || !at.0.into_iter().all(f64::is_finite)
        || !original.is_alive()
        || original.removed.load(Ordering::Acquire)
        || !destination.is_loaded(&cell)
        || destination.entity_uuid_present_or_unknown(original.entity_uuid)
        || source.get_entity_by_uuid(original.entity_uuid).is_none()
    {
        return -1;
    }
    let mut saved = NbtCompound::new();
    base.write_nbt(&mut saved);
    saved.child_tags.remove("Passengers");
    saved.put(
        "Pos",
        NbtTag::List(at.0.into_iter().map(NbtTag::Double).collect()),
    );
    saved.put("Motion", NbtTag::List(vec![NbtTag::Double(0.0); 3]));
    saved.put_bool("OnGround", false);
    saved.put_double("fall_distance", 0.0);
    let moved = load_entity(carrier, Vector3::new(x, y, z), &saved, &destination);
    let moved_base = moved.get_entity();
    if moved_base.entity_uuid != original.entity_uuid
        || registered_kind(moved.as_ref()) != Some(kind)
        || !moved_base.is_alive()
        || !destination.no_collision(moved.as_ref(), moved_base.bounding_box.load())
    {
        return -1;
    }
    let id = moved_base.entity_id;
    // Commit the destination first: a spawn veto must leave the source intact.
    if !destination.spawn_entity(moved) {
        return -1;
    }
    source.remove_entity(base);
    id
}

unsafe extern "C" fn save_mob(raw: EntityRef, out: Sink) -> bool {
    // SAFETY: the entity is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| base.get_entity().is_alive()) else {
        return false;
    };
    let vanilla = replacement_root(base);
    if storage_kind(base).is_none() && !vanilla {
        return false;
    }
    if vanilla
        && (base.get_entity().has_passengers()
            || base.get_entity().has_vehicle()
            || base.get_entity().pose.load() == EntityPose::Sleeping)
    {
        return false;
    }
    let mut saved = NbtCompound::new();
    base.write_nbt(&mut saved);
    saved.child_tags.remove("Passengers");
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the bytes and sink live through this synchronous call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

/// A snapshot is not permission to restore or remove a native actor. Keep the
/// original storage/transfer contract and its restricted kind checks untouched.
fn canonical_living_root_snapshot(
    saved: NbtCompound,
    carrier: &EntityType,
    id: Uuid,
) -> Option<Vec<u8>> {
    let kind = saved.get_string("id")?;
    if id.is_nil()
        || saved.get_uuid("UUID") != Some(id)
        || !kind.starts_with("minecraft:")
        || vanilla(kind) != Some(carrier)
        || saved.child_tags.contains_key("Passengers")
        || !matches!(
            saved.child_tags.get("Health"),
            Some(NbtTag::Float(health)) if health.is_finite() && *health > 0.0
        )
    {
        return None;
    }
    let bytes = Nbt::from(saved).write_canonical();
    (bytes.len() <= abi::MAX_STACK_BYTES).then(|| bytes.to_vec())
}

unsafe extern "C" fn snapshot_living_root(raw: EntityRef, out: Sink) -> bool {
    // SAFETY: the entity is borrowed by the caller for this synchronous request.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    // Same native eligibility predicate as the v2 storable-mob observation:
    // saveable living root, alive, registered or ordinary, no player, vehicle,
    // passengers or sleeping. Unlike v1 save, this never authorizes restoration.
    // SAFETY: raw is still borrowed by the caller for this synchronous request.
    if unsafe { storable_mob(raw) } == 0 {
        return false;
    }
    let entity = base.get_entity();
    let id = entity.entity_uuid;
    let kind = registered_kind(base);
    let mut saved = NbtCompound::new();
    base.write_nbt(&mut saved);
    let Some(bytes) = canonical_living_root_snapshot(saved, entity.entity_type, id) else {
        return false;
    };
    // Do not publish a snapshot of an actor that ceased to be eligible while
    // serializing; the recorded UUID and physical carrier must still be valid.
    // SAFETY: serialization did not consume the caller's synchronous entity borrow.
    if unsafe { storable_mob(raw) } == 0 || registered_kind(base) != kind {
        return false;
    }
    // SAFETY: the borrowed canonical bytes and caller's sink live for this call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

fn reidentify_snapshot(
    bytes: &[u8],
    original: Uuid,
    new: Uuid,
    carrier: &EntityType,
) -> Option<Vec<u8>> {
    if bytes.len() > abi::MAX_STACK_BYTES || original == new || new.is_nil() {
        return None;
    }
    let mut reader = Cursor::new(bytes);
    let mut saved = Nbt::read(&mut NbtReadHelperJava::new(&mut reader))
        .ok()?
        .root_tag;
    if reader.position() != bytes.len() as u64
        || saved.get_uuid("UUID") != Some(original)
        || vanilla(saved.get_string("id")?) != Some(carrier)
        || saved.child_tags.contains_key("Passengers")
    {
        return None;
    }
    saved.put_uuid("UUID", new);
    let bytes = Nbt::from(saved).write_canonical();
    (bytes.len() <= abi::MAX_STACK_BYTES).then(|| bytes.to_vec())
}

unsafe extern "C" fn clone_mob_snapshot(
    kind: Str,
    saved: Str,
    original: *const [u8; 16],
    uuid: *mut [u8; 16],
    out: Sink,
) -> bool {
    if original.is_null() || uuid.is_null() || saved.len > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: kind, snapshot and UUID buffers are borrowed for this call.
    let (kind, bytes, original) =
        unsafe { (kind.str(), saved.bytes(), Uuid::from_bytes(*original)) };
    let Some(carrier) = snapshot_carrier(kind) else {
        return false;
    };
    let new = Uuid::new_v4();
    let Some(bytes) = reidentify_snapshot(bytes, original, new, carrier) else {
        return false;
    };
    // SAFETY: the UUID output is valid for this synchronous call.
    unsafe { uuid.write(*new.as_bytes()) };
    // SAFETY: the sink and borrowed bytes are valid for this synchronous call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn restore_mob(raw: WorldRef, kind: Str, saved: Str, at: Vec3) -> i32 {
    if saved.len > abi::MAX_STACK_BYTES || !at.0.into_iter().all(f64::is_finite) {
        return -1;
    }
    // SAFETY: world, kind and NBT are borrowed for this call.
    let (Some(world), kind, bytes) =
        (unsafe { (world(raw).and_then(shared), kind.str(), saved.bytes()) })
    else {
        return -1;
    };
    restore_saved(&world, kind, bytes, at.0).unwrap_or(-1)
}

unsafe extern "C" fn restore_mob_archive(
    raw: WorldRef,
    kind: Str,
    saved: Str,
    at: Vec3,
    yaw: f32,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if saved.len == 0
        || saved.len > abi::MAX_STACK_BYTES
        || saved.ptr.is_null()
        || kind.len == 0
        || kind.len > 256
        || kind.ptr.is_null()
        || !yaw.is_finite()
        || !at.0.into_iter().all(f64::is_finite)
        || crate::saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: all descriptors are borrowed for this synchronous call.
    let (Some(world), kind, saved, Some(archive)) = (unsafe {
        (
            world(raw).and_then(shared),
            kind.str(),
            saved.bytes(),
            archive.as_ref(),
        )
    }) else {
        return false;
    };
    restore_archive_saved(&world, kind, saved, at.0, yaw, archive).is_some()
}

fn restore_archive_saved(
    world: &Arc<World>,
    kind: &str,
    bytes: &[u8],
    at: [f64; 3],
    yaw: f32,
    archive: &abi::OutputArchiveEdit,
) -> Option<()> {
    use crate::{
        block_output,
        menu_checkpoint::{self, DropPlan},
    };
    use pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent;

    let _lock = TRANSFER.try_lock().ok()?;
    if world
        .server
        .upgrade()?
        .plugin_manager
        .has_handlers::<EntitySpawnEvent>()
    {
        return None;
    }
    let carrier = snapshot_carrier(kind)?;
    let (mob, mut record) =
        prepare_mob_restore(world, kind, carrier, bytes, at, RestoreMode::Archive(yaw))?;
    mob.get_living_entity()?;
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    let plan = DropPlan {
        dimension: menu_checkpoint::dimension_key(world)?,
        record,
    };
    block_output::commit_archive_drop(world, block_output::archive_edit(archive)?, &plan)
}

fn restore_saved(world: &Arc<World>, kind: &str, bytes: &[u8], at: [f64; 3]) -> Option<i32> {
    // Share the transfer gate; a reentrant spawn hook must fail rather than
    // deadlock or publish another copy of the same saved identity.
    let _lock = TRANSFER.try_lock().ok()?;
    let mob = prepare_saved_mob(world, kind, bytes, at)?;
    let id = mob.get_entity().entity_id;
    (world.spawn_entity(mob) && world.get_entity_by_id(id).is_some()).then_some(id)
}

fn prepare_saved_mob(
    world: &Arc<World>,
    kind: &str,
    bytes: &[u8],
    at: [f64; 3],
) -> Option<Arc<dyn EntityBase>> {
    if bytes.len() > abi::MAX_STACK_BYTES || !at.iter().all(|coordinate| coordinate.is_finite()) {
        return None;
    }
    let carrier = if kind == "minecraft:villager" {
        &EntityType::VILLAGER
    } else {
        types().get(kind)?.carrier
    };
    let (mob, _) = prepare_mob_restore(world, kind, carrier, bytes, at, RestoreMode::Saved)?;
    Some(mob)
}

#[derive(Clone, Copy)]
enum RestoreMode {
    Saved,
    Archive(f32),
    Container { creative: bool },
}

fn prepare_mob_restore(
    world: &Arc<World>,
    kind: &str,
    carrier: &'static EntityType,
    bytes: &[u8],
    at: [f64; 3],
    mode: RestoreMode,
) -> Option<(Arc<dyn EntityBase>, NbtCompound)> {
    let [x, y, z] = at;
    let cell = BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
    if !world.is_loaded(&cell) {
        return None;
    }
    let fresh_container = bytes.is_empty()
        && matches!(mode, RestoreMode::Container { .. })
        && kind.starts_with("minecraft:");
    let mut saved = if fresh_container {
        let mut fresh = NbtCompound::new();
        fresh.put_string("id", kind.to_owned());
        fresh.put_uuid("UUID", Uuid::new_v4());
        fresh
    } else {
        let mut reader = Cursor::new(bytes);
        let mut record = Nbt::read(&mut NbtReadHelperJava::new(&mut reader))
            .ok()?
            .root_tag;
        if reader.position() != bytes.len() as u64
            || matches!(mode, RestoreMode::Container { .. }) && record.get_uuid("UUID")?.is_nil()
        {
            return None;
        }
        if matches!(mode, RestoreMode::Container { creative: true }) {
            record.put_uuid("UUID", Uuid::new_v4());
        }
        record
    };
    let uuid = saved.get_uuid("UUID")?;
    if vanilla(saved.get_string("id")?) != Some(carrier)
        || crate::saved_data::drop_pending(world, uuid)
        || (!matches!(mode, RestoreMode::Saved) || kind == "minecraft:villager")
            && saved.get("Passengers").is_some()
    {
        return None;
    }
    let server = world.server.upgrade()?;
    let worlds = server.worlds.load();
    // Hold the absence check through publication so a transfer or a chunk
    // activation cannot move this UUID past the restore.
    let _gates = worlds
        .iter()
        .map(|level| level.try_entity_checkpoint())
        .collect::<Option<Vec<_>>>()?;
    if worlds
        .iter()
        .any(|level| level.entity_uuid_present_or_unknown(uuid))
    {
        return None;
    }
    saved.child_tags.remove("Passengers");
    saved.put(
        "Pos",
        NbtTag::List(at.into_iter().map(NbtTag::Double).collect()),
    );
    saved.put("Motion", NbtTag::List(vec![NbtTag::Double(0.0); 3]));
    saved.put_bool("OnGround", false);
    saved.put_double("fall_distance", 0.0);
    if let RestoreMode::Archive(yaw) = mode {
        saved.put(
            "Rotation",
            NbtTag::List(vec![NbtTag::Float(yaw), NbtTag::Float(0.0)]),
        );
    }
    let mob = load_entity(carrier, Vector3::new(x, y, z), &saved, world);
    if fresh_container {
        // Some mobs apply size-dependent attributes after reading living health.
        let living = mob.get_living_entity()?;
        living.set_health(living.get_max_health());
    }
    let base = mob.get_entity();
    let kind_matches = if !matches!(mode, RestoreMode::Saved) && kind.starts_with("minecraft:") {
        base.get_custom_data(NAMESPACE, TYPE_KEY).is_none()
    } else {
        storage_kind(mob.as_ref()) == Some(kind)
    };
    if base.entity_uuid != uuid
        || !kind_matches
        || !base.is_alive()
        || !world.no_collision(mob.as_ref(), base.bounding_box.load())
    {
        return None;
    }
    Some((mob, saved))
}

pub fn restore_from_container(
    player: &pumpkin_core::entity::player::Player,
    hands: crate::interaction::ItemHands,
    edit: crate::player_transactions::Edit,
    kind: &str,
    saved: &[u8],
    at: [f64; 3],
    copy_in_creative: bool,
) -> bool {
    let (Ok(_lock), Some(carrier)) = (TRANSFER.try_lock(), snapshot_carrier(kind)) else {
        return false;
    };
    let world = player.world();
    let mode = RestoreMode::Container {
        creative: copy_in_creative,
    };
    let Some((mob, _)) = prepare_mob_restore(&world, kind, carrier, saved, at, mode) else {
        return false;
    };
    crate::player_transactions::publish_mob_with_hand_edit(&world, player, hands, edit, &*mob)
}

pub fn restore_from_hand(
    player: &pumpkin_core::entity::player::Player,
    hands: crate::interaction::ItemHands,
    slot: usize,
    before: pumpkin_data::item_stack::ItemStack,
    kind: &str,
    saved: &[u8],
    at: [f64; 3],
) -> bool {
    let Ok(_lock) = TRANSFER.try_lock() else {
        return false;
    };
    let world = player.world();
    let Some(mob) = prepare_saved_mob(&world, kind, saved, at) else {
        return false;
    };
    crate::player_transactions::publish_mob_from_hand(&world, player, hands, slot, before, &*mob)
}

pub fn restore_from_dispenser(
    world: &Arc<World>,
    position: BlockPos,
    slot: usize,
    expected: &pumpkin_data::item_stack::ItemStack,
    kind: &str,
    saved: &[u8],
    at: [f64; 3],
) -> bool {
    let Ok(_lock) = TRANSFER.try_lock() else {
        return false;
    };
    let Some(mob) = prepare_saved_mob(world, kind, saved, at) else {
        return false;
    };
    crate::player_transactions::publish_mob_from_container(world, position, slot, expected, &*mob)
}

pub static MOB_HEALTH: abi::MobHealthV1 = abi::MobHealthV1 {
    size: size_of::<abi::MobHealthV1>(),
    set_health,
    set_attribute_base,
    set_death_animation_ticks,
};

pub static ATTRIBUTE_MODIFIERS: abi::AttributeModifiersV1 = abi::AttributeModifiersV1 {
    size: size_of::<abi::AttributeModifiersV1>(),
    set: set_named_modifier,
    remove: remove_named_modifier,
};

fn valid_modifier_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    id.len() <= 256
        && !namespace.is_empty()
        && !path.is_empty()
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
}

unsafe extern "C" fn set_named_modifier(
    raw: EntityRef,
    attribute: Str,
    id: Str,
    amount: f64,
    operation: u8,
    permanent: bool,
) -> bool {
    let operation = match operation {
        abi::ATTRIBUTE_ADD_VALUE => ModifierOperation::Add,
        abi::ATTRIBUTE_ADD_MULTIPLIED_BASE => ModifierOperation::MultiplyBase,
        abi::ATTRIBUTE_ADD_MULTIPLIED_TOTAL => ModifierOperation::MultiplyTotal,
        _ => return false,
    };
    // SAFETY: both strings and the entity are borrowed for the call.
    let (attribute, id, living) = unsafe {
        (
            attribute_from_name(attribute.str()),
            id.str(),
            entity(raw).and_then(EntityBase::get_living_entity),
        )
    };
    if !amount.is_finite() || !valid_modifier_id(id) {
        return false;
    }
    match (attribute, living) {
        (Some(attribute), Some(living)) => {
            living.set_named_attribute_modifier(attribute, id, amount, operation, permanent)
        }
        _ => false,
    }
}

unsafe extern "C" fn remove_named_modifier(raw: EntityRef, attribute: Str, id: Str) -> bool {
    // SAFETY: both strings and the entity are borrowed for the call.
    let (attribute, id, living) = unsafe {
        (
            attribute_from_name(attribute.str()),
            id.str(),
            entity(raw).and_then(EntityBase::get_living_entity),
        )
    };
    if !valid_modifier_id(id) {
        return false;
    }
    match (attribute, living) {
        (Some(attribute), Some(living)) => living.remove_named_attribute_modifier(attribute, id),
        _ => false,
    }
}

pub static MOB_LIFECYCLE: abi::MobLifecycleV1FallDamageReduction =
    abi::MobLifecycleV1FallDamageReduction {
        base: abi::MobLifecycleV1WitchCarrier {
            base: mob_lifecycle_prefix(size_of::<abi::MobLifecycleV1FallDamageReduction>()),
            suppress_witch_self_drink,
        },
        set_fall_damage_reduction,
    };

const fn mob_lifecycle_prefix(size: usize) -> abi::MobLifecycleV1Push {
    abi::MobLifecycleV1Push {
        base: abi::MobLifecycleV1Environment {
            base: abi::MobLifecycleV1Policies {
                base: abi::MobLifecycleV1Control {
                    base: abi::MobLifecycleV1MonsterCategory {
                        base: abi::MobLifecycleV1Classification {
                            base: abi::MobLifecycleV1Physics {
                                base: abi::MobLifecycleV1 {
                                    size,
                                    configure: configure_lifecycle,
                                    age: native_age,
                                    name: native_name,
                                    attribute_base: native_attribute_base,
                                },
                                configure_physics,
                                set_pose: set_mob_pose,
                                set_no_physics: set_mob_no_physics,
                                move_relative: move_mob_relative,
                                block_slipperiness,
                                travel_state: mob_travel_state,
                            },
                            no_ai: native_no_ai,
                            monster_class: native_monster_class,
                        },
                        monster_category: native_monster_category,
                    },
                    configure_move_control,
                    set_experience_reward,
                },
                set_daylight_burning,
                set_base_experience_reward,
            },
            add_standing_fluid,
            set_pushed_by_fluids,
            set_fire_immune,
        },
        exclude_push_pair,
    }
}

unsafe extern "C" fn native_monster_category(raw: EntityRef) -> bool {
    // SAFETY: the entity is borrowed for the call.
    unsafe { entity(raw) }.is_some_and(|entity| {
        entity.get_entity().entity_type.category == &pumpkin_data::entity::MobCategory::MONSTER
    })
}

#[derive(Clone, Copy, Default)]
struct Lifecycle {
    configured: bool,
    ground_movement: bool,
    suppress: u8,
    tick: Option<abi::MobTickFn>,
    travel: Option<abi::MobTravelFn>,
    physics: Option<abi::MobTravelOverrideFn>,
    move_control: Option<abi::MobMoveControlFn>,
    experience_reward: Option<EmbeddedMobExperience>,
    daylight_burning: Option<bool>,
    standing_fluids: &'static [&'static str],
    standing_resolved: Option<&'static [&'static pumpkin_data::fluid::Fluid]>,
    pushed_by_fluids: Option<bool>,
    fire_immune: bool,
    witch_self_drink_disabled: bool,
    fall_damage_reduction: Option<u8>,
}

unsafe extern "C" fn configure_lifecycle(
    reg: Reg,
    kind: Str,
    suppress: u8,
    tick: Option<abi::MobTickFn>,
    travel: Option<abi::MobTravelFn>,
) -> i32 {
    // SAFETY: staging and kind belong to the registration call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if suppress & abi::carrier_behavior::SLIME != 0 && mob.carrier != &EntityType::SLIME {
        return code::INVALID_DEFINITION;
    }
    let lifecycle = mob.lifecycle.get_or_insert_with(Lifecycle::default);
    if lifecycle.configured {
        return code::DUPLICATE_ID;
    }
    lifecycle.configured = true;
    lifecycle.suppress = suppress;
    lifecycle.tick = tick;
    lifecycle.travel = travel;
    code::OK
}

unsafe extern "C" fn configure_physics(
    reg: Reg,
    kind: Str,
    callback: abi::MobTravelOverrideFn,
) -> i32 {
    // SAFETY: staging and kind belong to the registration call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let lifecycle = mob.lifecycle.get_or_insert_with(Lifecycle::default);
    if lifecycle.physics.is_some() {
        return code::DUPLICATE_ID;
    }
    lifecycle.physics = Some(callback);
    code::OK
}

unsafe extern "C" fn set_mob_pose(raw: EntityRef, pose: u8) -> bool {
    use pumpkin_data::entity::EntityPose;
    // SAFETY: the mob is borrowed by the caller.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    let pose = match pose {
        0 => EntityPose::Standing,
        1 => EntityPose::Crouching,
        2 => EntityPose::Swimming,
        3 => EntityPose::FallFlying,
        4 => EntityPose::Sitting,
        _ => return false,
    };
    base.get_entity().set_pose(pose);
    base.get_entity().pose.load() == pose
}

unsafe extern "C" fn set_mob_no_physics(raw: EntityRef, enabled: bool) -> bool {
    // SAFETY: the mob is borrowed by the caller.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    base.get_entity()
        .no_physics
        .store(enabled, Ordering::Relaxed);
    true
}

unsafe extern "C" fn move_mob_relative(raw: EntityRef, input: Vec3, speed: f64) -> bool {
    // SAFETY: the mob is borrowed by the caller.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    let [x, y, z] = input.0;
    if !(-64.0..=64.0).contains(&speed) || input.0.into_iter().any(|v| !(-64.0..=64.0).contains(&v))
    {
        return false;
    }
    base.get_entity()
        .update_velocity_from_input(Vector3::new(x, y, z), speed);
    true
}

unsafe extern "C" fn block_slipperiness(raw: WorldRef, pos: abi::Pos) -> f32 {
    // SAFETY: the world is borrowed by the caller.
    (unsafe { world(raw) })
        .and_then(|world| world.get_block_state_id_if_loaded(&crate::content::block_pos(pos)))
        .map_or(f32::NAN, |id| {
            pumpkin_data::Block::from_state_id(id).slipperiness
        })
}

unsafe extern "C" fn mob_travel_state(raw: EntityRef, out: *mut abi::MobTravelState) -> bool {
    // SAFETY: the entity and output are borrowed for this call.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    let Some(living) = base
        .get_living_entity()
        .filter(|_| registered_kind(base).is_some())
    else {
        return false;
    };
    *out = abi::MobTravelState {
        speed: living.get_speed(),
        jumping: living.jumping.load(Ordering::Relaxed),
    };
    true
}

unsafe extern "C" fn configure_move_control(
    reg: Reg,
    kind: Str,
    callback: abi::MobMoveControlFn,
) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let slot = &mut mob
        .lifecycle
        .get_or_insert_with(Lifecycle::default)
        .move_control;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

unsafe extern "C" fn set_experience_reward(reg: Reg, kind: Str, reward: u32) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    configure_experience(staging, kind, EmbeddedMobExperience::Fixed(reward))
}

unsafe extern "C" fn set_base_experience_reward(reg: Reg, kind: Str, reward: u32) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    configure_experience(staging, kind, EmbeddedMobExperience::Base(reward))
}

fn configure_experience(
    staging: &mut crate::Staging<'_>,
    kind: &str,
    reward: EmbeddedMobExperience,
) -> i32 {
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let slot = &mut mob
        .lifecycle
        .get_or_insert_with(Lifecycle::default)
        .experience_reward;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(reward);
    code::OK
}

unsafe extern "C" fn set_daylight_burning(reg: Reg, kind: Str, enabled: bool) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let slot = &mut mob
        .lifecycle
        .get_or_insert_with(Lifecycle::default)
        .daylight_burning;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(enabled);
    code::OK
}

unsafe extern "C" fn add_standing_fluid(reg: Reg, kind: Str, fluid: Str) -> i32 {
    // SAFETY: registration and identifiers are borrowed for the call.
    let (staging, kind, fluid) = unsafe { (native::staging(reg), kind.str(), fluid.str()) };
    if !crate::valid_resource_id(fluid) {
        return code::INVALID_DEFINITION;
    }
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let lifecycle = mob.lifecycle.get_or_insert_with(Lifecycle::default);
    if lifecycle.standing_fluids.contains(&fluid) {
        return code::DUPLICATE_ID;
    }
    // Registration runs once per kind, so the small leaked list lives as long as the kind.
    let mut fluids = lifecycle.standing_fluids.to_vec();
    fluids.push(Box::leak(fluid.into()));
    lifecycle.standing_fluids = Box::leak(fluids.into_boxed_slice());
    code::OK
}

unsafe extern "C" fn set_pushed_by_fluids(reg: Reg, kind: Str, pushed: bool) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let slot = &mut mob
        .lifecycle
        .get_or_insert_with(Lifecycle::default)
        .pushed_by_fluids;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(pushed);
    code::OK
}

unsafe extern "C" fn set_fire_immune(reg: Reg, kind: Str) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let lifecycle = mob.lifecycle.get_or_insert_with(Lifecycle::default);
    if lifecycle.fire_immune {
        return code::DUPLICATE_ID;
    }
    lifecycle.fire_immune = true;
    code::OK
}

unsafe extern "C" fn suppress_witch_self_drink(reg: Reg, kind: Str) -> i32 {
    // SAFETY: registration and identifier are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging
        .mobs
        .iter_mut()
        .find(|mob| mob.id == kind && mob.carrier == &EntityType::WITCH)
    else {
        return code::INVALID_DEFINITION;
    };
    let lifecycle = mob.lifecycle.get_or_insert_with(Lifecycle::default);
    if lifecycle.witch_self_drink_disabled {
        return code::DUPLICATE_ID;
    }
    lifecycle.witch_self_drink_disabled = true;
    code::OK
}

unsafe extern "C" fn set_fall_damage_reduction(reg: Reg, kind: Str, reduction: u8) -> i32 {
    if !(1..=64).contains(&reduction) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: staging and kind are borrowed for this registration call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let lifecycle = mob.lifecycle.get_or_insert_with(Lifecycle::default);
    if lifecycle.fall_damage_reduction.is_some() {
        return code::DUPLICATE_ID;
    }
    lifecycle.fall_damage_reduction = Some(reduction);
    code::OK
}

unsafe extern "C" fn exclude_push_pair(reg: Reg, first: Str, second: Str) -> i32 {
    // SAFETY: both identifiers and the staging area are borrowed for this registration.
    let (staging, first, second) = unsafe { (native::staging(reg), first.str(), second.str()) };
    let mobs = &mut staging.mobs;
    let find = |kind: &str| mobs.iter().position(|mob| mob.id == kind);
    let (Some(a), Some(b)) = (find(first), find(second)) else {
        return code::INVALID_DEFINITION;
    };
    let (first, second) = (mobs[a].id, mobs[b].id);
    if mobs[a].push_exclusions.contains(&second) {
        return code::DUPLICATE_ID;
    }
    mobs[a].push_exclusions.push(second);
    mobs[a].lifecycle.get_or_insert_default();
    if a != b {
        mobs[b].push_exclusions.push(first);
        mobs[b].lifecycle.get_or_insert_default();
    }
    code::OK
}

pub fn allows_push(
    entity: &pumpkin_core::entity::Entity,
    other: &pumpkin_core::entity::Entity,
) -> bool {
    let (Some(kind), Some(other)) = (selector_kind(entity), selector_kind(other)) else {
        return true;
    };
    types()
        .get(kind)
        .is_none_or(|mob| !mob.push_exclusions.contains(&other))
}

pub fn restore_lifecycle(base: &dyn EntityBase, kind: &str) {
    let Some(mob) = base.get_mob() else { return };
    let profile = profile_for_kind(kind);
    mob.get_mob_entity()
        .set_carrier_overrides(profile.map_or(0, |profile| profile.carrier_overrides));
    let types = types();
    let Some(registration) = types.get(kind) else {
        return;
    };
    if let Some(fish) = mob.as_fish() {
        let data = fish.fish_data();
        data.set_dry_flop_enabled(!registration.disable_carrier_flop);
        if let Some(air) = registration.fish_air {
            data.wet_air_supply
                .store(i32::from(air.submerged), Ordering::Relaxed);
        }
    }
    // Entity.fireImmune overrides only add immunity; the carrier type flag still applies.
    if registration
        .lifecycle
        .is_some_and(|lifecycle| lifecycle.fire_immune)
    {
        base.get_entity().fire_immune.store(true, Ordering::Relaxed);
    }
}

pub fn mob_profile(entity: &pumpkin_core::entity::Entity) -> Option<EmbeddedMobProfile> {
    if let Some((idx, meta)) = fast_meta(entity) {
        return FAST_PROFILES[idx]
            .get_or_init(|| profile_for_kind(meta.id))
            .as_ref()
            .map(|p| EmbeddedMobProfile {
                carrier_overrides: p.carrier_overrides,
                fall_damage_reduction: p.fall_damage_reduction,
                experience_reward: p.experience_reward,
                standing_fluids: p.standing_fluids,
                pushed_by_fluids: p.pushed_by_fluids,
            });
    }
    if entity.host_tag() == HOST_TAG_VANILLA {
        return None;
    }
    profile_for_kind(registered_native_kind(entity)?)
}

fn profile_for_kind(kind: &str) -> Option<EmbeddedMobProfile> {
    use pumpkin_core::entity::mob::carrier_behavior as native_flags;
    let (config, standing_fluids, filter_push) = {
        let types = types();
        let mob = types.get(kind)?;
        let filter_push = !mob.push_exclusions.is_empty();
        let config = mob.lifecycle?;
        if let Some(standing_fluids) = config.standing_resolved {
            (config, standing_fluids, filter_push)
        } else {
            drop(types);
            let mut types = types_mut();
            let config = types.get_mut(kind)?.lifecycle.as_mut()?;
            // Native fluids exist only once the runtime is installed, so resolve on first use.
            let standing_fluids = *config.standing_resolved.get_or_insert_with(|| {
                Box::leak(
                    config
                        .standing_fluids
                        .iter()
                        .filter_map(|id| pumpkin_data::fluid::Fluid::from_registry_key(id))
                        .collect::<Box<[_]>>(),
                )
            });
            (*config, standing_fluids, filter_push)
        }
    };
    let mut flags = 0;
    for (enabled, native) in [
        (filter_push, native_flags::PUSH_FILTER),
        (
            config.witch_self_drink_disabled,
            native_flags::WITCH_SELF_DRINK,
        ),
        (
            config.suppress & abi::carrier_behavior::EGG_LAYING != 0,
            native_flags::EGG_LAYING,
        ),
        (
            config.suppress & abi::carrier_behavior::FLUTTER != 0,
            native_flags::FLUTTER,
        ),
        (
            config.suppress & abi::carrier_behavior::CURL != 0,
            native_flags::CURL,
        ),
        (
            config.suppress & abi::carrier_behavior::HOPPING != 0,
            native_flags::HOPPING,
        ),
        (
            config.suppress & abi::carrier_behavior::ROOSTING != 0,
            native_flags::ROOSTING,
        ),
        (
            config.suppress & abi::carrier_behavior::SLIME != 0,
            native_flags::SLIME,
        ),
        (config.ground_movement, native_flags::GROUND_MOVEMENT),
        (
            config.suppress & abi::carrier_behavior::WATER_TRAVEL != 0,
            native_flags::WATER_TRAVEL,
        ),
        (
            config.suppress & abi::carrier_behavior::NON_CONTROLLING_MOB_RIDERS != 0,
            native_flags::NON_CONTROLLING_MOB_RIDERS,
        ),
        (config.tick.is_some(), native_flags::TICK),
        (config.travel.is_some(), native_flags::TRAVEL),
        (config.physics.is_some(), native_flags::REPLACE_TRAVEL),
        (config.move_control.is_some(), native_flags::MOVE_CONTROL),
        (
            config.daylight_burning == Some(true),
            native_flags::BURN_IN_DAYLIGHT,
        ),
        (
            config.daylight_burning == Some(false),
            native_flags::NO_DAYLIGHT_BURN,
        ),
    ] {
        if enabled {
            flags |= native;
        }
    }
    Some(EmbeddedMobProfile {
        carrier_overrides: flags,
        fall_damage_reduction: config.fall_damage_reduction.unwrap_or(0),
        experience_reward: config.experience_reward,
        standing_fluids,
        pushed_by_fluids: config.pushed_by_fluids != Some(false),
    })
}

pub fn lifecycle_move(base: &dyn EntityBase, target: Option<&NavigationTarget>) -> bool {
    let Some(callback) = lifecycle(base).and_then(|config| config.move_control) else {
        return false;
    };
    let world = base.get_entity().world.load_full();
    let target = target.map(|target| abi::MobMoveTarget {
        position: [target.position.x, target.position.y, target.position.z],
        speed: target.speed_modifier,
    });
    // SAFETY: the world, entity and optional target are borrowed for this call.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            ptr::from_ref(&base).cast(),
            target.as_ref().map_or(ptr::null(), ptr::from_ref),
        )
    }
}

fn lifecycle(base: &dyn EntityBase) -> Option<Lifecycle> {
    let entity = base.get_entity();
    if let Some((_, meta)) = fast_meta(entity) {
        return meta.lifecycle;
    }
    if entity.host_tag() == HOST_TAG_VANILLA {
        return None;
    }
    let kind = registered_kind(base)?;
    types().get(kind)?.lifecycle
}

pub fn lifecycle_tick(base: &dyn EntityBase) {
    let Some(callback) = lifecycle(base).and_then(|config| config.tick) else {
        return;
    };
    let world = base.get_entity().world.load_full();
    // SAFETY: world and entity remain alive for the synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            ptr::from_ref(&base).cast(),
        );
    };
}

pub fn lifecycle_travel(base: &dyn EntityBase, input: Vector3<f64>) -> Option<Vector3<f64>> {
    let callback = lifecycle(base)?.travel?;
    let world = base.get_entity().world.load_full();
    let mut input = Vec3([input.x, input.y, input.z]);
    // SAFETY: world, entity and the mutable input live for the synchronous callback.
    let handled = unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            ptr::from_ref(&base).cast(),
            &raw mut input,
        )
    };
    let [x, y, z] = input.0;
    (handled && input.0.into_iter().all(f64::is_finite)).then(|| Vector3::new(x, y, z))
}

pub fn lifecycle_travel_override(base: &dyn EntityBase, input: Vector3<f64>) -> bool {
    let Some(callback) = lifecycle(base).and_then(|config| config.physics) else {
        return false;
    };
    let world = base.get_entity().world.load_full();
    // SAFETY: the world and entity are live for the synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            ptr::from_ref(&base).cast(),
            Vec3([input.x, input.y, input.z]),
        )
    }
}

unsafe extern "C" fn native_age(raw: EntityRef, out: *mut i32) -> bool {
    // SAFETY: entity and output are borrowed for this call.
    let (Some(ageable), Some(out)) = (
        unsafe { entity(raw) }
            .and_then(EntityBase::get_mob)
            .and_then(|mob| mob.as_ageable()),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    *out = ageable.get_age();
    true
}

unsafe extern "C" fn native_no_ai(raw: EntityRef, out: *mut bool) -> bool {
    // SAFETY: entity and output are borrowed for the call.
    let (Some(mob), Some(out)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_mob),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    *out = mob.get_mob_entity().is_no_ai();
    true
}

unsafe extern "C" fn native_monster_class(raw: EntityRef, out: *mut bool) -> bool {
    // SAFETY: entity and output are borrowed for the call.
    let (Some(mob), Some(out)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_mob),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    *out = pumpkin_core::entity::ai::target_match::TargetMatch::Monster
        .matches(mob.get_entity().entity_type);
    true
}

unsafe extern "C" fn native_name(raw: EntityRef, out: Sink) -> bool {
    // SAFETY: entity is borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let name = death_name(base)
        .unwrap_or_else(|| base.get_name())
        .get_text();
    // SAFETY: the name and sink remain alive through this call.
    unsafe { (out.put)(out.ctx, 0, Str::new(name.as_bytes())) };
    true
}

unsafe extern "C" fn native_attribute_base(raw: EntityRef, attribute: Str, out: *mut f64) -> bool {
    // SAFETY: entity, identifier and output are borrowed for this call.
    let (Some(living), Some(attribute), Some(out)) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_living_entity),
        attribute_from_name(unsafe { attribute.str() }),
        unsafe { out.as_mut() },
    ) else {
        return false;
    };
    *out = living.get_attribute_base(attribute);
    true
}

unsafe extern "C" fn set_death_animation_ticks(raw: EntityRef, ticks: u8) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(living) = (unsafe { entity(raw) })
        .filter(|base| registered_kind(*base).is_some())
        .and_then(EntityBase::get_living_entity)
    else {
        return false;
    };
    // The death event runs after health reaches zero, before on_death marks dead.
    if ticks == 0 || living.health.load() > 0.0 {
        return false;
    }
    living.death_animation_ticks.store(ticks, Ordering::Relaxed);
    true
}

unsafe extern "C" fn set_health(raw: EntityRef, health: f32) -> bool {
    // SAFETY: the entity is borrowed for the call.
    let Some(living) = (unsafe { entity(raw) })
        .filter(|base| registered_kind(*base).is_some())
        .and_then(EntityBase::get_living_entity)
    else {
        return false;
    };
    if !health.is_finite()
        || health <= 0.0
        || health > living.get_max_health()
        || living.health.load() <= 0.0
    {
        return false;
    }
    living.set_health(health);
    true
}

unsafe extern "C" fn set_attribute_base(raw: EntityRef, attribute: Str, value: f64) -> bool {
    if !value.is_finite() {
        return false;
    }
    // SAFETY: the identifier and entity are borrowed for the call.
    let (Some(attribute), Some(living)) = (
        attribute_from_name(unsafe { attribute.str() }),
        unsafe { entity(raw) }
            .filter(|base| registered_kind(*base).is_some())
            .and_then(EntityBase::get_living_entity),
    ) else {
        return false;
    };
    living.set_attribute_base(attribute, value);
    // Native dimensions must follow the computed scale immediately (e.g. when
    // a mod hatches or matures a mob), including the eye position.
    if attribute == &Attributes::SCALE {
        let scale = living.get_attribute_value(&Attributes::SCALE) as f32;
        if living.entity.scale.load() != scale {
            living.entity.scale.store(scale);
            living.entity.refresh_dimensions();
        }
    }
    true
}

const NAMESPACE: &str = "moddedmc";
const TYPE_KEY: &str = "mob";

/// A mod mob's identity, rather than the type of its protocol carrier.
#[allow(deprecated)]
pub fn death_name(base: &dyn EntityBase) -> Option<TextComponent> {
    let kind = registered_kind(base)?;
    if let Some(name) = base.get_entity().custom_name.load().as_ref().clone() {
        return Some(name);
    }
    let (namespace, path) = kind.split_once(':')?;
    Some(TextComponent::translate(
        format!("entity.{namespace}.{path}"),
        [],
    ))
}
const STATE_KEY: &str = "state";

use pumpkin_data::advancement_data::{
    MobAdvancementMembership, register_mob_advancement_membership,
};

pub static VANILLA_MOB_ADVANCEMENTS: abi::VanillaMobAdvancementsV1 =
    abi::VanillaMobAdvancementsV1 {
        size: std::mem::size_of::<abi::VanillaMobAdvancementsV1>(),
        set_membership: set_advancement_membership,
    };

unsafe extern "C" fn set_advancement_membership(
    reg: Reg,
    kind: Str,
    monster_hunter: bool,
    two_by_two: bool,
) -> i32 {
    // SAFETY: both handles are borrowed for this mod's synchronous registration.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    if !(monster_hunter || two_by_two) || kind.starts_with("minecraft:") {
        return code::INVALID_DEFINITION;
    }
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.advancement_membership.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.advancement_membership = Some(MobAdvancementMembership {
        monster_hunter,
        two_by_two,
    });
    code::OK
}

pub struct Registration {
    id: &'static str,
    owner: &'static str,
    carrier: &'static EntityType,
    attributes: Vec<(&'static Attributes, f64)>,
    structure_init: Option<abi::StructureMobInitFn>,
    effect_veto: Option<abi::EffectCallback>,
    vanilla_melee: Option<abi::MeleeDamageFn>,
    include_foreign_melee: bool,
    spawns: Vec<NaturalSpawn>,
    spawned: Option<abi::MobSpawnedFn>,
    spawn_context: Option<abi::VanillaSpawnFn>,
    bred: Option<abi::MobBredFn>,
    geometry: Option<Geometry>,
    egg_lay_table: Option<String>,
    killer_looting_bonus: Option<u32>,
    lifecycle: Option<Lifecycle>,
    push_exclusions: Vec<&'static str>,
    sounds: Option<Arc<MobSoundOverrides>>,
    fish_air: Option<FishAir>,
    disable_carrier_flop: bool,
    fast_idx: u32,
    advancement_membership: Option<MobAdvancementMembership>,
}

impl Registration {
    fn new(
        id: &'static str,
        carrier: &'static EntityType,
        attributes: Vec<(&'static Attributes, f64)>,
    ) -> Self {
        Self {
            id,
            owner: "",
            carrier,
            attributes,
            structure_init: None,
            effect_veto: None,
            vanilla_melee: None,
            include_foreign_melee: false,
            spawns: Vec::new(),
            spawned: None,
            spawn_context: None,
            bred: None,
            geometry: None,
            sounds: None,
            fish_air: None,
            disable_carrier_flop: false,
            lifecycle: None,
            push_exclusions: Vec::new(),
            egg_lay_table: None,
            killer_looting_bonus: None,
            fast_idx: u32::MAX,
            advancement_membership: None,
        }
    }
}

#[derive(Clone, Copy)]
struct FishAir {
    submerged: i16,
    released: i16,
}

pub static FISH_GROUND_FLOP: abi::FishGroundFlopV1 = abi::FishGroundFlopV1 {
    size: std::mem::size_of::<abi::FishGroundFlopV1>(),
    disable_carrier_flop,
};

unsafe extern "C" fn disable_carrier_flop(reg: Reg, kind: Str) -> i32 {
    // SAFETY: staging is the current registration's private set; kind is borrowed.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    if !staged_fish(&staging.mobs, kind) {
        return code::INVALID_DEFINITION;
    }
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if std::mem::replace(&mut mob.disable_carrier_flop, true) {
        return code::DUPLICATE_ID;
    }
    code::OK
}

pub unsafe extern "C" fn configure_fish_air(
    reg: Reg,
    kind: Str,
    submerged: i16,
    released: i16,
) -> i32 {
    // SAFETY: the host owns staging and the identifier is borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    if submerged <= 0 || released <= 0 || !staged_fish(&staging.mobs, kind) {
        return code::INVALID_DEFINITION;
    }
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.fish_air.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.fish_air = Some(FishAir {
        submerged,
        released,
    });
    code::OK
}

pub fn fish_release_air(kind: &str) -> Option<i32> {
    Some(i32::from(types().get(kind)?.fish_air?.released))
}

/// Set sound replacements on a mob already staged by this mod.
pub unsafe extern "C" fn mob_sounds(
    reg: Reg,
    kind: Str,
    ambient: Str,
    hurt: Str,
    death: Str,
    step: Str,
) -> i32 {
    let explicit = |key: Str| if key.len == 0 { Str::EMPTY } else { key };
    // SAFETY: the borrowed staging handle, profile and legacy keys are valid
    // for the duration of registration.
    unsafe {
        mob_sound_profile(
            reg,
            kind,
            &abi::MobSoundProfile {
                ambient: explicit(ambient),
                hurt: explicit(hurt),
                death: explicit(death),
                step: explicit(step),
                blocking_hurt: Str {
                    ptr: std::ptr::null(),
                    len: 0,
                },
                voice_volume: 1.0,
            },
        )
    }
}

pub unsafe extern "C" fn mob_sound_profile(
    reg: Reg,
    kind: Str,
    profile: *const abi::MobSoundProfile,
) -> i32 {
    // SAFETY: the caller borrows the profile for synchronous registration.
    let Some(profile) = (unsafe { profile.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    if !profile.voice_volume.is_finite() || profile.voice_volume < 0.0 {
        return code::INVALID_DEFINITION;
    }
    let decode = |value: Str| {
        if value.ptr.is_null() {
            return (value.len == 0).then_some(None);
        }
        // SAFETY: a present profile key is borrowed for registration.
        let key = unsafe { value.str() };
        valid_mob_sound(key).then(|| Some(SoundOverride::from_key(key)))
    };
    let [
        Some(ambient),
        Some(hurt),
        Some(death),
        Some(step),
        Some(blocking_hurt),
    ] = [
        decode(profile.ambient),
        decode(profile.hurt),
        decode(profile.death),
        if !profile.step.ptr.is_null()
            // SAFETY: the profile borrows its step sound key through registration.
            && unsafe { profile.step.str() } == abi::BLOCK_STEP_SOUND
        {
            Some(Some(SoundOverride::BlockStep))
        } else {
            decode(profile.step)
        },
        decode(profile.blocking_hurt),
    ]
    else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the staging handle and kind are borrowed for registration.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.sounds.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.sounds = Some(Arc::new(MobSoundOverrides {
        ambient,
        hurt,
        death,
        step,
        blocking_hurt,
        voice_volume: profile.voice_volume,
        alternate: None,
    }));
    code::OK
}

fn valid_mob_sound(key: &str) -> bool {
    key.is_empty()
        || key.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && namespace.chars().all(crate::ns_char)
                && !path.is_empty()
                && path.chars().all(|c| crate::ns_char(c) || c == '/')
        })
}

pub unsafe extern "C" fn alternate_mob_sounds(
    reg: Reg,
    kind: Str,
    name_contains: Str,
    always: bool,
    ambient_frequency: u32,
    ambient: Str,
    step: Str,
) -> i32 {
    // SAFETY: the staging handle and strings are borrowed for registration.
    let (staging, kind, name_contains, ambient, step) = unsafe {
        (
            native::staging(reg),
            kind.str(),
            name_contains.str(),
            ambient.str(),
            step.str(),
        )
    };
    if name_contains.len() > 256 || ![ambient, step].into_iter().all(valid_mob_sound) {
        return code::INVALID_DEFINITION;
    }
    let Some(profile) = staging
        .mobs
        .iter_mut()
        .find(|mob| mob.id == kind)
        .and_then(|mob| mob.sounds.as_mut())
        .and_then(Arc::get_mut)
    else {
        return code::INVALID_DEFINITION;
    };
    if profile.alternate.is_some() {
        return code::DUPLICATE_ID;
    }
    profile.alternate = Some(AlternateMobSounds {
        name_contains: name_contains.to_lowercase(),
        always,
        ambient_frequency,
        ambient: SoundOverride::from_key(ambient),
        step: SoundOverride::from_key(step),
    });
    code::OK
}

#[derive(Clone, Copy)]
struct JuvenileGeometry {
    scale: NativeBabyScale,
    token: u64,
}

static NEXT_JUVENILE_TOKEN: AtomicU64 = AtomicU64::new(1);

struct Geometry {
    dimensions: pumpkin_util::math::boundingbox::EntityDimensions,
    immovable: bool,
    pass_through: String,
    juvenile: Option<JuvenileGeometry>,
}

pub unsafe extern "C" fn mob_geometry(
    reg: Reg,
    kind: Str,
    width: f32,
    height: f32,
    eyes: f32,
    immovable: bool,
    pass_through: Str,
) -> i32 {
    // SAFETY: the staging handle and strings are borrowed for registration.
    let (staging, kind, pass_through) =
        unsafe { (native::staging(reg), kind.str(), pass_through.str()) };
    if !(0.01..=32.0).contains(&width)
        || !(0.01..=32.0).contains(&height)
        || !(0.0..=height).contains(&eyes)
        || (!pass_through.is_empty() && !crate::valid_resource_id(pass_through))
    {
        return code::INVALID_DEFINITION;
    }
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.geometry.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.geometry = Some(Geometry {
        dimensions: pumpkin_util::math::boundingbox::EntityDimensions::new(width, height, eyes),
        immovable,
        pass_through: pass_through.to_owned(),
        juvenile: None,
    });
    code::OK
}

pub unsafe extern "C" fn register_juvenile_geometry(
    reg: Reg,
    kind: Str,
    scale: f32,
    out: *mut u64,
) -> i32 {
    if out.is_null() {
        return code::INVALID_DEFINITION;
    }
    let Some(scale) = NativeBabyScale::new(scale) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: staging and the name are borrowed for this registration call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some((namespace, _)) = kind.split_once(':') else {
        return code::INVALID_DEFINITION;
    };
    if crate::module(staging.mod_idx).is_none_or(|owner| owner.id != namespace)
        || !crate::mob_ai::has_staged_carrier_breeding(staging, kind)
    {
        return code::INVALID_DEFINITION;
    }
    let Some(geometry) = staging
        .mobs
        .iter_mut()
        .find(|mob| mob.id == kind)
        .and_then(|mob| mob.geometry.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if geometry.juvenile.is_some() {
        return code::DUPLICATE_ID;
    }
    let Ok(token) =
        NEXT_JUVENILE_TOKEN.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
    else {
        return code::INVALID_DEFINITION;
    };
    geometry.juvenile = Some(JuvenileGeometry { scale, token });
    // SAFETY: the caller supplied a writable output for this call.
    unsafe { out.write(token) };
    code::OK
}

fn registered_juvenile_kind(
    registrations: &BTreeMap<&'static str, Registration>,
    token: u64,
) -> Option<&'static str> {
    if token == 0 {
        return None;
    }
    registrations.values().find_map(|mob| {
        mob.geometry
            .as_ref()
            .and_then(|geometry| geometry.juvenile)
            .filter(|juvenile| juvenile.token == token)
            .map(|_| mob.id)
    })
}

pub unsafe extern "C" fn spawn_registered_juvenile(
    raw: WorldRef,
    token: u64,
    position: Vec3,
) -> i32 {
    // SAFETY: the world handle is borrowed for the call.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return -1;
    };
    if token == 0
        || !position
            .0
            .into_iter()
            .all(|coordinate| coordinate.is_finite() && coordinate.abs() <= 30_000_000.0)
    {
        return -1;
    }
    // Resolve only a committed capability. Drop the registry lock before construction/publication.
    let Some(kind) = registered_juvenile_kind(&types(), token) else {
        return -1;
    };
    let [x, y, z] = position.0;
    let Some(child) = create(kind, &world, Vector3::new(x, y, z)) else {
        return -1;
    };
    let Some(mob) = child.get_mob().filter(|mob| mob.has_logical_breeding()) else {
        return -1;
    };
    mob.get_entity()
        .set_age(pumpkin_core::entity::ageable::BABY_START_AGE);
    mob.get_mob_entity().set_persistence_required();
    pumpkin_core::entity::mob::spawn::mark_spawn(child.as_ref(), EntitySpawnReason::Event);
    let id = child.get_entity().entity_id;
    if world.spawn_entity(child) { id } else { -1 }
}

pub unsafe extern "C" fn set_mob_dimensions(
    raw: EntityRef,
    width: f32,
    height: f32,
    eyes: f32,
) -> bool {
    use pumpkin_util::math::boundingbox::EntityDimensions;
    if !(0.01..=32.0).contains(&width)
        || !(0.01..=32.0).contains(&height)
        || !(0.0..=height).contains(&eyes)
    {
        return false;
    }
    // SAFETY: the entity is borrowed synchronously.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    base.get_entity()
        .set_native_dimensions(EntityDimensions::new(width, height, eyes));
    true
}

fn apply_geometry(entity: &pumpkin_core::entity::Entity, geometry: &Geometry) {
    entity
        .immovable
        .store(geometry.immovable, Ordering::Relaxed);
    entity.pass_through_block.store(
        pumpkin_data::Block::from_registry_key(&geometry.pass_through)
            .or_else(|| pumpkin_data::content::block(&geometry.pass_through))
            .map(|block| block.id.as_u16()),
    );
    entity.set_native_geometry(
        geometry.dimensions,
        geometry.juvenile.map(|juvenile| juvenile.scale),
    );
}

/// Restore only slots declared by this exact logical type. Never overwrite an
/// existing instance: vanilla hydration owns the saved base and modifiers.
fn prepare_attributes(living: &pumpkin_core::entity::living::LivingEntity, kind: &str) {
    let types = types();
    let Some(registration) = types.get(kind) else {
        return;
    };
    if registration.attributes.is_empty() || living.entity.entity_type != registration.carrier {
        return;
    }
    let mut attributes = living.attributes.write_ignore_poison();
    for (attribute, base) in &registration.attributes {
        attributes
            .entry(attribute.id)
            .or_insert_with(|| pumpkin_core::entity::attributes::AttributeInstance::new(*base));
    }
}

pub fn restore_geometry(entity: &pumpkin_core::entity::Entity, kind: &str) {
    if let Some(geometry) = types().get(kind).and_then(|mob| mob.geometry.as_ref()) {
        apply_geometry(entity, geometry);
    }
}

fn restore_loaded_juvenile_geometry(entity: &pumpkin_core::entity::Entity, kind: &str) {
    if let Some(mob) = types().get(kind)
        && entity.entity_type == mob.carrier
        && let Some(geometry) = mob.geometry.as_ref()
        && geometry.juvenile.is_some()
    {
        apply_geometry(entity, geometry);
    }
}

pub fn restore_sounds(entity: &pumpkin_core::entity::Entity, kind: &str) {
    if entity.mob_sounds().is_none()
        && let Some(sounds) = types().get(kind).and_then(|mob| mob.sounds.clone())
    {
        let _ = entity.set_mob_sounds(sounds);
    }
}

pub unsafe extern "C" fn mob_spawn_clear(raw: WorldRef, kind: Str, position: Vec3) -> bool {
    // SAFETY: world and kind are borrowed for this call.
    let (Some(world), kind) = (unsafe { world(raw) }.and_then(shared), unsafe {
        kind.str()
    }) else {
        return false;
    };
    let [x, y, z] = position.0;
    if ![x, y, z]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 30_000_000.0)
    {
        return false;
    }
    let Some(mob) = create(kind, &world, Vector3::new(x, y, z)) else {
        return false;
    };
    spawn_clear(&world, mob.as_ref())
}

pub unsafe extern "C" fn on_ground_spawn_position(raw: WorldRef, kind: Str, pos: abi::Pos) -> bool {
    // SAFETY: world and kind are borrowed for this call.
    let (Some(world), Some(entity_type)) = (unsafe { world(raw) }, vanilla(unsafe { kind.str() }))
    else {
        return false;
    };
    pumpkin_core::world::natural_spawner::is_on_ground_spawn_position_ok_loaded(
        world,
        &BlockPos::new(pos.x, pos.y, pos.z),
        entity_type,
    )
}

fn spawn_bounds_clear(
    world: &World,
    pos: Vector3<f64>,
    dimensions: pumpkin_util::math::boundingbox::EntityDimensions,
) -> bool {
    let bounds = pumpkin_util::math::boundingbox::BoundingBox::new_from_pos(
        pos.x,
        pos.y,
        pos.z,
        &dimensions,
    );
    let min = bounds.min_block_pos().chunk_position();
    let max = bounds.max_block_pos().chunk_position();
    for x in min.x..=max.x {
        for z in min.y..=max.y {
            if !world
                .level
                .is_chunk_loaded(&pumpkin_util::math::vector2::Vector2::new(x, z))
            {
                return false;
            }
        }
    }
    world.is_space_empty(bounds)
        && world.no_entity_collision(None, bounds)
        && world
            .worldborder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .collision_shape_contains(&bounds)
}

fn spawn_clear(world: &World, mob: &dyn EntityBase) -> bool {
    let bounds = mob.get_entity().bounding_box.load();
    let min = bounds.min_block_pos().chunk_position();
    let max = bounds.max_block_pos().chunk_position();
    for x in min.x..=max.x {
        for z in min.y..=max.y {
            if !world
                .level
                .is_chunk_loaded(&pumpkin_util::math::vector2::Vector2::new(x, z))
            {
                return false;
            }
        }
    }
    world.no_collision(mob, bounds)
        && world
            .worldborder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .collision_shape_contains(&bounds)
}

#[derive(PartialEq, Eq)]
struct PendingSpawnCategory {
    id: String,
    policy: abi::NamedSpawnCategoryPolicy,
}

type NamedPopulation = (&'static MobCategory, abi::NamedSpawnCategoryPolicy);
static NAMED_POPULATIONS: LazyLock<Mutex<BTreeMap<String, NamedPopulation>>> =
    LazyLock::new(Mutex::default);

fn publish_population(spec: PendingSpawnCategory) -> Option<&'static MobCategory> {
    let mut known = NAMED_POPULATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some((category, policy)) = known.get(&spec.id) {
        return (*policy == spec.policy).then_some(*category);
    }
    let id = FIRST_EMBEDDER_SPAWN_CATEGORY + known.len();
    if id >= MAX_SPAWN_CATEGORIES {
        return None;
    }
    // Startup definitions live for the process, like vanilla category constants.
    let category = &*Box::leak(Box::new(MobCategory {
        id,
        max: spec.policy.cap,
        is_friendly: spec.policy.friendly,
        is_persistent: spec.policy.persistent,
        despawn_distance: spec.policy.despawn_distance,
    }));
    known.insert(spec.id, (category, spec.policy));
    Some(category)
}

/// An entry added to a biome pool or to a structure's natural spawn overrides.
struct NaturalSpawn {
    scope: String,
    structure: bool,
    category: &'static MobCategory,
    pending_category: Option<PendingSpawnCategory>,
    pack_limits: Option<abi::NamedSpawnPackLimits>,
    weight: i32,
    min_count: i32,
    max_count: i32,
    location: SpawnLocation,
    carrier_rules: bool,
    default_ground_placement: bool,
    check: abi::SpawnCheckFn,
}

const FAST_META_CAP: usize = 4096;
const HOST_TAG_VANILLA: u32 = 1;
const HOST_TAG_MOB_BASE: u32 = 2;

#[derive(Clone, Copy)]
struct FastMobMeta {
    id: &'static str,
    carrier: &'static EntityType,
    lifecycle: Option<Lifecycle>,
    natural_spawn_category: Option<&'static MobCategory>,
}

static FAST_META_LEN: AtomicU32 = AtomicU32::new(0);
static FAST_META: [OnceLock<FastMobMeta>; FAST_META_CAP] =
    [const { OnceLock::new() }; FAST_META_CAP];
static FAST_PROFILES: [OnceLock<Option<EmbeddedMobProfile>>; FAST_META_CAP] =
    [const { OnceLock::new() }; FAST_META_CAP];

#[inline]
fn fast_meta(entity: &pumpkin_core::entity::Entity) -> Option<(usize, &'static FastMobMeta)> {
    if !HAS_TYPES.load(Ordering::Acquire) {
        return None;
    }
    let tag = entity.host_tag();
    if tag == HOST_TAG_VANILLA {
        return None;
    }
    if tag >= HOST_TAG_MOB_BASE {
        let idx = (tag - HOST_TAG_MOB_BASE) as usize;
        if let Some(meta) = FAST_META.get(idx).and_then(OnceLock::get) {
            return Some((idx, meta));
        }
    }
    let custom = entity.get_custom_data(NAMESPACE, TYPE_KEY);
    let Some(NbtTag::String(name)) = custom else {
        if custom.is_none() {
            entity.set_host_tag(HOST_TAG_VANILLA);
        }
        return None;
    };
    let idx = types().get(&*name).map(|entry| entry.fast_idx)?;
    let idx_usize = idx as usize;
    if idx_usize < FAST_META_CAP {
        entity.set_host_tag(HOST_TAG_MOB_BASE + idx);
        return FAST_META[idx_usize].get().map(|meta| (idx_usize, meta));
    }
    None
}

/// Registered mob types by id. Ids are leaked once at registration so `kind` can return them.
static HAS_TYPES: AtomicBool = AtomicBool::new(false);
static HAS_SPAWNS: AtomicBool = AtomicBool::new(false);
static TYPES: RwLock<BTreeMap<&'static str, Registration>> = RwLock::new(BTreeMap::new());

fn types() -> RwLockReadGuard<'static, BTreeMap<&'static str, Registration>> {
    TYPES.read().unwrap_or_else(PoisonError::into_inner)
}

fn types_mut() -> RwLockWriteGuard<'static, BTreeMap<&'static str, Registration>> {
    TYPES.write().unwrap_or_else(PoisonError::into_inner)
}

pub fn registered_kinds() -> Vec<&'static str> {
    types().keys().copied().collect()
}

/// Whether a staged mob uses a vanilla carrier with fish bucket behavior.
pub fn staged_fish(staged: &[Registration], kind: &str) -> bool {
    staged.iter().any(|mob| {
        mob.id == kind
            && [
                &EntityType::COD,
                &EntityType::SALMON,
                &EntityType::TROPICAL_FISH,
                &EntityType::PUFFERFISH,
            ]
            .contains(&mob.carrier)
    })
}

pub fn staged_mob(staged: &[Registration], kind: &str) -> bool {
    staged.iter().any(|mob| mob.id == kind)
}

pub fn stage_ground_movement(staged: &mut [Registration], kind: &str) -> i32 {
    let Some(mob) = staged.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    let config = mob.lifecycle.get_or_insert_with(Lifecycle::default);
    if config.ground_movement {
        return code::DUPLICATE_ID;
    }
    config.ground_movement = true;
    code::OK
}

pub fn uses_ground_movement(staged: &[Registration], kind: &str) -> bool {
    let ground = |mob: &Registration| mob.lifecycle.is_some_and(|config| config.ground_movement);
    staged.iter().find(|mob| mob.id == kind).is_some_and(ground)
        || types().get(kind).is_some_and(ground)
}

pub fn target_carrier(kind: &str) -> Option<(&'static str, &'static EntityType)> {
    let types = types();
    let entry = types.get(kind)?;
    Some((entry.id, entry.carrier))
}

pub fn egg_target(kind: &str) -> Option<pumpkin_core::item::items::spawn_egg::CustomEggTarget> {
    let (kind, carrier) = target_carrier(kind)?;
    Some(pumpkin_core::item::items::spawn_egg::CustomEggTarget { kind, carrier })
}

fn vanilla(name: &str) -> Option<&'static EntityType> {
    EntityType::from_name(name.strip_prefix("minecraft:").unwrap_or(name))
}

unsafe extern "C" fn add_mob(reg: Reg, def: *const abi::MobDefinition) -> i32 {
    // SAFETY: the host owns staging and the definition is borrowed by the registration call.
    let (staging, Some(def)) = (unsafe { (native::staging(reg), def.as_ref()) }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the strings and attribute array belong to the live definition.
    let (id, carrier, attributes) = unsafe {
        (
            def.id.str(),
            def.carrier.str(),
            if def.attribute_count == 0 || def.attributes.is_null() {
                &[][..]
            } else {
                std::slice::from_raw_parts(def.attributes, def.attribute_count)
            },
        )
    };
    // A living carrier other than a player: it has to hold attributes and run goals.
    let Some(carrier) =
        vanilla(carrier).filter(|t| !t.attributes.is_empty() && **t != EntityType::PLAYER)
    else {
        return code::INVALID_DEFINITION;
    };
    let Some(attributes) = attributes
        .iter()
        // SAFETY: the attribute ids belong to the live definition.
        .map(|a| Some((attribute_from_name(unsafe { a.id.str() })?, a.value)))
        .filter(|a| a.is_none_or(|(_, value)| value.is_finite()))
        .collect::<Option<Vec<_>>>()
    else {
        return code::INVALID_DEFINITION;
    };
    if !crate::valid_id(id) {
        return code::INVALID_DEFINITION;
    }
    if crate::native_entity::name_taken(staging, id) {
        return code::DUPLICATE_ID;
    }
    staging.mobs.push(Registration::new(
        String::leak(id.to_owned()),
        carrier,
        attributes,
    ));
    code::OK
}

/// Commit a mod's staged mob types after its registration succeeded.
pub fn register(owner: &'static str, mobs: Vec<Registration>) {
    if mobs.is_empty() {
        return;
    }
    let mut types = types_mut();
    // Leave the engine's stock hydration path alone unless a committed mod needs extra slots.
    // Publish the callback before its first named factory, while the registry is write-locked.
    if mobs.iter().any(|mob| !mob.attributes.is_empty()) {
        let _ = pumpkin_core::entity::named_entity::install_attribute_restore(prepare_attributes);
    }
    if mobs.iter().any(|mob| {
        mob.geometry
            .as_ref()
            .is_some_and(|geometry| geometry.juvenile.is_some())
    }) {
        let _ = pumpkin_core::entity::named_entity::install_loaded_geometry_restore(
            restore_loaded_juvenile_geometry,
        );
    }
    for mut mob in mobs {
        mob.owner = owner;
        mob.spawns.retain_mut(|spawn| {
            let Some(spec) = spawn.pending_category.take() else {
                return true;
            };
            let Some(category) = publish_population(spec) else {
                tracing::error!("moddedmc: inconsistent admitted population for {}", mob.id);
                return false;
            };
            spawn.category = category;
            true
        });
        if !pumpkin_core::entity::named_entity::register(mob.id, create_named_mob) {
            tracing::error!("moddedmc: duplicate named mob {}", mob.id);
        } else if let Some(membership) = mob.advancement_membership
            && !register_mob_advancement_membership(mob.id, membership)
        {
            tracing::error!(
                "moddedmc: rejected startup advancement membership for {}",
                mob.id
            );
        }
        if mob.spawn_context.is_some() {
            crate::equipment::register_spawn_type(mob.carrier);
        }
        tracing::info!(
            "moddedmc: registered mob {} (carrier minecraft:{})",
            mob.id,
            mob.carrier.resource_name
        );
        let natural_spawn_category = mob.spawns.split_first().and_then(|(first, rest)| {
            rest.iter()
                .all(|spawn| spawn.category == first.category)
                .then_some(first.category)
        });
        let idx = FAST_META_LEN.load(Ordering::Relaxed);
        if (idx as usize) < FAST_META_CAP {
            let _ = FAST_META[idx as usize].set(FastMobMeta {
                id: mob.id,
                carrier: mob.carrier,
                lifecycle: mob.lifecycle,
                natural_spawn_category,
            });
            FAST_META_LEN.store(idx + 1, Ordering::Release);
            mob.fast_idx = idx;
        }
        if mob.vanilla_melee.is_some() {
            vanilla_target_melee::subscriber_registered(mob.include_foreign_melee);
        }
        types.insert(mob.id, mob);
    }
    HAS_TYPES.store(!types.is_empty(), Ordering::Release);
    let has_spawns = types.values().any(|mob| !mob.spawns.is_empty());
    drop(types);
    if has_spawns {
        HAS_SPAWNS.store(true, Ordering::Release);
    }
    *POOLS_BUILD.lock().unwrap_or_else(PoisonError::into_inner) = None;
    POOLS_SNAPSHOT.store(Arc::new(SpawnPoolSnapshot::default()));
}

unsafe extern "C" fn spawn(raw: WorldRef, kind: Str, position: Vec3) -> i32 {
    // SAFETY: the world and the kind are borrowed for this call.
    let (Some(world), kind) = (unsafe { world(raw) }.and_then(shared), unsafe {
        kind.str()
    }) else {
        return -1;
    };
    let abi::Vec3([x, y, z]) = position;
    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
        return -1;
    }
    let Some(mob) = create(kind, &world, Vector3::new(x, y, z)) else {
        return -1;
    };
    if registered_kind(mob.as_ref()).is_some() {
        pumpkin_core::entity::mob::spawn::mark_spawn(mob.as_ref(), EntitySpawnReason::Event);
    }
    let id = mob.get_entity().entity_id;
    if world.spawn_entity(mob) { id } else { -1 }
}

/// `biome` is where the mob spawns, for `ChunkGeneration`.
fn fresh_spawn_reason(
    code: u32,
    biome: &'static pumpkin_data::chunk::Biome,
) -> Option<EntitySpawnReason> {
    use EntitySpawnReason::{
        Breeding, Bucket, ChunkGeneration, Command, Conversion, Dispenser, Event, Jockey,
        MobSummoned, Natural, Patrol, Reinforcement, SpawnItemUse, Spawner, Structure,
        TrialSpawner, Triggered,
    };
    [
        Natural,
        ChunkGeneration(biome),
        Spawner,
        Structure,
        Breeding,
        MobSummoned,
        Jockey,
        Event,
        Conversion,
        Reinforcement,
        Triggered,
        Bucket,
        SpawnItemUse,
        Command,
        Dispenser,
        Patrol,
        TrialSpawner,
    ]
    .into_iter()
    .find(|reason| crate::equipment::spawn_reason(*reason) == code)
}

unsafe extern "C" fn spawn_with_reason(
    raw: WorldRef,
    kind: Str,
    position: Vec3,
    reason: u32,
) -> i32 {
    use pumpkin_core::entity::mob::spawn::{finalize_spawn, mark_spawn};
    // SAFETY: the world handle and kind are borrowed for this call.
    let (Some(world), kind) = (unsafe { world(raw) }.and_then(shared), unsafe {
        kind.str()
    }) else {
        return -1;
    };
    if !position
        .0
        .into_iter()
        .all(|coordinate| coordinate.is_finite() && coordinate.abs() <= 30_000_000.0)
    {
        return -1;
    }
    let [x, y, z] = position.0;
    let biome = world.get_biome(&BlockPos::floored(x, y, z));
    let Some(reason) = fresh_spawn_reason(reason, biome) else {
        return -1;
    };
    let Some(mob) = create(kind, &world, Vector3::new(x, y, z)) else {
        return -1;
    };
    if registered_kind(mob.as_ref()).is_some() {
        let Some(native) = mob.get_mob() else {
            return -1;
        };
        native.get_mob_entity().finalize_spawn_base();
        mark_spawn(mob.as_ref(), reason);
    } else {
        finalize_spawn(&mob, &world, reason, None);
    }
    let id = mob.get_entity().entity_id;
    if world.spawn_entity(mob) { id } else { -1 }
}

pub unsafe extern "C" fn spawn_registered_slime_child(
    source: EntityRef,
    position: Vec3,
    context: *mut std::ffi::c_void,
    initialize: abi::SlimeChildInit,
) -> i32 {
    // SAFETY: the source is borrowed while its registered death callback is active.
    let Some(parent) = (unsafe { entity(source) }) else {
        return -1;
    };
    let (Some(kind), Some(parent_mob), Some(parent_living)) = (
        registered_kind(parent),
        parent.get_mob(),
        parent.get_living_entity(),
    ) else {
        return -1;
    };
    if parent_living.health.load() > 0.
        || !position
            .0
            .into_iter()
            .all(|x| x.is_finite() && x.abs() <= 30_000_000.)
    {
        return -1;
    }
    let [x, y, z] = position.0;
    let world = parent.get_entity().world.load_full();
    let Some(child) = create(kind, &world, Vector3::new(x, y, z)) else {
        return -1;
    };
    let Some(child_mob) = child
        .get_mob()
        .map(pumpkin_core::entity::mob::Mob::get_mob_entity)
    else {
        return -1;
    };
    child_mob.finalize_spawn_base();
    pumpkin_core::entity::mob::spawn::mark_spawn(child.as_ref(), EntitySpawnReason::MobSummoned);
    if parent_mob
        .get_mob_entity()
        .persistence_required
        .load(Ordering::Relaxed)
    {
        child_mob.set_persistence_required();
    }
    child_mob.set_no_ai(parent_mob.get_mob_entity().is_no_ai());
    let (parent, body) = (parent.get_entity(), child.get_entity());
    if let Some(name) = &**parent.custom_name.load() {
        body.set_custom_name(name.clone());
    }
    body.set_invulnerable(parent.invulnerable.load(Ordering::Relaxed));
    let child_ref: &dyn EntityBase = child.as_ref();
    // SAFETY: no child is published yet. The entity handle and caller context
    // are live for this synchronous initializer and are not retained.
    if !unsafe { initialize(context, ptr::from_ref(&child_ref).cast()) } {
        return -1;
    }
    let id = body.entity_id;
    if world.spawn_entity(child) { id } else { -1 }
}

unsafe extern "C" fn spawn_conversion(raw: WorldRef, kind: Str, position: Vec3) -> i32 {
    // SAFETY: the world and identifier are borrowed for this call.
    let (Some(world), kind) = (unsafe { world(raw) }.and_then(shared), unsafe {
        kind.str()
    }) else {
        return -1;
    };
    spawn_converted_mob(&world, kind, position, None)
}

pub static NAMED_MOB_CONVERSIONS: abi::NamedMobConversionsV1 = abi::NamedMobConversionsV1 {
    size: size_of::<abi::NamedMobConversionsV1>(),
    spawn_with_source_name,
};

unsafe extern "C" fn spawn_with_source_name(raw: WorldRef, kind: Str, source: EntityRef) -> i32 {
    // SAFETY: the world, source and kind are borrowed only during this mob callback.
    let (Some(world), Some(source), kind) = (
        unsafe { world(raw) }.and_then(shared),
        unsafe { entity(source) },
        unsafe { kind.str() },
    ) else {
        return -1;
    };
    let Some(mob) = source.get_mob() else {
        return -1;
    };
    // Entity::is_alive only means "not removed". A dying mob can remain indexed
    // for several ticks; do not turn it into a fresh replacement in that window.
    if source.get_player().is_some() || !mob.get_mob_entity().living_entity.is_alive() {
        return -1;
    }
    let original = source.get_entity();
    if !Arc::ptr_eq(&world, &original.world.load()) {
        return -1;
    }
    let Some(live) = world.get_entity_by_id(original.entity_id) else {
        return -1;
    };
    if !ptr::eq(live.get_entity(), original) {
        return -1;
    }
    let name = original
        .custom_name
        .load()
        .as_ref()
        .clone()
        .map(|name| (name, original.custom_name_visible.load(Ordering::Relaxed)));
    let pos = original.pos.load();
    spawn_converted_mob(&world, kind, Vec3([pos.x, pos.y, pos.z]), name)
}

fn spawn_converted_mob(
    world: &Arc<World>,
    kind: &str,
    position: Vec3,
    name: Option<(TextComponent, bool)>,
) -> i32 {
    let abi::Vec3([x, y, z]) = position;
    if ![x, y, z].into_iter().all(f64::is_finite) || !types().contains_key(kind) {
        return -1;
    }
    let Some(mob) = create(kind, world, Vector3::new(x, y, z)) else {
        return -1;
    };
    let Some(native) = mob.get_mob() else {
        return -1;
    };
    // A logical mob must not inherit unrelated species-specific carrier initialization
    // such as spider jockeys or status effects.
    native.get_mob_entity().finalize_spawn_base();
    pumpkin_core::entity::mob::spawn::mark_spawn(mob.as_ref(), EntitySpawnReason::Conversion);
    if let Some((name, visible)) = name {
        let actor = mob.get_entity();
        actor.set_custom_name(name);
        actor.set_custom_name_visible(visible);
    }
    let id = mob.get_entity().entity_id;
    if world.spawn_entity(mob) { id } else { -1 }
}

/// Initialize a mod mob before it is spawned in the world.
pub fn create(
    kind: &str,
    world: &Arc<World>,
    position: Vector3<f64>,
) -> Option<Arc<dyn EntityBase>> {
    create_with_uuid(kind, world, position, Uuid::new_v4())
}

fn create_named_mob(
    kind: &str,
    world: &Arc<World>,
    position: Vector3<f64>,
    nbt: Option<&NbtCompound>,
) -> Option<Arc<dyn EntityBase>> {
    if let Some(tag) = nbt {
        // The named summon path inserts one entity. Never silently drop riders.
        if tag.get("Passengers").is_some() {
            return None;
        }
        // Match Entity::persisted_custom_data before reading NBT can join a team.
        if let Some(namespace) = ["data", "PumpkinCustomData", "BukkitValues"]
            .into_iter()
            .find_map(|key| tag.get_compound(key))
            .and_then(|data| data.get(NAMESPACE))
            && let Some(id) = namespace.extract_compound()?.get(TYPE_KEY)
            && id.extract_string() != Some(kind)
        {
            return None;
        }
    }
    let uuid = nbt
        .and_then(|tag| tag.get_uuid("UUID"))
        .unwrap_or_else(Uuid::new_v4);
    let mob = create_with_uuid(kind, world, position, uuid)?;
    if let Some(tag) = nbt {
        mob.read_nbt_non_mut(tag);
        let base = mob.get_entity();
        // NBT replaces the custom data compound and can move the entity.
        base.set_custom_data(NAMESPACE, TYPE_KEY, NbtTag::String(kind.into()));
        base.set_pos(position);
    } else {
        mob.get_mob()?.get_mob_entity().finalize_spawn_base();
    }
    pumpkin_core::entity::mob::spawn::mark_spawn(mob.as_ref(), EntitySpawnReason::Command);
    Some(mob)
}

pub fn create_with_uuid(
    kind: &str,
    world: &Arc<World>,
    position: Vector3<f64>,
    uuid: Uuid,
) -> Option<Arc<dyn EntityBase>> {
    let types = types();
    let registered = types.get(kind);
    let carrier = registered
        .map(|mob| mob.carrier)
        .or_else(|| vanilla(kind))?;
    let mob = from_type(carrier, position, world, uuid);
    mob.get_mob()?;
    if let Some(registered) = registered {
        let entity = mob.get_entity();
        entity.set_custom_data(NAMESPACE, TYPE_KEY, NbtTag::String(registered.id.into()));
        if let Some(geometry) = &registered.geometry {
            apply_geometry(entity, geometry);
        }
        if let Some(sounds) = &registered.sounds {
            let _ = entity.set_mob_sounds(Arc::clone(sounds));
        }
        if let Some(living) = mob.get_living_entity() {
            for (attribute, value) in &registered.attributes {
                living.set_attribute_base(attribute, *value);
            }
            if let Some((_, health)) = registered
                .attributes
                .iter()
                .find(|(a, _)| **a == Attributes::MAX_HEALTH)
            {
                living.set_health(*health as f32);
            }
        }
    }
    let logical = registered.is_some();
    drop(types);
    if logical && crate::mob_ai::has_carrier_breeding(kind) {
        mob.get_mob()?.enable_logical_breeding();
    }
    Some(mob)
}

fn spawn_category(name: &str) -> Option<&'static MobCategory> {
    Some(match name {
        "monster" => &MobCategory::MONSTER,
        "creature" => &MobCategory::CREATURE,
        "ambient" => &MobCategory::AMBIENT,
        "axolotls" => &MobCategory::AXOLOTLS,
        "underground_water_creature" => &MobCategory::UNDERGROUND_WATER_CREATURE,
        "water_creature" => &MobCategory::WATER_CREATURE,
        "water_ambient" => &MobCategory::WATER_AMBIENT,
        _ => return None,
    })
}

unsafe extern "C" fn add_spawn(
    reg: Reg,
    def: *const abi::SpawnDefinition,
    check: abi::SpawnCheckFn,
) -> i32 {
    // SAFETY: the ABI callback borrows the mod's registration and spawn definition.
    unsafe { stage_spawn(reg, def, check, false, None) }
}

unsafe extern "C" fn add_structure_spawn(
    reg: Reg,
    def: *const abi::SpawnDefinition,
    check: abi::SpawnCheckFn,
) -> i32 {
    // SAFETY: the ABI callback borrows the mod's registration and spawn definition.
    unsafe { stage_spawn(reg, def, check, true, None) }
}

pub static NAMED_NATURAL_SPAWNS: abi::NamedNaturalSpawnsV1 = abi::NamedNaturalSpawnsV1 {
    size: size_of::<abi::NamedNaturalSpawnsV1>(),
    add: add_named_spawn,
};

unsafe extern "C" fn add_named_spawn(
    reg: Reg,
    def: *const abi::SpawnDefinition,
    policy: abi::NamedSpawnCategoryPolicy,
    pack_limits: abi::NamedSpawnPackLimits,
    check: abi::SpawnCheckFn,
) -> i32 {
    // SAFETY: this call borrows the registration and spawn definition.
    unsafe { stage_spawn(reg, def, check, false, Some((policy, pack_limits))) }
}

fn pending_population(
    staging: &crate::Staging<'_>,
    kind: &str,
    id: &str,
    policy: abi::NamedSpawnCategoryPolicy,
) -> Option<PendingSpawnCategory> {
    let namespace = id.split_once(':')?.0;
    if id.len() > 256
        || !crate::valid_id(id)
        || kind.split_once(':')?.0 != namespace
        || crate::module(staging.mod_idx).is_none_or(|owner| owner.id != namespace)
        || !(1..=10_000).contains(&policy.cap)
        || !(1..=1024).contains(&policy.despawn_distance)
    {
        return None;
    }
    let known = NAMED_POPULATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if known
        .get(id)
        .is_some_and(|(_, existing)| *existing != policy)
    {
        return None;
    }
    let mut staged = BTreeSet::new();
    for pending in staging
        .mobs
        .iter()
        .flat_map(|mob| &mob.spawns)
        .filter_map(|spawn| spawn.pending_category.as_ref())
    {
        if pending.id == id && pending.policy != policy {
            return None;
        }
        if !known.contains_key(&pending.id) {
            staged.insert(pending.id.as_str());
        }
    }
    if !known.contains_key(id) {
        staged.insert(id);
    }
    (FIRST_EMBEDDER_SPAWN_CATEGORY + known.len() + staged.len() <= MAX_SPAWN_CATEGORIES).then(
        || PendingSpawnCategory {
            id: id.to_owned(),
            policy,
        },
    )
}

unsafe fn stage_spawn(
    reg: Reg,
    def: *const abi::SpawnDefinition,
    check: abi::SpawnCheckFn,
    structure: bool,
    named: Option<(abi::NamedSpawnCategoryPolicy, abi::NamedSpawnPackLimits)>,
) -> i32 {
    // SAFETY: the host owns staging and the definition is borrowed by the registration call.
    let (staging, Some(def)) = (unsafe { (native::staging(reg), def.as_ref()) }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: the strings belong to the live definition.
    let (kind, scope, category) = unsafe { (def.kind.str(), def.biomes.str(), def.category.str()) };
    let (category, pending_category, pack_limits) = if let Some((policy, pack_limits)) = named {
        if !(1..=64).contains(&pack_limits.max_cluster_size) {
            return code::INVALID_DEFINITION;
        }
        let Some(pending) = pending_population(staging, kind, category, policy) else {
            return code::INVALID_DEFINITION;
        };
        (&MobCategory::MISC, Some(pending), Some(pack_limits))
    } else {
        let Some(category) = spawn_category(category) else {
            return code::INVALID_DEFINITION;
        };
        (category, None, None)
    };
    let location = match def.location {
        abi::spawn_location::UNRESTRICTED => SpawnLocation::Unrestricted,
        abi::spawn_location::ON_GROUND | abi::spawn_location::ON_GROUND_DEFAULT_MOB => {
            SpawnLocation::OnGround
        }
        abi::spawn_location::IN_WATER => SpawnLocation::InWater,
        abi::spawn_location::IN_LAVA => SpawnLocation::InLava,
        _ => return code::INVALID_DEFINITION,
    };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if def.weight < 0
        || def.min_count < 1
        || def.max_count < def.min_count
        || !valid_biomes(scope)
        || mob.spawns.iter().any(|prior| {
            prior.pending_category != pending_category || prior.pack_limits != pack_limits
        })
    {
        return code::INVALID_DEFINITION;
    }
    mob.spawns.push(NaturalSpawn {
        scope: scope.to_owned(),
        structure,
        category,
        pending_category,
        pack_limits,
        weight: def.weight,
        min_count: def.min_count,
        max_count: def.max_count,
        location,
        carrier_rules: def.carrier_rules,
        default_ground_placement: def.location == abi::spawn_location::ON_GROUND_DEFAULT_MOB,
        check,
    });
    code::OK
}

#[derive(Default)]
struct StructureSpawnFilter {
    keys: Vec<String>,
    has_tags_or_exclusions: bool,
}

static STRUCTURE_SPAWN_FILTER: OnceLock<StructureSpawnFilter> = OnceLock::new();

fn caches_spawn_structure(key: StructureKeys) -> bool {
    let Some(filter) = STRUCTURE_SPAWN_FILTER.get() else {
        return false;
    };
    filter.has_tags_or_exclusions
        || filter
            .keys
            .iter()
            .any(|name| StructureKeys::from_name(name) == Some(key))
}

pub fn install_natural_spawns() -> bool {
    let mut filter = StructureSpawnFilter::default();
    for spawn in types().values().flat_map(|mob| &mob.spawns) {
        if spawn.structure {
            filter.has_tags_or_exclusions |= spawn.scope.contains(['#', '!']);
            filter.keys.extend(
                spawn
                    .scope
                    .split(['|', '&'])
                    .map(|name| name.trim().to_owned()),
            );
        }
    }
    if !filter.keys.is_empty()
        && (STRUCTURE_SPAWN_FILTER.set(filter).is_err()
            || !pumpkin_world::chunk::install_spawn_structure_filter(caches_spawn_structure)
            || !install_embedder_structure_spawns(structure_spawn_entries))
    {
        return false;
    }
    let mut named: Vec<_> = NAMED_POPULATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .map(|(category, _)| *category)
        .collect();
    named.sort_unstable_by_key(|category| category.id);
    if !named.is_empty() && !install_embedder_spawn_categories(named.into_boxed_slice()) {
        return false;
    }
    install_embedder_spawns(EmbedderSpawns {
        entries: spawn_entries,
        category: natural_spawn_category,
        check: spawn_check,
        create: |world, spawn, position| create(spawn.id, world, position),
        spawned: successful_spawn,
    })
}

/// A registered mob counts toward its own spawn category, not its carrier's, when all its
/// natural spawn entries agree on one.
fn natural_spawn_category(mob: &dyn EntityBase) -> Option<&'static MobCategory> {
    let entity = mob.get_entity();
    if let Some((_, meta)) = fast_meta(entity) {
        return meta.natural_spawn_category;
    }
    if entity.host_tag() == HOST_TAG_VANILLA {
        return None;
    }
    let NbtTag::String(kind) = entity.get_custom_data(NAMESPACE, TYPE_KEY)? else {
        return None;
    };
    let types = types();
    let (first, rest) = types.get(&*kind)?.spawns.split_first()?;
    rest.iter()
        .all(|spawn| spawn.category == first.category)
        .then_some(first.category)
}

pub fn install_breeding() -> bool {
    install_embedder_breeding(EmbedderBreeding {
        enabled: |base| registered_kind(base).is_some_and(crate::mob_ai::has_carrier_breeding),
        kind: |base| match base.get_entity().get_custom_data(NAMESPACE, TYPE_KEY) {
            Some(NbtTag::String(kind)) => Some(kind.into()),
            _ => None,
        },
        create: |world, kind, position| {
            types().contains_key(kind).then_some(())?;
            create(kind, world, position)
        },
        initialize: |world, parent, mate, baby| {
            let Some(kind) = registered_kind(baby) else {
                return;
            };
            let callback = types().get(kind).and_then(|entry| entry.bred);
            if let Some(callback) = callback {
                // SAFETY: all four references are borrowed for the synchronous callback.
                unsafe {
                    callback(
                        ptr::from_ref::<World>(world).cast(),
                        ptr::from_ref(&parent).cast(),
                        ptr::from_ref(&mate).cast(),
                        ptr::from_ref(&baby).cast(),
                    );
                }
            }
        },
    })
}

pub fn spawn_context_callback(kind: &str) -> Option<abi::VanillaSpawnFn> {
    types().get(kind)?.spawn_context
}

unsafe extern "C" fn on_spawn_context(reg: Reg, kind: Str, callback: abi::VanillaSpawnFn) -> i32 {
    // SAFETY: staging and the identifier are borrowed for registration.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging
        .mobs
        .iter_mut()
        .find(|mob| mob.id == kind && mob.carrier.mob)
    else {
        return code::INVALID_DEFINITION;
    };
    if mob.spawn_context.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.spawn_context = Some(callback);
    code::OK
}

unsafe extern "C" fn on_bred(reg: Reg, kind: Str, callback: abi::MobBredFn) -> i32 {
    // SAFETY: staging and the identifier are borrowed for registration.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.bred.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.bred = Some(callback);
    code::OK
}

unsafe extern "C" fn on_spawned(reg: Reg, kind: Str, callback: abi::MobSpawnedFn) -> i32 {
    // SAFETY: staging and the identifier are borrowed for registration.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.spawned.is_some() {
        return code::INVALID_DEFINITION;
    }
    mob.spawned = Some(callback);
    code::OK
}

fn successful_spawn(
    world: &Arc<World>,
    spawn: &EmbedderSpawn,
    mob: &dyn EntityBase,
    reason: EntitySpawnReason,
    group: u64,
    claimed: bool,
) -> bool {
    let callback = types().get(spawn.id).and_then(|entry| entry.spawned);
    let Some(callback) = callback else {
        return false;
    };
    let reason = match reason {
        EntitySpawnReason::Natural => abi::natural_spawn_reason::NATURAL,
        EntitySpawnReason::ChunkGeneration(_) => abi::natural_spawn_reason::CHUNK_GENERATION,
        _ => return false,
    };
    // SAFETY: the world and entity reference live throughout the synchronous callback.
    unsafe {
        callback(
            ptr::from_ref::<World>(world).cast(),
            ptr::from_ref(&mob).cast(),
            reason,
            group,
            claimed,
        )
    }
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SpawnOverride {
    weight: Option<i32>,
    min_count: Option<i32>,
    max_count: Option<i32>,
    biomes: Option<String>,
}

impl SpawnOverride {
    fn apply<'a>(&'a self, spawn: &'a NaturalSpawn) -> Option<(&'a str, i32, i32, i32)> {
        let biomes = if spawn.structure {
            spawn.scope.as_str()
        } else {
            self.biomes.as_deref().unwrap_or(&spawn.scope)
        };
        let weight = self.weight.unwrap_or(spawn.weight);
        let min = self.min_count.unwrap_or(spawn.min_count);
        let max = self.max_count.unwrap_or(spawn.max_count);
        (weight >= 0 && min >= 1 && max >= min && max <= 1024 && valid_biomes(biomes))
            .then_some((biomes, weight, min, max))
    }
}

type SpawnOverrides = BTreeMap<String, SpawnOverride>;

fn read_overrides(owner: &str) -> SpawnOverrides {
    let path = std::path::Path::new("config")
        .join(owner)
        .join("spawns.json");
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            tracing::warn!("moddedmc: invalid {}: {error}", path.display());
            BTreeMap::new()
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(error) => {
            tracing::warn!("moddedmc: cannot read {}: {error}", path.display());
            BTreeMap::new()
        }
    }
}

const SPAWN_POOL_BIOME_SLOTS: usize = 256;
const SPAWN_POOL_CATEGORY_SLOTS: usize = 8;

type BiomeSpawnTable =
    [[Option<Arc<[EmbedderSpawn]>>; SPAWN_POOL_CATEGORY_SLOTS]; SPAWN_POOL_BIOME_SLOTS];

struct SpawnPoolSnapshot {
    generation: Option<u64>,
    biomes: Box<BiomeSpawnTable>,
    overflow: rustc_hash::FxHashMap<(SpawnPoolKey, usize), Arc<[EmbedderSpawn]>>,
}

impl Default for SpawnPoolSnapshot {
    fn default() -> Self {
        Self {
            generation: None,
            biomes: Box::new(std::array::from_fn(|_| std::array::from_fn(|_| None))),
            overflow: rustc_hash::FxHashMap::default(),
        }
    }
}

impl Clone for SpawnPoolSnapshot {
    fn clone(&self) -> Self {
        Self {
            generation: self.generation,
            biomes: self.biomes.clone(),
            overflow: self.overflow.clone(),
        }
    }
}

impl SpawnPoolSnapshot {
    fn get(&self, key: (SpawnPoolKey, usize)) -> Option<&Arc<[EmbedderSpawn]>> {
        match key {
            (SpawnPoolKey::Biome(biome_id), cat_id) if cat_id < SPAWN_POOL_CATEGORY_SLOTS => {
                self.biomes[usize::from(biome_id)][cat_id].as_ref()
            }
            _ => self.overflow.get(&key),
        }
    }

    fn insert(&mut self, key: (SpawnPoolKey, usize), value: Arc<[EmbedderSpawn]>) {
        match key {
            (SpawnPoolKey::Biome(biome_id), cat_id) if cat_id < SPAWN_POOL_CATEGORY_SLOTS => {
                self.biomes[usize::from(biome_id)][cat_id] = Some(value);
            }
            _ => {
                self.overflow.insert(key, value);
            }
        }
    }
}

#[derive(Default)]
struct SpawnPools {
    generation: Option<u64>,
    overrides: BTreeMap<&'static str, SpawnOverrides>,
    snapshot: SpawnPoolSnapshot,
}

/// Lock-free read snapshot for natural spawner lookups; reloads swap in a fresh generation.
static POOLS_SNAPSHOT: LazyLock<arc_swap::ArcSwap<SpawnPoolSnapshot>> =
    LazyLock::new(|| arc_swap::ArcSwap::from_pointee(SpawnPoolSnapshot::default()));
static POOLS_BUILD: Mutex<Option<SpawnPools>> = Mutex::new(None);
static EMPTY_SPAWNS: LazyLock<Arc<[EmbedderSpawn]>> = LazyLock::new(|| Arc::from([]));

fn spawn_generation() -> u64 {
    native::SERVER
        .get()
        .map_or(0, |server| server.datapack_manager.generation())
}

const fn location_ref(location: &SpawnLocation) -> &'static SpawnLocation {
    match location {
        SpawnLocation::Unrestricted => &SpawnLocation::Unrestricted,
        SpawnLocation::OnGround => &SpawnLocation::OnGround,
        SpawnLocation::InWater => &SpawnLocation::InWater,
        SpawnLocation::InLava => &SpawnLocation::InLava,
    }
}

#[derive(Clone, Copy)]
enum SpawnPool {
    Biome(&'static Biome),
    Structure(StructureKeys),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SpawnPoolKey {
    Biome(u8),
    Structure(StructureKeys),
}

impl SpawnPool {
    const fn key(self) -> SpawnPoolKey {
        match self {
            Self::Biome(biome) => SpawnPoolKey::Biome(biome.id),
            Self::Structure(key) => SpawnPoolKey::Structure(key),
        }
    }

    fn contains(self, spawn: &NaturalSpawn, scope: &str) -> bool {
        match self {
            Self::Biome(biome) => !spawn.structure && in_biomes(scope, biome),
            Self::Structure(key) => {
                spawn.structure
                    && matches_biomes(scope, |term| {
                        term.strip_prefix('#').map_or_else(
                            || StructureKeys::from_name(term) == Some(key),
                            |tag| {
                                crate::tags::resolve(
                                    Str::from("worldgen/structure"),
                                    Str::from(tag),
                                )
                                .is_some_and(|values| values.contains(&full_id(key.to_name())))
                            },
                        )
                    })
            }
        }
    }
}

fn spawn_entries(biome: &'static Biome, category: &'static MobCategory) -> Arc<[EmbedderSpawn]> {
    spawn_pool_entries(SpawnPool::Biome(biome), category)
}

fn structure_spawn_entries(
    structure: StructureKeys,
    category: &'static MobCategory,
) -> Arc<[EmbedderSpawn]> {
    spawn_pool_entries(SpawnPool::Structure(structure), category)
}

fn spawn_pool_entries(pool: SpawnPool, category: &'static MobCategory) -> Arc<[EmbedderSpawn]> {
    if !HAS_SPAWNS.load(Ordering::Acquire) {
        return Arc::clone(&EMPTY_SPAWNS);
    }
    let generation = spawn_generation();
    let key = (pool.key(), category.id);
    let snapshot = POOLS_SNAPSHOT.load();
    if snapshot.generation == Some(generation)
        && let Some(cached) = snapshot.get(key)
    {
        return Arc::clone(cached);
    }
    let mut guard = POOLS_BUILD.lock().unwrap_or_else(PoisonError::into_inner);
    let pools = guard.get_or_insert_with(SpawnPools::default);
    if pools.generation != Some(generation) {
        pools.generation = Some(generation);
        pools.snapshot = SpawnPoolSnapshot {
            generation: Some(generation),
            ..SpawnPoolSnapshot::default()
        };
        pools.overrides.clear();
        for mob in types().values().filter(|mob| !mob.spawns.is_empty()) {
            pools
                .overrides
                .entry(mob.owner)
                .or_insert_with(|| read_overrides(mob.owner));
        }
    }
    if let Some(cached) = pools.snapshot.get(key) {
        return Arc::clone(cached);
    }
    let overrides = &pools.overrides;
    let types = types();
    let entries = types
        .values()
        .flat_map(|mob| {
            mob.spawns
                .iter()
                .enumerate()
                .map(move |(index, spawn)| (mob, index, spawn))
        })
        .filter_map(|(mob, index, spawn)| {
            if spawn.category != category {
                return None;
            }
            let config = overrides.get(mob.owner).and_then(|config| {
                config.get(&format!("{}@{index}", mob.id)).or_else(|| {
                    config
                        .get(mob.id)
                        .filter(|entry| entry.biomes.is_none() || mob.spawns.len() == 1)
                })
            });
            let (scope, weight, min_count, max_count) = config
                .and_then(|config| config.apply(spawn))
                .unwrap_or((&spawn.scope, spawn.weight, spawn.min_count, spawn.max_count));
            if weight == 0 || !pool.contains(spawn, scope) {
                return None;
            }
            Some(EmbedderSpawn {
                id: mob.id,
                index,
                carrier: mob.carrier,
                dimensions: mob.geometry.as_ref().map(|geometry| geometry.dimensions),
                category,
                location: location_ref(&spawn.location),
                weight,
                min_count,
                max_count,
                carrier_rules: spawn.carrier_rules,
                default_ground_placement: spawn.default_ground_placement,
                pack_limits: spawn.pack_limits.map(|limits| EmbedderSpawnPackLimits {
                    max_cluster_size: limits.max_cluster_size,
                    use_carrier_group_stop: limits.use_carrier_group_stop,
                }),
            })
        })
        .collect::<Vec<_>>();
    let built: Arc<[EmbedderSpawn]> = Arc::from(entries);
    pools.snapshot.insert(key, Arc::clone(&built));
    POOLS_SNAPSHOT.store(Arc::new(pools.snapshot.clone()));
    built
}

fn valid_biomes(expression: &str) -> bool {
    !expression.is_empty()
        && expression.split('|').all(|group| {
            group.split('&').all(|term| {
                let term = term.trim().strip_prefix('!').unwrap_or(term.trim());
                let term = term.strip_prefix('#').unwrap_or(term);
                !term.is_empty()
                    && term.chars().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || ":_./-".contains(c)
                    })
            })
        })
}

fn matches_biomes(expression: &str, mut contains: impl FnMut(&str) -> bool) -> bool {
    valid_biomes(expression)
        && expression.split('|').any(|group| {
            group.split('&').all(|term| {
                let term = term.trim();
                if let Some(term) = term.strip_prefix('!') {
                    !contains(term)
                } else {
                    contains(term)
                }
            })
        })
}

pub fn in_biomes(biomes: &str, biome: &Biome) -> bool {
    let id = full_id(biome.registry_id);
    matches_biomes(biomes, |term| {
        term.strip_prefix('#').map_or_else(
            || full_id(term) == id,
            |tag| {
                if native::SERVER.get().is_some() {
                    crate::tags::resolve(Str::from("worldgen/biome"), Str::from(tag))
                        .is_some_and(|ids| ids.contains(&id))
                } else {
                    biome_tag(tag).is_some_and(|ids| ids.contains(&u16::from(biome.id)))
                }
            },
        )
    })
}

unsafe extern "C" fn spawn_pool_weight(
    raw: WorldRef,
    position: abi::Pos,
    category: Str,
    excluded_namespace: Str,
) -> i64 {
    // SAFETY: the world and UTF-8 strings are borrowed for this call.
    let (Some(world), Some(category), excluded_namespace) = (unsafe {
        (
            world(raw),
            spawn_category(category.str()),
            excluded_namespace.str(),
        )
    }) else {
        return -1;
    };
    let biome = world
        .level
        .get_rough_biome(&crate::content::block_pos(position));
    let vanilla = if excluded_namespace == "minecraft" {
        0
    } else {
        pool(biome, category)
            .iter()
            .filter(|entry| entry.max_count > 0 && entry.weight > 0)
            .map(|entry| i64::from(entry.weight))
            .sum()
    };
    let entries = spawn_entries(biome, category);
    vanilla
        + entries
            .iter()
            .filter(|entry| {
                entry.max_count > 0
                    && entry.weight > 0
                    && entry.id.split_once(':').map(|(namespace, _)| namespace)
                        != Some(excluded_namespace)
            })
            .map(|entry| i64::from(entry.weight))
            .sum::<i64>()
}

fn active_spawn_category(name: &str) -> Option<&'static MobCategory> {
    spawn_category(name).or_else(|| {
        NAMED_POPULATIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .map(|(category, _)| *category)
    })
}

/// Active biome data only: never use an absent quart's fallback while reading a
/// spawner, and do not replace an empty mod-owned category with vanilla here.
unsafe extern "C" fn biome_spawn_entries(
    raw: WorldRef,
    origin: abi::Pos,
    category: Str,
    context: *mut std::ffi::c_void,
    emit: abi::BiomeSpawnEntrySink,
) -> bool {
    // SAFETY: the world, category and synchronous sink borrow this callback.
    let (Some(world), Some(category)) =
        (unsafe { (world(raw), active_spawn_category(category.str())) })
    else {
        return false;
    };
    let Some(biome) = world
        .level
        .get_biome_if_loaded(&crate::content::block_pos(origin))
    else {
        return false;
    };
    let row = |id: &str, weight, minimum, maximum, dimensions| {
        let row = abi::BiomeSpawnEntry {
            kind: Str::new(id.as_bytes()),
            weight,
            minimum,
            maximum,
            dimensions,
        };
        // SAFETY: the caller's sink copies the borrowed row before returning.
        unsafe { emit(context, &raw const row) };
    };
    for entry in pool(biome, category)
        .iter()
        .filter(|entry| entry.weight > 0 && entry.max_count > 0)
    {
        let id = full_id(entry.r#type);
        let Some(kind) = vanilla(&id) else {
            continue;
        };
        row(
            &id,
            entry.weight,
            entry.min_count,
            entry.max_count,
            kind.dimension,
        );
    }
    for entry in spawn_entries(biome, category)
        .iter()
        .filter(|entry| entry.weight > 0 && entry.max_count > 0)
    {
        let size = entry
            .dimensions
            .map_or(entry.carrier.dimension, |dims| [dims.width, dims.height]);
        row(
            entry.id,
            entry.weight,
            entry.min_count,
            entry.max_count,
            size,
        );
    }
    true
}

unsafe extern "C" fn biome_spawner_position(
    raw: WorldRef,
    origin: abi::Pos,
    destination: abi::Pos,
    category: Str,
    kind: Str,
) -> bool {
    use pumpkin_core::{
        entity::r#type::check_spawn_rules,
        world::natural_spawner::{
            is_on_ground_spawn_position_ok_loaded, is_spawn_position_ok, is_spawn_position_ok_at,
        },
    };
    use pumpkin_util::math::boundingbox::EntityDimensions;

    // SAFETY: the world and names are borrowed for this synchronous query.
    let (Some(world), Some(category), kind) = (unsafe {
        (
            world(raw).and_then(shared),
            active_spawn_category(category.str()),
            kind.str(),
        )
    }) else {
        return false;
    };
    let position = crate::content::block_pos(destination);
    let Some(biome) = world
        .level
        .get_biome_if_loaded(&crate::content::block_pos(origin))
    else {
        return false;
    };
    if world.get_block_state_id_if_loaded(&position).is_none() || !world.is_in_build_limit(position)
    {
        return false;
    }
    let center = Vector3::new(
        f64::from(destination.x) + 0.5,
        f64::from(destination.y),
        f64::from(destination.z) + 0.5,
    );
    let reason = EntitySpawnReason::Spawner;
    if let Some(ty) = vanilla(kind) {
        let id = ty.resource_name;
        return pool(biome, category).iter().any(|row| {
            row.weight > 0
                && row.max_count > 0
                && row.r#type.strip_prefix("minecraft:").unwrap_or(row.r#type)
                    == id.strip_prefix("minecraft:").unwrap_or(id)
        }) && is_spawn_position_ok(&world, &position, ty)
            && check_spawn_rules(ty, world.as_ref(), &position, world.is_thundering(), reason)
            && spawn_bounds_clear(
                &world,
                center,
                EntityDimensions::new(ty.dimension[0], ty.dimension[1], ty.eye_height),
            );
    }
    let rows = spawn_entries(biome, category);
    rows.iter()
        .filter(|entry| entry.id == kind && entry.weight > 0 && entry.max_count > 0)
        .any(|entry| {
            let admitted = if entry.default_ground_placement {
                is_on_ground_spawn_position_ok_loaded(&world, &position, entry.carrier)
            } else {
                is_spawn_position_ok_at(&world, &position, entry.carrier, entry.location)
            };
            admitted
                && (!entry.carrier_rules
                    || check_spawn_rules(
                        entry.carrier,
                        world.as_ref(),
                        &position,
                        world.is_thundering(),
                        reason,
                    ))
                && spawn_check(&world, entry, &position, reason)
        })
}

static BIOME_FULL_IDS: OnceLock<std::sync::Mutex<HashMap<&'static str, &'static str>>> =
    OnceLock::new();
static VANILLA_SPAWN_WEIGHTS: OnceLock<[[std::sync::atomic::AtomicI32; 8]; 256]> = OnceLock::new();

fn cached_biome_full_id(registry_id: &'static str) -> &'static str {
    if registry_id.contains(':') {
        return registry_id;
    }
    let map = BIOME_FULL_IDS.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(PoisonError::into_inner);
    guard
        .entry(registry_id)
        .or_insert_with(|| Box::leak(full_id(registry_id).into_boxed_str()))
}

fn cached_vanilla_weight(biome: &'static Biome, category: &'static MobCategory) -> i32 {
    let table = VANILLA_SPAWN_WEIGHTS.get_or_init(|| {
        std::array::from_fn(|_| std::array::from_fn(|_| std::sync::atomic::AtomicI32::new(-1)))
    });
    let biome_idx = usize::from(biome.id);
    let cat_idx = category.id;
    if biome_idx < 256 && cat_idx < 8 {
        let slot = &table[biome_idx][cat_idx];
        let cached = slot.load(Ordering::Relaxed);
        if cached >= 0 {
            return cached;
        }
        let computed: i32 = pool(biome, category)
            .iter()
            .filter(|entry| entry.max_count > 0)
            .map(|entry| entry.weight.max(0))
            .sum();
        slot.store(computed, Ordering::Relaxed);
        computed
    } else {
        pool(biome, category)
            .iter()
            .filter(|entry| entry.max_count > 0)
            .map(|entry| entry.weight.max(0))
            .sum()
    }
}

fn spawn_check(
    world: &Arc<World>,
    spawn: &EmbedderSpawn,
    pos: &BlockPos,
    reason: EntitySpawnReason,
) -> bool {
    let biome = world.level.get_rough_biome(pos);
    let Some((check, structure)) = types()
        .get(spawn.id)
        .and_then(|mob| mob.spawns.get(spawn.index))
        .map(|rule| (rule.check, rule.structure))
    else {
        return false;
    };
    // The engine validates natural spawns in their current position's pool.
    // Chunk generation only draws from biome pools.
    if matches!(reason, EntitySpawnReason::ChunkGeneration(_))
        && (structure
            || !spawn_entries(biome, spawn.category)
                .iter()
                .any(|entry| entry.id == spawn.id && entry.index == spawn.index))
    {
        return false;
    }
    let name = cached_biome_full_id(biome.registry_id);
    let vanilla_weight = cached_vanilla_weight(biome, spawn.category);
    let check_data = abi::SpawnCheck {
        kind: Str::new(spawn.id.as_bytes()),
        position: abi::Pos {
            x: pos.0.x,
            y: pos.0.y,
            z: pos.0.z,
        },
        biome: Str::new(name.as_bytes()),
        vanilla_weight,
        chunk_generation: matches!(reason, EntitySpawnReason::ChunkGeneration(_)),
    };
    // SAFETY: the world and the check outlive this synchronous callback.
    (unsafe { check(ptr::from_ref::<World>(world).cast(), &raw const check_data) })
        && spawn.dimensions.is_none_or(|dimensions| {
            spawn_bounds_clear(
                world,
                Vector3::new(
                    f64::from(pos.0.x) + 0.5,
                    f64::from(pos.0.y),
                    f64::from(pos.0.z) + 0.5,
                ),
                dimensions,
            )
        })
}

pub static STRUCTURE_MOBS: abi::StructureMobsV1 = abi::StructureMobsV1 {
    size: size_of::<abi::StructureMobsV1>(),
    on_load: on_structure_mob,
    add_spawn: add_structure_spawn,
};

unsafe extern "C" fn on_structure_mob(
    raw: Reg,
    kind: Str,
    callback: abi::StructureMobInitFn,
) -> i32 {
    // SAFETY: registration and the kind identifier remain live for the call.
    let (staging, kind) = unsafe { (native::staging(raw), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.structure_init.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.structure_init = Some(callback);
    code::OK
}

pub fn install_structure_mobs() -> bool {
    install_structure_entity_loader(load_structure_mob)
}

fn load_structure_mob(world: &Arc<World>, nbt: &NbtCompound) -> Option<Arc<dyn EntityBase>> {
    let kind = nbt.get_string("id")?;
    let init = types().get(kind)?.structure_init;
    let [x, y, z] = nbt.get_list("Pos")? else {
        return None;
    };
    let at = [
        x.extract_double()?,
        y.extract_double()?,
        z.extract_double()?,
    ];
    if !at.into_iter().all(f64::is_finite) {
        return None;
    }

    let mob = create(kind, world, Vector3::new(at[0], at[1], at[2]))?;
    if let Some([yaw, pitch]) = nbt.get_list("Rotation")
        && let (Some(yaw), Some(pitch)) = (yaw.extract_float(), pitch.extract_float())
        && yaw.is_finite()
        && pitch.is_finite()
    {
        mob.get_entity().set_rotation(yaw, pitch);
    }
    if nbt.get_bool("PersistenceRequired") == Some(true) {
        mob.get_mob()?.get_mob_entity().set_persistence_required();
    }
    if let Some(living) = mob.get_living_entity()
        && let Some(health) = nbt
            .get_float("Health")
            .filter(|health| health.is_finite() && *health > 0.0)
    {
        living.set_health(health.min(living.get_max_health()));
    }
    if let Some(init) = init {
        let bytes = Nbt::from(nbt.clone()).write_canonical();
        if bytes.len() <= MAX_STATE_BYTES {
            let entity = mob.as_ref();
            // SAFETY: the borrowed entity and the NBT bytes outlive the synchronous call.
            unsafe { init(ptr::from_ref(&entity).cast(), Str::new(&bytes)) };
        }
    }
    Some(mob)
}

/// Give loaded mobs the default for their mod type, including mobs saved before the override.
pub fn default_loot(mob: &pumpkin_core::entity::mob::MobEntity, kind: &str) {
    if let Some((namespace, path)) = kind.split_once(':') {
        mob.death_loot_table
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(|| format!("{namespace}:entities/{path}"));
    }
}

/// Runtime package identity of a genuinely registered kind, never its vanilla carrier.
pub fn registration_owner(kind: &str) -> Option<&'static str> {
    types().get(kind).map(|mob| mob.owner)
}

/// The registered type a mob's custom data names, if that type is still registered.
pub fn registered_kind(base: &dyn EntityBase) -> Option<&'static str> {
    registered_native_kind(base.get_entity())
}

pub fn registered_native_kind(entity: &pumpkin_core::entity::Entity) -> Option<&'static str> {
    registered_type(entity).map(|(id, _)| id)
}

pub fn selector_kind(entity: &pumpkin_core::entity::Entity) -> Option<&'static str> {
    let (id, carrier) = registered_type(entity)?;
    (entity.entity_type == carrier).then_some(id)
}

fn registered_type(
    entity: &pumpkin_core::entity::Entity,
) -> Option<(&'static str, &'static EntityType)> {
    if !HAS_TYPES.load(Ordering::Acquire) {
        return None;
    }
    if let Some((_, meta)) = fast_meta(entity) {
        return Some((meta.id, meta.carrier));
    }
    if entity.host_tag() == HOST_TAG_VANILLA {
        return None;
    }
    let NbtTag::String(name) = entity.get_custom_data(NAMESPACE, TYPE_KEY)? else {
        return None;
    };
    target_carrier(&name)
}

/// The registered mod kind or the explicitly supported vanilla villager.
pub fn storage_kind(base: &dyn EntityBase) -> Option<&'static str> {
    registered_kind(base).or_else(|| {
        (base.get_entity().entity_type == &EntityType::VILLAGER
            && base
                .get_entity()
                .get_custom_data(NAMESPACE, TYPE_KEY)
                .is_none())
        .then_some("minecraft:villager")
    })
}

/// An unregistered carrier supported by durable root replacement.
pub fn replacement_root(base: &dyn EntityBase) -> bool {
    let entity = base.get_entity();
    (entity.entity_type == &EntityType::VILLAGER || entity.entity_type == &EntityType::IRON_GOLEM)
        && entity.get_custom_data(NAMESPACE, TYPE_KEY).is_none()
}

pub unsafe extern "C" fn on_effect(reg: Reg, kind: Str, callback: abi::EffectCallback) -> i32 {
    // SAFETY: the registration and kind are borrowed for the call.
    let (staging, kind) = unsafe { (native::staging(reg), kind.str()) };
    let Some(mob) = staging.mobs.iter_mut().find(|mob| mob.id == kind) else {
        return code::INVALID_DEFINITION;
    };
    if mob.effect_veto.is_some() {
        return code::DUPLICATE_ID;
    }
    mob.effect_veto = Some(callback);
    code::OK
}

pub fn effect_veto(base: &dyn EntityBase) -> Option<abi::EffectCallback> {
    let NbtTag::String(kind) = base.get_entity().get_custom_data(NAMESPACE, TYPE_KEY)? else {
        return None;
    };
    types().get(&*kind)?.effect_veto
}

/// True when `kind` is a registered mod mob type or one of `staged`.
pub fn known(staged: &[Registration], kind: &str) -> bool {
    types().contains_key(kind) || staged.iter().any(|m| m.id == kind)
}

unsafe extern "C" fn kind(raw: EntityRef) -> Str {
    // SAFETY: the entity is live for the callback.
    let id = unsafe { entity(raw) }
        .and_then(registered_kind)
        .unwrap_or("");
    Str::new(id.as_bytes())
}

unsafe extern "C" fn state(raw: EntityRef, out: Sink) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|b| registered_kind(*b).is_some()) else {
        return false;
    };
    let emitted = base
        .get_entity()
        .with_custom_data(NAMESPACE, STATE_KEY, |tag| {
            let slice: &[u8] = match tag {
                NbtTag::ByteArray(bytes) => {
                    // SAFETY: `i8` and `u8` have identical size and alignment (1).
                    unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<u8>(), bytes.len()) }
                }
                _ => &[],
            };
            // SAFETY: the sink is valid for this call and copies synchronously.
            unsafe { (out.put)(out.ctx, 0, Str::new(slice)) };
        })
        .is_some();
    if !emitted {
        // SAFETY: the sink is valid for this call.
        unsafe { (out.put)(out.ctx, 0, Str::new(&[])) };
    }
    true
}

unsafe extern "C" fn set_state(raw: EntityRef, state: Str) -> bool {
    // SAFETY: the entity and bytes are borrowed for this call.
    let (Some(base), bytes) = (unsafe { entity(raw) }, unsafe { state.bytes() }) else {
        return false;
    };
    if bytes.len() > MAX_STATE_BYTES || registered_kind(base).is_none() {
        return false;
    }
    let entity = base.get_entity();
    let unchanged = entity
        .with_custom_data(NAMESPACE, STATE_KEY, |tag| match tag {
            NbtTag::ByteArray(existing) => {
                // SAFETY: `i8` and `u8` have identical size and alignment (1).
                let existing_u8 = unsafe {
                    std::slice::from_raw_parts(existing.as_ptr().cast::<u8>(), existing.len())
                };
                existing_u8 == bytes
            }
            _ => false,
        })
        .unwrap_or(false);
    if unchanged {
        return true;
    }
    let bytes: Box<[i8]> = bytes.iter().map(|&b| b as i8).collect();
    entity.set_custom_data_preserving_host_tag(NAMESPACE, STATE_KEY, NbtTag::ByteArray(bytes));
    true
}

/// Commit both opaque owners under one durable archive decision.
pub fn commit_journal_state(
    path: &std::path::Path,
    archive: crate::menu_checkpoint::transfer::Edit,
    mob: crate::menu_checkpoint::transfer::Edit,
    storage: &mut impl crate::menu_checkpoint::transfer::Storage,
) -> crate::saved_data::TransferOutcome {
    crate::saved_data::commit_persisted_archive_transfer(
        path,
        &crate::menu_checkpoint::transfer::Transfer {
            id: Uuid::new_v4(),
            edits: vec![archive, mob],
        },
        storage,
    )
}

unsafe extern "C" fn compare_state_archive(
    raw: EntityRef,
    expected: Str,
    replacement: Str,
    archive_key: u64,
    archive_expected: Str,
    archive_replacement: Str,
) -> bool {
    // SAFETY: the entity is borrowed for the callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    let bytes = |value: Str, max: usize| {
        if value.len == 0 {
            return Some(Vec::new());
        }
        if value.ptr.is_null() || value.len > max {
            return None;
        }
        // SAFETY: the bounded input is borrowed for the synchronous ABI call.
        Some(unsafe { value.bytes() }.to_vec())
    };
    let (Some(expected), Some(replacement), Some(owner), Some(before), Some(after)) = (
        bytes(expected, MAX_STATE_BYTES),
        bytes(replacement, MAX_STATE_BYTES),
        crate::saved_data::output_archive_key(archive_key),
        bytes(archive_expected, abi::MAX_SAVED_DATA_BYTES),
        bytes(archive_replacement, abi::MAX_SAVED_DATA_BYTES),
    ) else {
        return false;
    };
    if expected == replacement || before == after {
        return false;
    }
    journal_state(
        base.get_entity(),
        &expected,
        &replacement,
        StateDebit::Archive {
            owner,
            before,
            after,
        },
    )
    .is_some()
}

pub static CONTAINER_MOB_EXTRACT: abi::ContainerMobExtractV1Planned =
    abi::ContainerMobExtractV1Planned {
        base: abi::ContainerMobExtractV1Insert {
            base: abi::ContainerMobExtractV1 {
                size: size_of::<abi::ContainerMobExtractV1Planned>(),
                extract: compare_state_container,
            },
            insert: compare_state_container_insert,
        },
        planned_receiver: mob_planned_receiver,
        insert_planned: compare_state_planned_insert,
    };

mod entity_container;
pub use entity_container::ENTITY_CONTAINER_MOB_EXTRACT;

enum StateDebit<'a> {
    Archive {
        owner: String,
        before: Vec<u8>,
        after: Vec<u8>,
    },
    Container {
        position: abi::Pos,
        face: u8,
        slot: u32,
        stack: pumpkin_data::item_stack::ItemStack,
        amount: u8,
    },
    Insert {
        position: abi::Pos,
        face: u8,
        slot: u32,
        expected: pumpkin_data::item_stack::ItemStack,
        offered: pumpkin_data::item_stack::ItemStack,
    },
    PlannedInsert {
        position: abi::Pos,
        face: u8,
        owner: &'static str,
        offered: pumpkin_data::item_stack::ItemStack,
    },
    Entity {
        source: &'a dyn EntityBase,
        slot: u32,
        stack: pumpkin_data::item_stack::ItemStack,
        amount: u8,
    },
}

unsafe extern "C" fn compare_state_container(
    raw: EntityRef,
    position: abi::Pos,
    face: u8,
    slot: u32,
    stack: Str,
    amount: u32,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: the entity and byte slices are borrowed for the callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    if stack.ptr.is_null()
        || stack.len == 0
        || expected.len > MAX_STATE_BYTES
        || replacement.len > MAX_STATE_BYTES
        || replacement.ptr.is_null()
        || (expected.len != 0 && expected.ptr.is_null())
    {
        return false;
    }
    let (Some(stack), Ok(amount)) = (crate::stacks::read_stack(stack), u8::try_from(amount)) else {
        return false;
    };
    if amount == 0 || amount > stack.item_count {
        return false;
    }
    let expected = if expected.len == 0 {
        &[]
    } else {
        // SAFETY: the caller supplies the readable expected-state buffer.
        unsafe { expected.bytes() }
    };
    // SAFETY: the caller supplies the readable replacement-state buffer.
    let replacement = unsafe { replacement.bytes() };
    if expected == replacement {
        return false;
    }
    journal_state(
        base.get_entity(),
        expected,
        replacement,
        StateDebit::Container {
            position,
            face,
            slot,
            stack,
            amount,
        },
    )
    .is_some()
}

unsafe extern "C" fn compare_state_container_insert(
    raw: EntityRef,
    position: abi::Pos,
    face: u8,
    slot: u32,
    expected_stack: Str,
    offered: Str,
    expected: Str,
    replacement: Str,
) -> bool {
    use pumpkin_data::item_stack::ItemStack;
    // SAFETY: entity and byte slices are borrowed for the callback.
    let Some(base) = (unsafe { entity(raw) }).filter(|base| registered_kind(*base).is_some())
    else {
        return false;
    };
    if (expected_stack.len != 0 && expected_stack.ptr.is_null())
        || offered.len == 0
        || offered.ptr.is_null()
        || expected.len > MAX_STATE_BYTES
        || replacement.len > MAX_STATE_BYTES
        || replacement.ptr.is_null()
        || (expected.len != 0 && expected.ptr.is_null())
    {
        return false;
    }
    let Some(offered) = crate::stacks::read_stack(offered).filter(|stack| !stack.is_empty()) else {
        return false;
    };
    let expected_stack = if expected_stack.len == 0 {
        ItemStack::EMPTY.clone()
    } else if let Some(stack) = crate::stacks::read_stack(expected_stack) {
        stack
    } else {
        return false;
    };
    let expected = if expected.len == 0 {
        &[]
    } else {
        // SAFETY: this nonempty buffer was checked and is borrowed for the ABI call.
        unsafe { expected.bytes() }
    };
    // SAFETY: the replacement buffer was checked and is borrowed for the ABI call.
    let replacement = unsafe { replacement.bytes() };
    expected != replacement
        && journal_state(
            base.get_entity(),
            expected,
            replacement,
            StateDebit::Insert {
                position,
                face,
                slot,
                expected: expected_stack,
                offered,
            },
        )
        .is_some()
}

fn receiver_owner(base: &dyn EntityBase) -> Option<&'static str> {
    let kind = registered_kind(base)?;
    types().get(kind).map(|registration| registration.owner)
}

unsafe extern "C" fn mob_planned_receiver(raw: EntityRef, position: abi::Pos, face: u8) -> bool {
    // SAFETY: the entity is borrowed for this synchronous query.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    receiver_owner(base).is_some_and(|owner| {
        crate::containers::planned_receiver(&base.get_entity().world.load(), position, face, owner)
            .is_some()
    })
}

unsafe extern "C" fn compare_state_planned_insert(
    raw: EntityRef,
    position: abi::Pos,
    face: u8,
    offered: Str,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: the entity and all bounded buffers are borrowed for this call.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let Some(owner) = receiver_owner(base) else {
        return false;
    };
    if offered.ptr.is_null()
        || offered.len == 0
        || offered.len > abi::MAX_STACK_BYTES
        || expected.len > MAX_STATE_BYTES
        || replacement.len > MAX_STATE_BYTES
        || replacement.ptr.is_null()
        || (expected.len != 0 && expected.ptr.is_null())
    {
        return false;
    }
    let Some(offered) = crate::stacks::read_stack(offered)
        .filter(|stack| !stack.is_empty() && stack.item_count == 1)
    else {
        return false;
    };
    let expected = if expected.len == 0 {
        &[]
    } else {
        // SAFETY: the nonempty expected buffer was checked above and is borrowed for this call.
        unsafe { expected.bytes() }
    };
    // SAFETY: the replacement buffer was checked above.
    let replacement = unsafe { replacement.bytes() };
    expected != replacement
        && journal_state(
            base.get_entity(),
            expected,
            replacement,
            StateDebit::PlannedInsert {
                position,
                face,
                owner,
                offered,
            },
        )
        .is_some()
}

#[allow(clippy::too_many_lines)]
fn journal_state(
    actor: &pumpkin_core::entity::Entity,
    expected: &[u8],
    replacement: &[u8],
    debit: StateDebit<'_>,
) -> Option<()> {
    use crate::{
        menu_checkpoint::{
            self,
            transfer::{
                Edit, Target,
                entity::{self, LiveEntityStorage},
            },
        },
        saved_data::{self, TransferOutcome},
    };
    let world = actor.world.load_full();
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let mutation = actor.try_checkpoint_mutation()?;
    if actor.is_removed()
        || !std::ptr::eq(world.as_ref(), actor.world.load().as_ref())
        || actor.get_vehicle().is_some()
    {
        return None;
    }
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let root = &world.level.level_folder.root_folder;
    let source = match &debit {
        StateDebit::Entity { source, .. } => Some(source.get_entity()),
        _ => None,
    };
    let _source_mutation = if let Some(source) = source {
        if source.entity_uuid == id
            || source.is_removed()
            || source.get_vehicle().is_some()
            || !std::ptr::eq(world.as_ref(), source.world.load().as_ref())
        {
            return None;
        }
        Some(source.try_checkpoint_mutation()?)
    } else {
        None
    };
    for participant in std::iter::once(actor).chain(source) {
        let participant_id = participant.entity_uuid;
        let participant_pos = participant.chunk_pos.load();
        for candidate in server
            .worlds
            .load()
            .iter()
            .filter(|candidate| candidate.level.level_folder.root_folder == *root)
        {
            let (live, dormant) = candidate.entity_uuid_locations(participant_id)?;
            if !dormant.is_empty()
                || if std::ptr::eq(world.as_ref(), candidate.as_ref()) {
                    live.as_slice() != [participant_pos]
                } else {
                    !live.is_empty()
                }
            {
                return None;
            }
        }
        if participant_id == id || participant_pos != pos {
            menu_checkpoint::transfer::block::wait(
                &server,
                world.flush_entity_checkpoint(&gate, participant_pos),
            )
            .ok()?;
        }
    }
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let mut saved = actor.custom_data().try_lock().ok()?;
    if record.get_compound("data") != Some(&*saved)
        || record
            .get_list("Passengers")
            .is_some_and(|list| !list.is_empty())
    {
        return None;
    }
    let namespace = saved.get_compound(NAMESPACE)?;
    let NbtTag::String(kind) = namespace.get(TYPE_KEY)? else {
        return None;
    };
    if !types().contains_key::<str>(kind.as_ref()) {
        return None;
    }
    match namespace.get(STATE_KEY) {
        Some(NbtTag::ByteArray(bytes))
            if bytes
                .iter()
                .map(|&byte| byte as u8)
                .eq(expected.iter().copied()) => {}
        None if expected.is_empty() => {}
        _ => return None,
    }
    let mut next_namespace = namespace.clone();
    let bytes: Box<[i8]> = replacement.iter().map(|&byte| byte as i8).collect();
    next_namespace
        .child_tags
        .insert(STATE_KEY.into(), NbtTag::ByteArray(bytes));
    let mut next = saved.clone();
    next.put_compound(NAMESPACE, next_namespace);
    let mut record_after = record.clone();
    record_after.put_compound("data", next.clone());
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let edit = Edit {
        target: Target::Entity(id),
        before: Some(entity::encode(&dimension, id, &record)?),
        after: Some(entity::encode(&dimension, id, &record_after)?),
    };
    let mut storage = LiveEntityStorage {
        server: &server,
        world: &world,
        gate: &gate,
        pos,
        id,
        dimension,
    };
    let mut block_change = None;
    match debit {
        StateDebit::Entity {
            source,
            slot,
            stack,
            amount,
        } => {
            if !entity_container::commit(&mut storage, &edit, source, slot, &stack, amount) {
                return None;
            }
        }
        StateDebit::Container {
            position,
            face,
            slot,
            stack,
            amount,
        } => {
            if !crate::containers::extract_to(
                &world,
                &server,
                &gate,
                position,
                face,
                slot,
                stack,
                amount,
                edit,
                &mut storage,
            ) {
                return None;
            }
        }
        StateDebit::Insert {
            position,
            face,
            slot,
            expected,
            offered,
        } => {
            if !crate::containers::insert_from(
                &world,
                &server,
                &gate,
                position,
                face,
                Some((slot, expected)),
                &offered,
                edit,
                &mut storage,
            ) {
                return None;
            }
        }
        StateDebit::PlannedInsert {
            position,
            face,
            owner,
            offered,
        } => {
            block_change = crate::containers::insert_planned_from_mob(
                &world,
                &server,
                &gate,
                position,
                face,
                owner,
                &offered,
                edit,
                &mut storage,
            )?
            .block_change;
        }
        StateDebit::Archive {
            owner,
            before,
            after,
        } => match commit_journal_state(
            &saved_data::world_save_path(&world),
            Edit {
                target: Target::Archive(owner),
                before: Some(before),
                after: Some(after),
            },
            edit,
            &mut storage,
        ) {
            TransferOutcome::Rejected(_) => return None,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("mod mob state transfer requires recovery")
            }
            TransferOutcome::Applied => {}
        },
    }
    *saved = next;
    drop(saved);
    drop(mutation);
    drop(gate);
    if let Some(change) = block_change {
        change.publish(&world);
    }
    Some(())
}

unsafe extern "C" fn uuid(raw: EntityRef, out: *mut [u8; 16]) -> bool {
    // SAFETY: the entity is live for the callback and a non-null `out` is writable.
    let (Some(base), Some(out)) = (unsafe { entity(raw) }, unsafe { out.as_mut() }) else {
        return false;
    };
    *out = *base.get_entity().entity_uuid.as_bytes();
    true
}

unsafe extern "C" fn by_uuid(raw: WorldRef, id: *const [u8; 16]) -> i32 {
    // SAFETY: the world and the UUID are borrowed for the call.
    let (Some(world), Some(id)) = (unsafe { world(raw) }, unsafe { id.as_ref() }) else {
        return -1;
    };
    let id = Uuid::from_bytes(*id);
    world
        .get_player_by_uuid(id)
        .map(|player| player.entity_id())
        .or_else(|| {
            world
                .get_entity_by_uuid(id)
                .map(|e| e.get_entity().entity_id)
        })
        .unwrap_or(-1)
}

unsafe extern "C" fn health(raw: EntityRef, max: *mut f32) -> f32 {
    // SAFETY: the entity is live for the callback.
    let Some(living) = (unsafe { entity(raw) }).and_then(EntityBase::get_living_entity) else {
        return -1.0;
    };
    // SAFETY: a non-null `max` is writable for the call.
    if let Some(max) = unsafe { max.as_mut() } {
        *max = living.get_max_health();
    }
    living.health.load()
}

unsafe extern "C" fn heal(raw: EntityRef, amount: f32) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if !amount.is_finite() || amount <= 0.0 {
        return false;
    }
    match (base.get_player(), base.get_living_entity()) {
        (Some(player), _) => player.heal(amount),
        (None, Some(living)) => living.heal(amount),
        _ => return false,
    }
    true
}

unsafe extern "C" fn passengers(raw: EntityRef, out: *mut i32, capacity: usize) -> usize {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return 0;
    };
    let passengers = base
        .get_entity()
        .passengers()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if !out.is_null() {
        for (i, passenger) in passengers.iter().take(capacity).enumerate() {
            // SAFETY: `out` has room for `capacity` ids and `i` is below it.
            unsafe { out.add(i).write(passenger.get_entity().entity_id) };
        }
    }
    passengers.len()
}

unsafe extern "C" fn tame_effect(raw_world: WorldRef, raw: EntityRef, tamed: bool) -> bool {
    use pumpkin_data::entity::EntityStatus;
    use pumpkin_protocol::bedrock::server::actor_event::ActorEventID;
    // SAFETY: the world and the entity are live for the callback.
    let (Some(world), Some(base)) = (unsafe { world(raw_world) }, unsafe { entity(raw) }) else {
        return false;
    };
    let (java, bedrock) = if tamed {
        (EntityStatus::TamingSucceeded, ActorEventID::TamingSucceeded)
    } else {
        (EntityStatus::TamingFailed, ActorEventID::TamingFailed)
    };
    world.send_entity_status(base.get_entity(), java, bedrock);
    true
}

unsafe extern "C" fn set_no_gravity(raw: EntityRef, no_gravity: bool) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    base.get_entity().set_has_no_gravity(no_gravity);
    true
}

unsafe extern "C" fn set_on_fire(raw: EntityRef, ticks: u32) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    if ticks == 0 {
        base.get_entity().extinguish();
    } else {
        base.set_on_fire_for_ticks(ticks);
    }
    true
}

unsafe extern "C" fn reset_hurt_cooldown(raw: EntityRef) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(living) = (unsafe { entity(raw) }).and_then(EntityBase::get_living_entity) else {
        return false;
    };
    living
        .hurt_cooldown
        .store(0, std::sync::atomic::Ordering::Relaxed);
    true
}

unsafe extern "C" fn projectile_knockback(
    raw: EntityRef,
    strength: f64,
    x: f64,
    z: f64,
    cooldown: i32,
) -> bool {
    // SAFETY: the target is borrowed for the callback.
    let Some(living) = (unsafe { entity(raw) }).and_then(EntityBase::get_living_entity) else {
        return false;
    };
    if !strength.is_finite() || strength < 0.0 || !x.is_finite() || !z.is_finite() {
        return false;
    }
    if cooldown >= 0 {
        living.hurt_cooldown.store(cooldown, Ordering::Relaxed);
    }
    let resistance = living.get_attribute_value(&Attributes::KNOCKBACK_RESISTANCE);
    if x.hypot(z) >= 1.0e-4 {
        living
            .entity
            .apply_knockback(strength * (1.0 - resistance), -x, -z, None);
    }
    true
}

unsafe extern "C" fn try_random_teleport(raw: EntityRef, desired: Vec3, particles: bool) -> bool {
    // SAFETY: the target is borrowed for the callback.
    let Some(base) = (unsafe { entity(raw) }) else {
        return false;
    };
    let Some(living) = base.get_living_entity() else {
        return false;
    };
    let [x, y, z] = desired.0;
    if ![x, y, z]
        .iter()
        .all(|v| v.is_finite() && v.abs() < 30_000_000.0)
    {
        return false;
    }
    let height = living.entity.world.load().dimension.height;
    living.random_teleport(
        base,
        Vector3::new(x, y.clamp(0.0, f64::from(height - 1)), z),
        particles,
        |_| false,
    )
}

unsafe extern "C" fn try_cure_zombie_villager(
    raw: EntityRef,
    starter: *const [u8; 16],
    ticks: i32,
) -> bool {
    use pumpkin_core::entity::mob::zombie::zombie_villager::ZombieVillagerEntity;
    use pumpkin_data::effect::StatusEffect;
    // SAFETY: both the target and the 16-byte ID are borrowed.
    let (Some(base), Some(starter)) = (unsafe { entity(raw) }, unsafe { starter.as_ref() }) else {
        return false;
    };
    let Some(zombie) = base.cast_any().downcast_ref::<ZombieVillagerEntity>() else {
        return false;
    };
    if ticks <= 0
        || !base
            .get_living_entity()
            .is_some_and(|living| living.has_effect(&StatusEffect::WEAKNESS))
    {
        return false;
    }
    zombie.start_converting(Some(Uuid::from_bytes(*starter)), ticks);
    true
}

unsafe extern "C" fn apply_instant_effect(raw: EntityRef, effect: Str, amplifier: u8) -> bool {
    // SAFETY: the effect identifier and the target are borrowed.
    let (Some(living), Some(effect)) = (
        (unsafe { entity(raw) }).and_then(EntityBase::get_living_entity),
        pumpkin_core::entity::effect::resolve_status_effect(unsafe { effect.str() }),
    ) else {
        return false;
    };
    living.apply_instant_effect(effect, amplifier, Some(1.0), None)
}

fn stateless_falling_state(state: u32) -> Option<pumpkin_data::BlockStateId> {
    use pumpkin_data::BlockStateId;

    let state = BlockStateId::from_runtime_id(state)?;
    let block = state.to_state();
    (!block.is_air()
        && !block.is_liquid()
        && (!block.has_block_entity() || pumpkin_data::content::is_lazy_entity(state)))
    .then_some(state)
}

unsafe extern "C" fn can_spawn_falling_block(
    raw: WorldRef,
    state: u32,
    source: *const abi::Pos,
) -> bool {
    use pumpkin_core::block::entities::content::ContentBlockEntity;

    // SAFETY: the world and optional source position are borrowed until return.
    let (Some(world), Some(state), source) = (
        unsafe { world(raw) },
        stateless_falling_state(state),
        unsafe { source.as_ref() },
    ) else {
        return false;
    };
    let Some(pos) = source.copied().map(crate::content::block_pos) else {
        return true;
    };
    if world.get_block_state_id_if_loaded(&pos) != Some(state) {
        return false;
    }
    let Some(entity) = world.get_block_entity(&pos) else {
        return true;
    };
    // A materialized lazy default is admissible only when it holds exactly
    // its identity and coordinates. Real inventory, ticking and populated
    // content records cannot be consumed by a state-only falling path.
    let (Some(entry), Some(entity)) = (
        pumpkin_data::content::state(state.as_u32()).filter(|entry| entry.lazy_entity),
        entity.as_any().downcast_ref::<ContentBlockEntity>(),
    ) else {
        return false;
    };
    let Some(id) = entry.entity else {
        return false;
    };
    let mut empty = NbtCompound::new();
    empty.put_string("id", id.to_owned());
    empty.put_int("x", pos.0.x);
    empty.put_int("y", pos.0.y);
    empty.put_int("z", pos.0.z);
    entity.data_matches(&empty)
}

unsafe extern "C" fn spawn_falling_block(raw: WorldRef, position: Vec3, state: u32) -> i32 {
    use pumpkin_core::entity::{Entity, falling::FallingEntity};
    use pumpkin_world::block::BlockStateCodec;

    // SAFETY: the world handle is borrowed.
    let Some(world) = (unsafe { world(raw) }).and_then(shared) else {
        return -1;
    };
    let [x, y, z] = position.0;
    if ![x, y, z]
        .iter()
        .all(|v| v.is_finite() && v.abs() < 30_000_000.0)
    {
        return -1;
    }
    let position = Vector3::new(x, y, z);
    if !world.is_loaded(&BlockPos::floored_v(position)) {
        return -1;
    }
    let Some(state) = stateless_falling_state(state) else {
        return -1;
    };
    let entity = Entity::new(world.clone(), position, &EntityType::FALLING_BLOCK);
    let id = entity.entity_id;
    let falling = FallingEntity::new(entity, state);
    let mut initial = NbtCompound::new();
    initial.put_compound("BlockState", BlockStateCodec::state_to_nbt(state));
    initial.put_int("Time", 1);
    falling.read_custom_nbt(&initial);
    if world.spawn_entity(Arc::new(falling)) {
        id
    } else {
        -1
    }
}

unsafe extern "C" fn player_input(raw: EntityRef) -> i32 {
    // SAFETY: the entity is live for the callback.
    (unsafe { entity(raw) })
        .and_then(EntityBase::get_player)
        .map_or(-1, |player| {
            i32::from(
                player
                    .last_input
                    .load(std::sync::atomic::Ordering::Relaxed)
                    .cast_unsigned(),
            )
        })
}

// Consume once, rejecting charges from other mounts or an earlier riding tick.
fn released_jump_charge(pending: Option<(i32, i32, i32)>, vehicle: i32, tick: i32) -> i32 {
    let Some((id, received, charge)) = pending else {
        return -1;
    };
    if id == vehicle
        && (0..=2).contains(&tick.wrapping_sub(received))
        && (0..=100).contains(&charge)
    {
        charge
    } else {
        -1
    }
}

unsafe extern "C" fn take_riding_jump(mob: EntityRef, rider: EntityRef) -> i32 {
    // SAFETY: both entity handles are borrowed for this callback.
    let (Some(mob), Some(player)) = (
        unsafe { entity(mob) },
        unsafe { entity(rider) }.and_then(EntityBase::get_player),
    ) else {
        return -1;
    };
    let mount = mob.get_entity();
    if mob.get_mob().is_none()
        || mount.is_removed()
        || player.get_entity().is_removed()
        || player
            .get_entity()
            .get_vehicle()
            .is_none_or(|vehicle| vehicle.get_entity().entity_id != mount.entity_id)
    {
        return -1;
    }
    let passengers = mount
        .passengers()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if passengers
        .first()
        .is_none_or(|rider| rider.get_entity().entity_id != player.get_entity().entity_id)
    {
        return -1;
    }
    released_jump_charge(
        player.pending_riding_jump.swap(None),
        mount.entity_id,
        player
            .tick_counter
            .load(std::sync::atomic::Ordering::Relaxed),
    )
}

unsafe extern "C" fn game_mode(raw: EntityRef) -> i32 {
    use pumpkin_util::GameMode;
    // SAFETY: the entity is live for the callback.
    (unsafe { entity(raw) })
        .and_then(EntityBase::get_player)
        .map_or(-1, |player| match player.gamemode.load() {
            GameMode::Survival => 0,
            GameMode::Creative => 1,
            GameMode::Adventure => 2,
            GameMode::Spectator => 3,
        })
}

unsafe extern "C" fn message(raw: EntityRef, text: Str, action_bar: bool) -> bool {
    // SAFETY: the entity is live and the text borrowed for the call.
    let (Some(player), text) = (
        unsafe { entity(raw) }.and_then(EntityBase::get_player),
        unsafe { text.str() },
    ) else {
        return false;
    };
    player.send_system_message_raw(
        &pumpkin_util::text::TextComponent::text(text.to_owned()),
        action_bar,
    );
    true
}

unsafe extern "C" fn replace_trade_offers(mob: EntityRef, offers: Str) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    // SAFETY: the entity and bytes are borrowed for the call.
    let Some(mob) = (unsafe { entity(mob) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    let Some(villager) = mob.cast_any().downcast_ref::<VillagerEntity>() else {
        return false;
    };
    if offers.len > abi::MAX_STACK_BYTES {
        return false;
    }
    // SAFETY: the host borrows the bytes synchronously.
    let bytes = unsafe { offers.bytes() };
    let mut reader = Cursor::new(bytes);
    let Ok(saved) = Nbt::read(&mut NbtReadHelperJava::new(&mut reader)) else {
        return false;
    };
    if reader.position() != bytes.len() as u64 || saved.root_tag.get_list("Recipes").is_none() {
        return false;
    }
    villager.replace_offers_from_nbt(&saved.root_tag);
    true
}

unsafe extern "C" fn open_trades(mob: EntityRef, player: EntityRef, offers: Str) -> bool {
    use pumpkin_core::entity::passive::villager::VillagerEntity;
    // SAFETY: both entities are live and the bytes borrowed for the call.
    let (Some(mob), Some(player), offers) = (
        unsafe { entity(mob) }.and_then(EntityBase::get_mob),
        unsafe { entity(player) }.and_then(EntityBase::get_player),
        unsafe { offers.bytes() },
    ) else {
        return false;
    };
    let Some(villager) = mob.cast_any().downcast_ref::<VillagerEntity>() else {
        return false;
    };
    let Some(player) = player.world().get_player_by_uuid(player.gameprofile.id) else {
        return false;
    };
    if !offers.is_empty() {
        let mut reader = Cursor::new(offers);
        let Ok(saved) = Nbt::read(&mut NbtReadHelperJava::new(&mut reader)) else {
            return false;
        };
        villager.set_offers_from_nbt(&saved.root_tag);
    }
    let before = player.screen_handler_sync_id.load(Ordering::Relaxed);
    villager.open_trading_screen(&player);
    let current = player
        .current_screen_handler
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let (sync_id, window_type) = {
        let handler = current.lock().unwrap_or_else(PoisonError::into_inner);
        (handler.sync_id(), handler.window_type())
    };
    if sync_id == before || window_type != Some(pumpkin_data::screen::WindowType::Merchant) {
        return false;
    }
    if registered_kind(mob)
        .and_then(crate::mob_ai::merchant_close_callback)
        .is_some()
    {
        let mut trades = OPEN_TRADES.lock().unwrap_or_else(PoisonError::into_inner);
        trades.retain(|_, (screen, _)| screen.strong_count() != 0);
        trades.insert(
            player.gameprofile.id,
            (Arc::downgrade(&current), mob.get_entity().entity_uuid),
        );
    }
    true
}

type TradeScreen = std::sync::Weak<Mutex<dyn pumpkin_inventory::screen_handler::ScreenHandler>>;
static OPEN_TRADES: Mutex<BTreeMap<Uuid, (TradeScreen, Uuid)>> = Mutex::new(BTreeMap::new());

pub struct MerchantCloseHandler;

impl
    pumpkin_core::plugin::EventRwHandler<
        pumpkin_core::plugin::api::events::player::inventory_close::InventoryCloseEvent,
    > for MerchantCloseHandler
{
    fn handle<'a>(
        &'a self,
        _server: &'a Arc<pumpkin_core::server::Server>,
        event: &'a mut pumpkin_core::plugin::api::events::player::inventory_close::InventoryCloseEvent,
    ) -> pumpkin_core::plugin::BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.window_type != Some(pumpkin_data::screen::WindowType::Merchant) {
                return;
            }
            let player = &event.player;
            let trade = OPEN_TRADES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&player.gameprofile.id);
            let Some((screen, merchant)) = trade else {
                return;
            };
            let current = player
                .current_screen_handler
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if !screen
                .upgrade()
                .is_some_and(|screen| Arc::ptr_eq(&screen, &current))
            {
                return;
            }
            let world = player.world();
            let Some(merchant) = world.get_entity_by_uuid(merchant) else {
                return;
            };
            let Some(callback) =
                registered_kind(merchant.as_ref()).and_then(crate::mob_ai::merchant_close_callback)
            else {
                return;
            };
            let player: &dyn EntityBase = player.as_ref();
            let merchant: &dyn EntityBase = merchant.as_ref();
            // SAFETY: world and both entity handles are live for the synchronous callback.
            unsafe {
                callback(
                    ptr::from_ref(world.as_ref()).cast(),
                    ptr::from_ref(&player).cast(),
                    ptr::from_ref(&merchant).cast(),
                );
            };
        })
    }
}

unsafe extern "C" fn award_advancement(
    player: EntityRef,
    advancement: Str,
    criterion: Str,
) -> bool {
    use pumpkin_core::entity::player::advancement::PlayerAdvancement;
    // SAFETY: the player is live and the strings borrowed for the call.
    let (Some(player), id, criterion) = (
        unsafe { entity(player) }.and_then(EntityBase::get_player),
        unsafe { advancement.str() },
        unsafe { criterion.str() },
    ) else {
        return false;
    };
    let Some(advancement) = pumpkin_data::Advancement::from_minecraft_name(id) else {
        return false;
    };
    if advancement.get_criterion(criterion).is_none() {
        return false;
    }
    let Some(player) = player.world().get_player_by_uuid(player.gameprofile.id) else {
        return false;
    };
    let result = player
        .advancements
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .award(advancement, criterion);
    // Completion events and rewards re-enter the advancement lock, so they run after it.
    PlayerAdvancement::finish_award(&player, advancement, result);
    if result.awarded() {
        player
            .advancements
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .flush_dirty(&player, true);
    }
    result.awarded()
}

unsafe extern "C" fn make_persistent(raw: EntityRef) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    mob.get_mob_entity().set_persistence_required();
    true
}

unsafe extern "C" fn set_persistent(raw: EntityRef, persistent: bool) -> bool {
    // SAFETY: the entity is live for the callback.
    let Some(mob) = (unsafe { entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    mob.get_mob_entity()
        .persistence_required
        .store(persistent, Ordering::Relaxed);
    true
}

#[cfg(test)]
mod juvenile_geometry_tests {
    use super::*;

    #[test]
    fn only_a_committed_opted_in_body_resolves_its_juvenile_capability() -> Result<(), &'static str>
    {
        let mut committed = BTreeMap::new();
        let mut opted = Registration::new("fixture:juvenile", &EntityType::RAVAGER, Vec::new());
        let ordinary = Registration::new("fixture:ordinary", &EntityType::RAVAGER, Vec::new());
        opted.geometry = Some(Geometry {
            dimensions: pumpkin_util::math::boundingbox::EntityDimensions::new(5.0, 8.0, 6.8),
            immovable: false,
            pass_through: String::new(),
            juvenile: Some(JuvenileGeometry {
                scale: NativeBabyScale::new(0.15).ok_or("valid fixture baby scale")?,
                token: 7,
            }),
        });
        committed.insert(ordinary.id, ordinary);
        assert_eq!(registered_juvenile_kind(&committed, 7), None);
        committed.insert(opted.id, opted);
        assert_eq!(
            registered_juvenile_kind(&committed, 7),
            Some("fixture:juvenile")
        );
        for token in [0, 1, 6, 8, u64::MAX] {
            assert_eq!(registered_juvenile_kind(&committed, token), None);
        }
        Ok(())
    }
}

#[cfg(test)]
mod living_root_snapshot_tests {
    use super::*;

    fn sample(carrier: &EntityType, id: Uuid) -> NbtCompound {
        let mut saved = NbtCompound::new();
        saved.put_string("id", format!("minecraft:{}", carrier.resource_name));
        saved.put_uuid("UUID", id);
        saved.put("Health", NbtTag::Float(7.0));
        saved.put_int("Marked", 42);
        saved
    }

    #[test]
    fn read_only_root_keeps_native_canonical_identity_and_data() {
        let id = Uuid::from_bytes([9; 16]);
        for carrier in [&EntityType::COW, &EntityType::POLAR_BEAR] {
            let saved = sample(carrier, id);
            let expected = Nbt::from(saved.clone()).write_canonical().to_vec();
            assert_eq!(
                canonical_living_root_snapshot(saved, carrier, id),
                Some(expected)
            );
        }
    }

    #[test]
    fn read_only_root_rejects_invalid_or_unbounded_images() {
        let id = Uuid::from_bytes([9; 16]);
        let carrier = &EntityType::COW;
        let saved = sample(carrier, id);
        assert!(canonical_living_root_snapshot(saved.clone(), carrier, Uuid::nil()).is_none());
        assert!(
            canonical_living_root_snapshot(saved.clone(), carrier, Uuid::from_bytes([8; 16]))
                .is_none()
        );
        assert!(
            canonical_living_root_snapshot(saved.clone(), &EntityType::POLAR_BEAR, id).is_none()
        );
        let mut wrong = saved.clone();
        wrong.put("Health", NbtTag::Float(0.0));
        assert!(canonical_living_root_snapshot(wrong, carrier, id).is_none());
        let mut wrong = saved.clone();
        wrong.put_list("Passengers", vec![NbtTag::Compound(NbtCompound::new())]);
        assert!(canonical_living_root_snapshot(wrong, carrier, id).is_none());
        let mut oversized = saved;
        oversized.put(
            "Marked",
            NbtTag::ByteArray(vec![0i8; abi::MAX_STACK_BYTES].into_boxed_slice()),
        );
        assert!(canonical_living_root_snapshot(oversized, carrier, id).is_none());
    }
}

#[cfg(test)]
mod signed_age_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn native_signed_age_uses_one_write_and_keeps_its_cooldown_clock() {
        let age = Cell::new(0);
        let writes = Cell::new(0);
        let cooldown = AtomicI32::new(17);
        let apply = |requested| {
            apply_signed_age(
                requested,
                SignedAgeOwner::Native {
                    can_be_a_baby: true,
                },
                |value| {
                    age.set(value);
                    writes.set(writes.get() + 1);
                },
                &cooldown,
            )
        };

        assert!(apply(-24000));
        assert_eq!((age.get(), writes.get()), (-24000, 1));
        assert!(apply(6000));
        assert_eq!((age.get(), writes.get()), (6000, 2));
        assert!(apply(0));
        assert_eq!((age.get(), writes.get()), (0, 3));
        // Native ageable entities use the signed age itself; do not introduce
        // a second ticking deadline or alter the pre-existing raw field.
        assert_eq!(cooldown.load(Ordering::Relaxed), 17);
    }

    #[test]
    fn logical_signed_age_preserves_growth_and_synchronizes_cooldown() {
        let age = Cell::new(0);
        let writes = Cell::new(0);
        let cooldown = AtomicI32::new(6000);
        let apply = |requested| {
            apply_signed_age(
                requested,
                SignedAgeOwner::Logical,
                |value| {
                    age.set(value);
                    writes.set(writes.get() + 1);
                },
                &cooldown,
            )
        };

        assert!(apply(-24000));
        assert_eq!((age.get(), cooldown.load(Ordering::Relaxed)), (-24000, 0));
        assert_eq!(writes.get(), 1);
        assert!(apply(6000));
        assert_eq!((age.get(), cooldown.load(Ordering::Relaxed)), (6000, 6000));
        assert_eq!(writes.get(), 2);
        assert!(apply(0));
        assert_eq!((age.get(), cooldown.load(Ordering::Relaxed)), (0, 0));
        assert_eq!(writes.get(), 3);
    }

    #[test]
    fn native_adult_only_declines_negative_age_without_a_write() {
        let age = Cell::new(0);
        let cooldown = AtomicI32::new(6);
        let owner = SignedAgeOwner::Native {
            can_be_a_baby: false,
        };
        assert!(!apply_signed_age(
            -24000,
            owner,
            |value| age.set(value),
            &cooldown
        ));
        assert_eq!((age.get(), cooldown.load(Ordering::Relaxed)), (0, 6));

        assert!(apply_signed_age(
            6000,
            owner,
            |value| age.set(value),
            &cooldown
        ));
        assert_eq!((age.get(), cooldown.load(Ordering::Relaxed)), (6000, 6));
    }
}

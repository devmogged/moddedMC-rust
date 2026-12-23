use std::{
    collections::BTreeMap,
    ptr,
    sync::{Arc, LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{block::blocks::tnt::TNTBlock, entity::EntityBase, world::World};
use pumpkin_data::{FacingExt, block_properties::Facing, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::position::BlockPos;
use uuid::Uuid;

pub static DISPENSE_MOBS: abi::DispenseMobsV1 = abi::DispenseMobsV1 {
    size: size_of::<abi::DispenseMobsV1>(),
    register: crate::content::register_dispense_mob,
};

pub static DISPENSE_TARGET: abi::DispenseTargetV1 = abi::DispenseTargetV1 {
    size: size_of::<abi::DispenseTargetV1>(),
    register: crate::content::register_dispense_target,
};

pub static PROJECTILE_WORLD: abi::ProjectileWorldV1 = abi::ProjectileWorldV1 {
    size: size_of::<abi::ProjectileWorldV1>(),
    register_dispense: crate::content::register_dispense,
    prime_tnt,
    spawn_ownerless_controlled: crate::entities::spawn_ownerless_controlled,
};

pub static PROJECTILE_CONTEXT: abi::ProjectileWorldV2 =
    projectile_context(size_of::<abi::ProjectileWorldV2>());

pub static NATIVE_ARROWS: abi::ProjectileWorldV3 =
    native_arrows(size_of::<abi::ProjectileWorldV3>());

pub static NATIVE_SPLASH: abi::ProjectileWorldV4 =
    native_splash(size_of::<abi::ProjectileWorldV4>());

pub static PROJECTILE_CELLS: abi::ProjectileWorldV5 = abi::ProjectileWorldV5 {
    base: native_splash(size_of::<abi::ProjectileWorldV5>()),
    cell_contact,
};

const fn native_splash(size: usize) -> abi::ProjectileWorldV4 {
    abi::ProjectileWorldV4 {
        base: native_arrows(size),
        throw_splash: crate::entities::throw_native_splash,
    }
}

unsafe extern "C" fn cell_contact(
    raw_world: WorldRef,
    raw_projectile: abi::EntityRef,
    position: abi::Pos,
    out: *mut abi::ProjectileCellContact,
) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: the world and projectile are borrowed through this call.
    let (Some(world), Some(projectile)) = (unsafe { crate::content::world(raw_world) }, unsafe {
        crate::content::entity(raw_projectile)
    }) else {
        return false;
    };
    let actor = projectile.get_entity();
    let position = crate::content::block_pos(position);
    // Every native projectile owns a projectile context, even if its shooter
    // is absent. A burning player or other non-projectile is not a contact.
    if actor.is_removed()
        || projectile.get_projectile_owner().is_none()
        || !ptr::eq(world, &raw const **actor.world.load())
        || !world.is_loaded(&position)
    {
        return false;
    }
    let contact = abi::ProjectileCellContact {
        burning: actor.is_on_fire(),
        may_interact: pumpkin_core::entity::projectile::may_interact(projectile, world, &position),
    };
    // SAFETY: the caller supplied a writable output through this call.
    unsafe { out.write(contact) };
    true
}

const fn native_arrows(size: usize) -> abi::ProjectileWorldV3 {
    abi::ProjectileWorldV3 {
        base: projectile_context(size),
        arrow_ammo_kind: crate::entities::native_arrow_ammo_kind,
        spawn_native_arrow: crate::entities::spawn_native_arrow,
    }
}

const fn projectile_context(size: usize) -> abi::ProjectileWorldV2 {
    abi::ProjectileWorldV2 {
        base: abi::ProjectileWorldV1 {
            size,
            register_dispense: crate::content::register_dispense,
            prime_tnt,
            spawn_ownerless_controlled: crate::entities::spawn_ownerless_controlled,
        },
        spawn_controlled_arrow: crate::entities::spawn_controlled_arrow,
        arrow_stacks,
        arrow_post_hurt,
        block_impact,
        firework_payload,
        clear_piercing,
    }
}

pub static ACTOR_CONTACT: abi::ActorProjectileContactV1 = abi::ActorProjectileContactV1 {
    size: size_of::<abi::ActorProjectileContactV1>(),
    block: actor_block_contact,
    entity: actor_entity_contact,
    sweep: actor_block_sweep,
};

unsafe extern "C" fn actor_block_sweep(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    out: *mut abi::ActorProjectileSweep,
) -> bool {
    use pumpkin_util::math::{boundingbox::BoundingBox, vector3::Vector3};
    use pumpkin_world::clip::traverse_blocks;

    if out.is_null()
        || !from
            .0
            .iter()
            .chain(&to.0)
            .all(|axis| axis.abs() <= 30_000_000.0)
    {
        return false;
    }
    // SAFETY: the world handle is borrowed for the synchronous sweep.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let [x, y, z] = from.0;
    let from = Vector3::new(x, y, z);
    let [x, y, z] = to.0;
    let to = Vector3::new(x, y, z);
    let delta = to - from;
    if delta.length_squared() > 256.0 {
        return false;
    }
    let hit = traverse_blocks(from, to, |pos| {
        if !world.is_in_height_limit(pos.0.y) {
            return None;
        }
        let state = world.get_block_state_if_loaded(pos);
        let fraction = state.map_or_else(
            || {
                BoundingBox::new_array([0.0; 3], [1.0; 3])
                    .at_pos(*pos)
                    .ray_intersection(from, delta)
            },
            |state| {
                state
                    .get_block_collision_shapes_at(pos)
                    .filter_map(|bounds| bounds.at_pos(*pos).ray_intersection(from, delta))
                    .filter(|fraction| *fraction <= 1.0)
                    .min_by(f64::total_cmp)
            },
        )?;
        (fraction <= 1.0).then_some(abi::ActorProjectileSweep {
            block: crate::native::pos(*pos),
            fraction,
            loaded: state.is_some(),
        })
    });
    let Some(hit) = hit else { return false };
    // SAFETY: the SDK provides a writable output for this call.
    unsafe { out.write(hit) };
    true
}

fn actor_contact_point(
    projectile: &pumpkin_core::entity::Entity,
    point: abi::Vec3,
) -> Option<pumpkin_util::math::vector3::Vector3<f64>> {
    use pumpkin_util::math::vector3::Vector3;
    let [x, y, z] = point.0;
    let pos = projectile.pos.load();
    ([x, y, z].iter().all(|axis| axis.is_finite())
        && (x - pos.x).abs() <= 9.0
        && (y - pos.y).abs() <= 9.0
        && (z - pos.z).abs() <= 9.0)
        .then_some(Vector3::new(x, y, z))
}

unsafe extern "C" fn actor_block_contact(
    raw: abi::EntityRef,
    owner: i32,
    arrow: bool,
    block: abi::Pos,
    point: abi::Vec3,
) -> bool {
    // SAFETY: the projectile handle is borrowed for this call.
    let Some(carrier) =
        (unsafe { crate::content::entity(raw) }).and_then(crate::native_entity::projectile_carrier)
    else {
        return false;
    };
    let Some(point) = actor_contact_point(&carrier.entity, point) else {
        return false;
    };
    let block = crate::content::block_pos(block);
    if (f64::from(block.0.x) - point.x).abs() > 1.000_001
        || (f64::from(block.0.y) - point.y).abs() > 1.000_001
        || (f64::from(block.0.z) - point.z).abs() > 1.000_001
    {
        return false;
    }
    let world = carrier.entity.world.load();
    let owner = world
        .get_entity_by_id(owner)
        .map(|entity| entity.get_entity().entity_uuid);
    carrier.set_projectile_context(owner, arrow);
    pumpkin_core::entity::projectile::controlled_block_impact_at(carrier, &block, &point)
}

unsafe extern "C" fn actor_entity_contact(
    raw: abi::EntityRef,
    owner: abi::EntityRef,
    target: abi::EntityRef,
    point: abi::Vec3,
    damage: f32,
    arrow: bool,
    piercing: bool,
) -> i32 {
    use pumpkin_data::damage::DamageType;
    use std::sync::atomic::Ordering;

    // SAFETY: all entity handles are borrowed for this call.
    let (Some(carrier), Some(owner), Some(target)) = (
        (unsafe { crate::content::entity(raw) }).and_then(crate::native_entity::projectile_carrier),
        unsafe { crate::content::entity(owner) },
        unsafe { crate::content::entity(target) },
    ) else {
        return -1;
    };
    let Some(point) = actor_contact_point(&carrier.entity, point) else {
        return -1;
    };
    let world = carrier.entity.world.load();
    if !damage.is_finite()
        || damage < 0.0
        || !Arc::ptr_eq(&world, &owner.get_entity().world.load())
        || !Arc::ptr_eq(&world, &target.get_entity().world.load())
        || !target.get_entity().is_alive()
    {
        return -1;
    }
    let owner_entity = owner.get_entity();
    carrier.set_projectile_context(Some(owner_entity.entity_uuid), arrow);

    let target_entity = target.get_entity();
    let fire = arrow
        && carrier.entity.is_on_fire()
        && target_entity.entity_type != &pumpkin_data::entity::EntityType::ENDERMAN;
    let fire_ticks = target_entity.fire_ticks.load(Ordering::Relaxed);
    if fire {
        target_entity.set_on_fire_for(5.0);
    }
    let damage_type = if arrow {
        DamageType::ARROW
    } else {
        DamageType::MOB_PROJECTILE
    };
    let accepted = target.damage_with_context(
        target,
        damage,
        damage_type,
        Some(point),
        Some(carrier),
        Some(owner),
    );
    if accepted {
        if arrow
            && !piercing
            && let Some(living) = target.get_living_entity()
        {
            living.set_arrow_count(living.get_arrow_count().saturating_add(1));
        }
        return 1;
    }
    if fire {
        target_entity
            .fire_ticks
            .store(fire_ticks, Ordering::Relaxed);
    }
    i32::from(arrow && !target.projectile_receives_side_effects_on_hit(false)) * 2
}

unsafe extern "C" fn block_impact(raw: abi::EntityRef, block: abi::Pos, point: abi::Vec3) -> bool {
    use pumpkin_core::entity::projectile::controlled_block_impact_at;
    use pumpkin_util::math::vector3::Vector3;
    use std::sync::atomic::Ordering;

    // SAFETY: the projectile is borrowed for the call.
    let Some(projectile) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    let base = projectile.get_entity();
    let [x, y, z] = point.0;
    let point = Vector3::new(x, y, z);
    let block = crate::content::block_pos(block);
    if base.is_removed()
        || base.controlled_projectile_lease.load(Ordering::Relaxed) <= 0
        || ![x, y, z].iter().all(|n| n.is_finite())
        || (base.pos.load() - point).length_squared() > 1.0e-8
    {
        return false;
    }
    if (block.0.x as f64 - x).abs() > 1.000001
        || (block.0.y as f64 - y).abs() > 1.000001
        || (block.0.z as f64 - z).abs() > 1.000001
    {
        return false;
    }
    controlled_block_impact_at(projectile, &block, &point)
}

unsafe extern "C" fn arrow_stacks(raw: abi::EntityRef, out: abi::Sink) -> bool {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    // SAFETY: the arrow and output sink are borrowed for this call.
    let Some(arrow) = (unsafe { crate::content::entity(raw) })
        .and_then(|base| base.cast_any().downcast_ref::<ArrowEntity>())
    else {
        return false;
    };
    let Some(ammunition) = arrow.get_ammunition_item().to_nbt() else {
        return false;
    };
    let ammunition = Nbt::from(ammunition).write_canonical();
    let weapon = arrow
        .get_weapon_item()
        .and_then(|stack| stack.to_nbt())
        .map(|stack| Nbt::from(stack).write_canonical());
    if ammunition.len() > abi::MAX_STACK_BYTES
        || weapon
            .as_ref()
            .is_some_and(|bytes| bytes.len() > abi::MAX_STACK_BYTES)
    {
        return false;
    }
    // SAFETY: the output copies these temporary byte buffers synchronously.
    unsafe {
        (out.put)(out.ctx, 0, Str::new(&ammunition));
        if let Some(weapon) = weapon {
            (out.put)(out.ctx, 1, Str::new(&weapon));
        }
    }
    true
}

unsafe extern "C" fn arrow_post_hurt(raw: abi::EntityRef, target: abi::EntityRef) -> bool {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    use std::sync::atomic::Ordering;
    // SAFETY: both handles are borrowed for this call.
    let (Some(arrow), Some(target)) = (
        (unsafe { crate::content::entity(raw) })
            .and_then(|base| base.cast_any().downcast_ref::<ArrowEntity>()),
        unsafe { crate::content::entity(target) },
    ) else {
        return false;
    };
    let Some(living) = target.get_living_entity() else {
        return false;
    };
    if arrow
        .entity
        .controlled_projectile_lease
        .load(Ordering::Relaxed)
        <= 0
        || arrow.entity.is_removed()
        || !Arc::ptr_eq(
            &arrow.entity.world.load(),
            &target.get_entity().world.load(),
        )
    {
        return false;
    }
    arrow.do_post_hurt_effects(living, target);
    true
}

unsafe extern "C" fn clear_piercing(raw: abi::EntityRef) -> bool {
    use pumpkin_core::entity::projectile::{arrow::ArrowEntity, trident::TridentEntity};

    // SAFETY: the projectile is borrowed for this synchronous call.
    let Some(projectile) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    if let Some(arrow) = projectile.cast_any().downcast_ref::<ArrowEntity>() {
        arrow.set_pierce_level(0);
    } else if let Some(trident) = projectile.cast_any().downcast_ref::<TridentEntity>() {
        trident.set_pierce_level(0);
    } else {
        return false;
    }
    true
}

unsafe extern "C" fn firework_payload(
    raw: WorldRef,
    source: i32,
    owner: i32,
    attached: i32,
    stack: Str,
) -> bool {
    use pumpkin_core::entity::projectile::firework_rocket::deal_firework_damage;
    use pumpkin_data::data_component_impl::FireworksImpl;

    // SAFETY: the world and stack are borrowed for the call.
    let (Some(world), Some(stack)) = (
        unsafe { crate::content::world(raw) },
        crate::stacks::read_stack(stack),
    ) else {
        return false;
    };
    let (Some(source), Some(fireworks)) = (
        world.get_entity_by_id(source),
        stack.get_data_component::<FireworksImpl>(),
    ) else {
        return false;
    };
    if !(1..=256).contains(&fireworks.explosions.len()) {
        return false;
    }
    let owner = world.get_entity_by_id(owner);
    deal_firework_damage(
        world,
        source.as_ref(),
        owner.as_deref(),
        (attached >= 0).then_some(attached),
        fireworks.explosions.len(),
    );
    true
}

struct TargetTransaction<'a> {
    world: &'a World,
    source: BlockPos,
    source_state: u32,
    slot: u32,
    expected: &'a ItemStack,
    target: BlockPos,
    target_state: u32,
    committed: bool,
}

unsafe extern "C" fn compare_target(
    context: *mut std::ffi::c_void,
    edit: *const abi::ContentEntityEdit,
    replacement: Str,
) -> bool {
    // SAFETY: the host lends the transaction and the mod lends its edit for this call.
    let (Some(context), Some(edit)) = (
        unsafe { context.cast::<TargetTransaction<'_>>().as_mut() },
        unsafe { edit.as_ref() },
    ) else {
        return false;
    };
    if context.committed
        || crate::content::block_pos(edit.position) != context.target
        || edit.state != context.target_state
    {
        return false;
    }
    let replacement = if replacement.len == 0 {
        ItemStack::EMPTY.clone()
    } else if let Some(stack) = crate::stacks::read_exact_stack(replacement) {
        stack
    } else {
        return false;
    };
    let Some(edit) = crate::menu_checkpoint::transfer::block::decode_participant(edit) else {
        return false;
    };
    context.committed = crate::containers::replace_dispenser_slot(
        context.world,
        context.source,
        context.source_state,
        context.slot,
        context.expected,
        &replacement,
        edit,
    );
    context.committed
}

pub fn dispense_target(
    world: &Arc<World>,
    source: &BlockPos,
    facing: Facing,
    slot: usize,
    stack: &ItemStack,
) -> bool {
    use pumpkin_data::{Block, block_properties::DispenserLikeProperties};

    let Some(source_state) = world.get_block_state_id_if_loaded(source) else {
        return false;
    };
    if source_state.to_block().id != Block::DISPENSER.id
        || DispenserLikeProperties::from_state_id(source_state).facing != facing
    {
        return false;
    }
    let target = source.offset(facing.to_block_direction().to_offset());
    let Some(target_state) = world.get_block_state_id_if_loaded(&target) else {
        return false;
    };
    let (Some(callback), Some(saved), Ok(slot)) = (
        crate::content::dispenser_target_callback(target_state),
        stack.to_nbt(),
        u32::try_from(slot),
    ) else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    let mut context = TargetTransaction {
        world,
        source: *source,
        source_state: source_state.as_u32(),
        slot,
        expected: stack,
        target,
        target_state: target_state.as_u32(),
        committed: false,
    };
    let event = abi::DispenseTargetEvent {
        world: Arc::as_ptr(world).cast(),
        position: crate::native::pos(target),
        state: context.target_state,
        stack: Str::new(&bytes),
        transaction: ptr::from_mut(&mut context).cast(),
        compare: compare_target,
    };
    // SAFETY: event, stack and transaction are borrowed until the callback returns.
    unsafe { callback(&raw const event) };
    context.committed
}

pub fn dispense(world: &Arc<World>, position: &BlockPos, facing: Facing, stack: &ItemStack) -> u8 {
    let Some(callback) = crate::content::dispenser_callback(stack.item.id) else {
        return 0;
    };
    let Some(saved) = stack.to_nbt() else {
        return 0;
    };
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return 0;
    }
    // SAFETY: world and saved stack are borrowed for the synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            crate::native::pos(*position),
            facing.to_block_direction() as u8,
            Str::new(&bytes),
        )
    }
}

type MobPlan = Result<Option<(String, Vec<u8>, abi::Vec3)>, ()>;

unsafe extern "C" fn collect_mob_plan(
    context: *mut std::ffi::c_void,
    kind: Str,
    saved: Str,
    at: abi::Vec3,
) -> bool {
    // SAFETY: this sink points to the single plan borrowed from dispense_mob.
    let plan = unsafe { &mut *context.cast::<MobPlan>() };
    if !matches!(plan, Ok(None))
        || !(1..=256).contains(&kind.len)
        || !(1..=abi::MAX_STACK_BYTES).contains(&saved.len)
        || kind.ptr.is_null()
        || saved.ptr.is_null()
    {
        *plan = Err(());
        return false;
    }
    // SAFETY: bounded strings and data are borrowed for the call.
    let (kind, saved) = unsafe { (kind.str(), saved.bytes()) };
    if kind.is_empty() {
        *plan = Err(());
        return false;
    }
    *plan = Ok(Some((kind.to_owned(), saved.to_vec(), at)));
    true
}

pub fn dispense_mob(
    world: &Arc<World>,
    position: &BlockPos,
    facing: Facing,
    slot: usize,
    stack: &ItemStack,
) -> bool {
    let (Some(callback), Some(saved)) = (
        crate::content::dispenser_mob_callback(stack.item.id),
        stack.to_nbt(),
    ) else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    let mut plan: MobPlan = Ok(None);
    // SAFETY: all handles, bytes and the output context are borrowed synchronously.
    let accepted = unsafe {
        callback(
            Arc::as_ptr(world).cast(),
            crate::native::pos(*position),
            facing.to_block_direction() as u8,
            Str::new(&bytes),
            ptr::from_mut(&mut plan).cast(),
            collect_mob_plan,
        )
    };
    if !accepted {
        return false;
    }
    let Ok(Some((kind, saved, at))) = plan else {
        return false;
    };
    crate::mobs::restore_from_dispenser(world, *position, slot, stack, &kind, &saved, at.0)
}

unsafe extern "C" fn prime_tnt(raw: WorldRef, position: abi::Pos, fuse: u32, igniter: i32) -> bool {
    // SAFETY: world is borrowed for the call.
    let Some(world) = (unsafe { crate::content::world(raw) }).and_then(crate::content::shared)
    else {
        return false;
    };
    let position = crate::content::block_pos(position);
    if !(1..=i16::MAX as u32).contains(&fuse)
        || world.get_block_state_id_if_loaded(&position).is_none()
    {
        return false;
    }
    let owner = world.get_entity_by_id(igniter);
    if igniter != -1 && owner.is_none() {
        return false;
    }
    TNTBlock::prime_by_with_fuse(
        &world,
        &position,
        fuse,
        owner.as_deref().map(EntityBase::get_entity),
    )
}

const FLIGHT: &str = "controlled_projectile";
static RESUME: LazyLock<RwLock<BTreeMap<String, abi::ProjectileResumeFn>>> =
    LazyLock::new(RwLock::default);

pub static STATE: abi::ProjectileStateV1 = abi::ProjectileStateV1 {
    size: size_of::<abi::ProjectileStateV1>(),
    register_resume,
    spawn,
    set_state,
    compare_hand,
};

unsafe extern "C" fn register_resume(reg: abi::Reg, callback: abi::ProjectileResumeFn) -> i32 {
    // SAFETY: the registrar is borrowed for registration.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .content_hooks
        .projectile_resume;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

pub fn commit_resume(mod_id: &str, callback: Option<abi::ProjectileResumeFn>) {
    if let Some(callback) = callback {
        RESUME
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(mod_id.to_owned(), callback);
    }
}

pub fn resume(projectile: &dyn EntityBase) {
    let base = projectile.get_entity();
    let Some(NbtTag::Compound(flight)) = base.get_custom_data("moddedmc", FLIGHT) else {
        return;
    };
    let (Some(mod_id), Some(state)) = (flight.get_string("mod"), flight.get_byte_array("state"))
    else {
        return;
    };
    if state.is_empty() || state.len() > abi::MAX_PROJECTILE_STATE {
        return;
    }
    let callback = RESUME
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(mod_id)
        .copied();
    if let Some(callback) = callback {
        let state: Vec<_> = state.iter().map(|b| b.cast_unsigned()).collect();
        let world = base.world.load();
        // SAFETY: the world, entity and payload are borrowed throughout the callback.
        unsafe {
            callback(
                ptr::from_ref(world.as_ref()).cast(),
                (&raw const projectile).cast(),
                Str::new(&state),
            );
        }
    }
}

fn state_bytes(state: Str) -> Option<Box<[i8]>> {
    if state.ptr.is_null() || !(1..=abi::MAX_PROJECTILE_STATE).contains(&state.len) {
        return None;
    }
    // SAFETY: the SDK borrows the state byte range for this call.
    Some(
        unsafe { state.bytes() }
            .iter()
            .map(|b| b.cast_signed())
            .collect(),
    )
}

fn registered_mod(mod_id: Str) -> Option<String> {
    if mod_id.ptr.is_null() || !(1..=128).contains(&mod_id.len) {
        return None;
    }
    // SAFETY: the SDK borrows the ID byte range for this call.
    let mod_id = std::str::from_utf8(unsafe { mod_id.bytes() }).ok()?;
    RESUME
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get_key_value(mod_id)
        .map(|(key, _)| key.clone())
}

fn prepare(
    world: &Arc<World>,
    mod_id: &str,
    owner: Option<Uuid>,
    shot: &abi::StatefulProjectileSpawn,
) -> Option<Arc<dyn EntityBase>> {
    use pumpkin_core::entity::projectile::queue_controlled_projectile_resume;

    let bytes = state_bytes(shot.state)?;
    let native = abi::ControlledProjectileSpawn {
        uuid: *Uuid::new_v4().as_bytes(),
        kind: shot.kind,
        position: shot.position,
        velocity: shot.velocity,
    };
    let projectile = crate::journaled_projectiles::make_projectile(world, owner, &native)?;
    let mut flight = NbtCompound::new();
    flight.put_string("mod", mod_id.to_owned());
    flight.put("state", NbtTag::ByteArray(bytes));
    let base = projectile.get_entity();
    base.set_custom_data("moddedmc", FLIGHT, NbtTag::Compound(flight));
    queue_controlled_projectile_resume(base);
    Some(projectile)
}

unsafe extern "C" fn spawn(
    raw: WorldRef,
    mod_id: Str,
    owner: i32,
    shot: *const abi::StatefulProjectileSpawn,
) -> i32 {
    // SAFETY: world and shot descriptor are borrowed for the call.
    let (Some(world), Some(shot), Some(mod_id)) = (
        unsafe { crate::content::world(raw) }.and_then(crate::content::shared),
        unsafe { shot.as_ref() },
        registered_mod(mod_id),
    ) else {
        return -1;
    };
    let owner = if owner == -1 {
        None
    } else {
        let Some(owner) = world.get_entity_by_id(owner) else {
            return -1;
        };
        Some(owner.get_entity().entity_uuid)
    };
    let Some(projectile) = prepare(&world, &mod_id, owner, shot) else {
        return -1;
    };
    let id = projectile.get_entity().entity_id;
    if world.spawn_entity(projectile) {
        id
    } else {
        -1
    }
}

unsafe extern "C" fn set_state(raw: abi::EntityRef, state: Str) -> bool {
    if state.ptr.is_null() || !(1..=abi::MAX_PROJECTILE_STATE).contains(&state.len) {
        return false;
    }
    // SAFETY: the entity and state are borrowed for the call.
    let (Some(projectile), bytes) = (unsafe { crate::content::entity(raw) }, unsafe {
        state.bytes()
    }) else {
        return false;
    };
    let base = projectile.get_entity();
    let _mutation = base.checkpoint_mutation();
    if base.is_removed() {
        return false;
    }
    let mut data = crate::lock(base.custom_data());
    let Some(NbtTag::Compound(namespace)) = data.child_tags.get_mut("moddedmc") else {
        return false;
    };
    let Some(NbtTag::Compound(flight)) = namespace.child_tags.get_mut(FLIGHT) else {
        return false;
    };
    let Some(NbtTag::ByteArray(saved)) = flight.child_tags.get_mut("state") else {
        return false;
    };
    if saved.len() == bytes.len() {
        for (saved, new) in saved.iter_mut().zip(bytes) {
            *saved = new.cast_signed();
        }
    } else {
        *saved = bytes.iter().map(|b| b.cast_signed()).collect();
    }
    true
}

unsafe extern "C" fn compare_hand(
    raw: WorldRef,
    mod_id: Str,
    player: abi::EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
    shots: *const abi::StatefulProjectileSpawn,
    count: usize,
) -> bool {
    if shots.is_null() || !(1..=abi::MAX_PROJECTILE_BATCH).contains(&count) {
        return false;
    }
    let Some(mod_id) = registered_mod(mod_id) else {
        return false;
    };
    // SAFETY: the SDK provides a borrowed array of initialized launch descriptors.
    let shots = unsafe { std::slice::from_raw_parts(shots, count) };
    // SAFETY: the handles and saved images remain valid through settlement.
    unsafe {
        crate::journaled_projectiles::launch(
            raw,
            player,
            stack,
            expected,
            crate::player_transactions::LaunchHandEdit::Replace(replacement),
            |world, dimension, owner| {
                let batch = Uuid::new_v4();
                let mut chunk = None;
                shots
                    .iter()
                    .zip(0i32..)
                    .map(|(shot, order)| {
                        let projectile = prepare(world, &mod_id, Some(owner), shot)?;
                        let position = projectile.get_entity().chunk_pos.load();
                        if *chunk.get_or_insert(position) != position {
                            return None;
                        }
                        crate::journaled_projectiles::publication_edit(
                            dimension,
                            projectile.as_ref(),
                            Some((batch, order)),
                        )
                    })
                    .collect()
            },
        )
    }
}

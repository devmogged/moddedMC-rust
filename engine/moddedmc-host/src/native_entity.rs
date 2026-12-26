use std::{
    cell::Cell,
    collections::HashMap,
    ptr,
    sync::{
        Arc, LazyLock, PoisonError, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

use moddedmc_api::abi::{self, Reg, Str, code, native_entity_phase as phase};
use pumpkin_core::{
    entity::{
        Entity, EntityBase, RemovalReason,
        interaction::{InteractionBehavior, InteractionEntity},
        item::ItemEntity,
        player::Player,
    },
    world::World,
};
use pumpkin_data::entity::EntityType;
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use uuid::Uuid;

use crate::{content, lock, native};

const DATA_NAMESPACE: &str = "moddedmc";
const OWNER_KEY: &str = "native_actor";
const PHYSICS_KEY: &str = "native_actor_physics";
const DATA_KEY: &str = "native_actor_data";
const TYPE_KEY: &str = "native_actor_type";
const TERRAIN_CAPTURED: &str = "terrain_captured";

pub fn mark_terrain_capture(actor: &Entity) {
    actor.set_custom_data(DATA_NAMESPACE, TERRAIN_CAPTURED, NbtTag::Byte(1));
}

pub fn is_terrain_capture(record: &NbtCompound) -> bool {
    record.get_string("id") == Some("minecraft:interaction")
        && record
            .get_compound("data")
            .and_then(|data| data.get_compound(DATA_NAMESPACE))
            .is_some_and(|data| data.get_bool(TERRAIN_CAPTURED) == Some(true))
}

pub fn checkpoint_matches(record: &NbtCompound, payload: &[u8]) -> bool {
    let Some(data) = record
        .get_compound("data")
        .and_then(|data| data.get_compound(DATA_NAMESPACE))
    else {
        return false;
    };
    matches!(data.get(OWNER_KEY), Some(NbtTag::String(_)))
        && data.get_byte_array(DATA_KEY).is_some_and(|saved| {
            saved
                .iter()
                .map(|byte| byte.cast_unsigned())
                .eq(payload.iter().copied())
        })
}

#[derive(Clone)]
struct Kind {
    id: u64,
    owner: &'static str,
    callback: abi::NativeEntityCallback,
    hopper: Option<(abi::ActorHopperFn, bool)>,
    use_item: Option<abi::UseMobFn>,
    damage: Option<DamageCallback>,
    item_spawn: Option<ItemSpawn>,
    passenger_seats: Option<abi::NativePassengerSeatsFn>,
    shear: Option<Arc<crate::actor_leashes::ShearCommit>>,
}

pub struct Registration {
    id: u64,
    callback: abi::NativeEntityCallback,
    use_item: Option<abi::UseMobFn>,
    damage: Option<DamageCallback>,
    item_spawn: Option<ItemSpawn>,
    passenger_seats: Option<abi::NativePassengerSeatsFn>,
    named_projectiles: Vec<(String, NamedProjectile)>,
    hopper: Option<(abi::ActorHopperFn, bool)>,
    pub(super) shear: Option<Arc<crate::actor_leashes::ShearCommit>>,
}

#[derive(Clone, Copy)]
struct NamedProjectile {
    kind: u64,
    width: f32,
    height: f32,
    callback: abi::ProjectileFactoryFn,
    summon: Option<abi::ProjectileSummonFn>,
    physical: bool,
}

#[derive(Clone, Copy)]
struct ItemSpawn {
    width: f32,
    height: f32,
    physics: bool,
    callback: abi::NativeActorItemSpawnFn,
}

#[derive(Clone, Copy)]
enum DamageCallback {
    Legacy(abi::NativeEntityDamageFn),
    Details(abi::NativeEntityDamageDetailsFn),
    Region(abi::NativeEntityDamageRegionFn),
}

type KindMap = HashMap<&'static str, Kind>;
static NEXT_KIND: AtomicU64 = AtomicU64::new(1);
static KINDS: LazyLock<RwLock<KindMap>> = LazyLock::new(RwLock::default);
static PROJECTILES: LazyLock<RwLock<HashMap<String, NamedProjectile>>> =
    LazyLock::new(RwLock::default);

pub static NAMED_PROJECTILES: abi::NamedProjectilesV1 = abi::NamedProjectilesV1 {
    size: size_of::<abi::NamedProjectilesV1>(),
    register: stage_named_projectile,
    spawn: spawn_named_projectile,
};

pub static NAMED_PROJECTILE_COMMANDS: abi::NamedProjectilesV2 = abi::NamedProjectilesV2 {
    base: abi::NamedProjectilesV1 {
        size: size_of::<abi::NamedProjectilesV2>(),
        register: stage_named_projectile,
        spawn: spawn_named_projectile,
    },
    on_summon: stage_projectile_summon,
    set_presentation: crate::mob_presentation::set_projectile_presentation,
};

pub static NAMED_ACTORS: abi::NamedProjectilesV3 = abi::NamedProjectilesV3 {
    base: abi::NamedProjectilesV2 {
        base: abi::NamedProjectilesV1 {
            size: size_of::<abi::NamedProjectilesV3>(),
            ..NAMED_PROJECTILES
        },
        ..NAMED_PROJECTILE_COMMANDS
    },
    register_physical: stage_named_physical_actor,
    assign: assign_named_actor,
};

pub static ACTOR_IDENTITY: abi::NativeActorIdentityV1 = abi::NativeActorIdentityV1 {
    size: size_of::<abi::NativeActorIdentityV1>(),
    bind: bind_actor_identity,
};

unsafe extern "C" fn bind_actor_identity(raw: abi::EntityRef, id: Str, physics: bool) -> bool {
    if id.len == 0 || id.len > 256 || id.ptr.is_null() {
        return false;
    }
    // SAFETY: the current actor and ID are borrowed by the caller.
    let (Some(carrier), name) = (
        unsafe { content::entity(raw) }
            .and_then(|base| base.cast_any().downcast_ref::<InteractionEntity>()),
        unsafe { id.str() },
    ) else {
        return false;
    };
    let Some(NbtTag::String(owner)) = carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY)
    else {
        return false;
    };
    let kind = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(owner.as_ref())
        .map(|kind| kind.id);
    if kind.is_none()
        || PROJECTILES
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .map(|factory| factory.kind)
            != kind
        || carrier
            .named_entity_type()
            .is_some_and(|current| current != name)
    {
        return false;
    }
    if carrier.named_entity_type().is_none() {
        carrier.set_named_entity_type(name.to_owned());
        carrier
            .entity
            .set_custom_data(DATA_NAMESPACE, TYPE_KEY, NbtTag::from(name));
    }
    carrier.entity.no_physics.store(!physics, Ordering::Relaxed);
    carrier
        .entity
        .set_custom_data(DATA_NAMESPACE, PHYSICS_KEY, NbtTag::Byte(i8::from(physics)));
    true
}

mod persistent_dismount;

pub static NATIVE_ENTITIES: abi::NativeEntitiesV1TerrainCapture =
    abi::NativeEntitiesV1TerrainCapture {
        base: abi::NativeEntitiesV1PassengerFall {
            base: NATIVE_ENTITIES_PREFIX,
            set_passenger_fall_damage,
        },
        capture_terrain: crate::player_transactions::capture_terrain,
        settle_terrain_loot: crate::player_transactions::settle_terrain_loot,
    };

const NATIVE_ENTITIES_PREFIX: abi::NativeEntitiesV1EmptyHandPrediction =
    abi::NativeEntitiesV1EmptyHandPrediction {
      base: abi::NativeEntitiesV1PassengerSeats {
        base: abi::NativeEntitiesV1PersistentDismount {
            base: abi::NativeEntitiesV1HorizontalVisual {
                base: abi::NativeEntitiesV1PlayerSpawn {
                    base: abi::NativeEntitiesV1DamageRegion {
                        base: abi::NativeEntitiesV1Riding {
                            base: abi::NativeEntitiesV1ItemSpawn {
                                base: abi::NativeEntitiesV1JournaledSpawn {
                                    base: abi::NativeEntitiesV1JournaledData {
                                        base: abi::NativeEntitiesV1DamageDetails {
                                            base: abi::NativeEntitiesV1Combat {
                                                base: abi::NativeEntitiesV1Seats {
                                                    visual: abi::NativeEntitiesV1Visual {
                                                        base: abi::NativeEntitiesV1 {
                                                            size: size_of::<
                                                                abi::NativeEntitiesV1TerrainCapture,
                                                            >(
                                                            ),
                                                            register: stage,
                                                            spawn,
                                                            data,
                                                            set_data,
                                                        },
                                                        player_profile:
                                                            crate::actor_visual::player_profile,
                                                        show_sleeping:
                                                            crate::actor_visual::show_sleeping,
                                                    },
                                                    configure_seats,
                                                    mount_seat,
                                                    passenger_seat,
                                                    switch_seat,
                                                    seat_dismounts,
                                                    clicked_hit,
                                                },
                                                on_damage,
                                            },
                                            on_damage_details,
                                        },
                                        set_data_journaled:
                                            crate::player_transactions::set_actor_data_journaled,
                                    },
                                    spawn_journaled: crate::player_transactions::spawn_journaled,
                                },
                                on_item_spawn,
                            },
                            seat_policies,
                        },
                        on_damage_region,
                    },
                    spawn_player_journaled: crate::player_transactions::spawn_player_journaled,
                },
                show_horizontal: crate::actor_visual::show_horizontal,
            },
            dismount_persistent: persistent_dismount::dismount_persistent,
        },
        on_passenger_seats,
      },
      enable_empty_hand_only: crate::actor_prediction::enable_empty_hand_only,
    };

unsafe extern "C" fn set_passenger_fall_damage(raw: abi::EntityRef, enable: bool) -> bool {
    // SAFETY: the registered actor is borrowed through the call.
    let Some(carrier) = (unsafe { content::entity(raw) }).and_then(seated_carrier) else {
        return false;
    };
    carrier.set_passenger_fall_damage(enable);
    true
}

unsafe extern "C" fn seat_policies(
    raw: abi::EntityRef,
    entries: *const abi::SeatPolicy,
    count: usize,
) -> bool {
    // SAFETY: the actor is borrowed for the call.
    let Some(carrier) = (unsafe { content::entity(raw) }).and_then(seated_carrier) else {
        return false;
    };
    if count > 64 || (count != 0 && entries.is_null()) {
        return false;
    }
    let entries = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller supplies count readable seat policies.
        unsafe { std::slice::from_raw_parts(entries, count) }
    };
    carrier.entity.set_seat_policies(
        entries
            .iter()
            .map(|policy| pumpkin_core::entity::riding_policy::SeatPolicy {
                allowed: policy.allowed,
                rotate: policy.rotate,
                floor_search: policy.floor_search,
                yaw_limit: policy.yaw_limit,
            })
            .collect(),
    )
}

type ClickedHit = Option<(i32, [f64; 3])>;
thread_local! {
    static CLICKED_HIT: Cell<ClickedHit> = const { Cell::new(None) };
}

pub fn with_clicked_hit<R>(
    target: &dyn EntityBase,
    hit: Option<Vector3<f64>>,
    callback: impl FnOnce() -> R,
) -> R {
    struct Reset<'a>(&'a Cell<ClickedHit>, ClickedHit);
    impl Drop for Reset<'_> {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }
    CLICKED_HIT.with(|slot| {
        let hit = hit
            .map(|hit| [hit.x, hit.y, hit.z])
            .filter(|hit| hit.iter().all(|v| v.is_finite()))
            .map(|hit| (target.get_entity().entity_id, hit));
        let _reset = Reset(slot, slot.replace(hit));
        callback()
    })
}

pub fn clicked_hit_for(entity_id: i32) -> Option<[f64; 3]> {
    CLICKED_HIT
        .get()
        .filter(|(id, _)| *id == entity_id)
        .map(|(_, hit)| hit)
}

unsafe extern "C" fn clicked_hit(raw: abi::EntityRef, out: *mut abi::Vec3) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: the entity is borrowed for the callback.
    let Some(carrier) = (unsafe { content::entity(raw) })
        .and_then(|base| base.cast_any().downcast_ref::<InteractionEntity>())
    else {
        return false;
    };
    let Some(hit) = clicked_hit_for(carrier.entity.entity_id) else {
        return false;
    };
    // SAFETY: output is borrowed by the caller.
    unsafe { out.write(abi::Vec3(hit)) };
    true
}

unsafe extern "C" fn configure_seats(
    raw: abi::EntityRef,
    seats: *const abi::Vec3,
    count: usize,
    dismounts: *const abi::Vec3,
    dismount_count: usize,
) -> bool {
    // SAFETY: the entity is borrowed during the callback.
    let Some(carrier) = (unsafe { content::entity(raw) })
        .and_then(|base| base.cast_any().downcast_ref::<InteractionEntity>())
        .filter(|carrier| {
            !carrier.entity.is_removed()
                && matches!(
                    carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY),
                    Some(NbtTag::String(_))
                )
        })
    else {
        return false;
    };
    if count == 0
        || count > 512
        || seats.is_null()
        || dismount_count > 512
        || (dismount_count != 0 && dismounts.is_null())
    {
        return false;
    }
    // SAFETY: the nonempty inputs are borrowed arrays for this call.
    let seats = unsafe { std::slice::from_raw_parts(seats, count) };
    let dismounts = if dismount_count == 0 {
        &[]
    } else {
        // SAFETY: the nonempty array is borrowed for this call.
        unsafe { std::slice::from_raw_parts(dismounts, dismount_count) }
    };
    if !seats
        .iter()
        .chain(dismounts)
        .all(|v| v.0.iter().all(|n| n.is_finite() && n.abs() <= 64.0))
    {
        return false;
    }
    if !carrier.entity.configure_stable_seats(count) {
        return false;
    }
    for (index, offset) in seats.iter().enumerate() {
        carrier.entity.set_custom_seat(index, offset.0);
    }
    carrier
        .entity
        .set_custom_dismount(dismounts.iter().map(|v| v.0).collect());
    carrier.set_passenger_limit(count);
    true
}

fn seated_carrier(base: &dyn EntityBase) -> Option<&InteractionEntity> {
    base.cast_any()
        .downcast_ref::<InteractionEntity>()
        .filter(|carrier| {
            !carrier.entity.is_removed()
                && carrier.forced_passenger_limit().is_some()
                && matches!(
                    carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY),
                    Some(NbtTag::String(_))
                )
        })
}

unsafe extern "C" fn mount_seat(
    raw: abi::EntityRef,
    rider: abi::EntityRef,
    seat: usize,
    force: bool,
) -> bool {
    // SAFETY: both handles are borrowed by the callback.
    let (Some(carrier), Some(rider)) = (
        (unsafe { content::entity(raw) }).and_then(seated_carrier),
        unsafe { content::entity(rider) },
    ) else {
        return false;
    };
    if !Arc::ptr_eq(
        &carrier.entity.world.load(),
        &rider.get_entity().world.load(),
    ) {
        return false;
    }
    crate::entities::start_riding_in_seat(rider, carrier.entity.entity_id, force, Some(seat))
}

unsafe extern "C" fn passenger_seat(raw: abi::EntityRef, rider: i32) -> i32 {
    // SAFETY: the entity is borrowed during the callback.
    (unsafe { content::entity(raw) })
        .and_then(seated_carrier)
        .and_then(|carrier| carrier.entity.passenger_seat(rider))
        .and_then(|seat| i32::try_from(seat).ok())
        .unwrap_or(-1)
}

unsafe extern "C" fn switch_seat(raw: abi::EntityRef, rider: i32, seat: usize) -> bool {
    // SAFETY: the entity is borrowed for the callback.
    let Some(carrier) = (unsafe { content::entity(raw) }).and_then(seated_carrier) else {
        return false;
    };
    carrier.entity.switch_passenger_seat(carrier, rider, seat)
}

unsafe extern "C" fn seat_dismounts(
    raw: abi::EntityRef,
    offsets: *const abi::Vec3,
    count: usize,
) -> bool {
    // SAFETY: the entity is borrowed for the callback.
    let Some(carrier) = (unsafe { content::entity(raw) }).and_then(seated_carrier) else {
        return false;
    };
    if count > 512 || (count != 0 && offsets.is_null()) {
        return false;
    }
    let offsets = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller borrows the nonempty array through the call.
        unsafe { std::slice::from_raw_parts(offsets, count) }
    };
    if !offsets
        .iter()
        .all(|v| v.0.iter().all(|n| n.is_finite() && n.abs() <= 64.0))
    {
        return false;
    }
    carrier
        .entity
        .set_stable_seat_dismounts(offsets.iter().map(|v| v.0).collect())
}

unsafe extern "C" fn stage(reg: Reg, callback: abi::NativeEntityCallback, out: *mut u64) -> i32 {
    if out.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration argument is borrowed by the active register callback.
    let staging = unsafe { native::staging(reg) };
    if staging.native_actor.is_some() {
        return code::DUPLICATE_ID;
    }
    let id = NEXT_KIND.fetch_add(1, Ordering::Relaxed);
    staging.native_actor = Some(Registration {
        id,
        callback,
        use_item: None,
        damage: None,
        item_spawn: None,
        passenger_seats: None,
        named_projectiles: Vec::new(),
        hopper: None,
        shear: None,
    });
    // SAFETY: the registration borrows the output for this call.
    unsafe { out.write(id) };
    code::OK
}

pub fn register(owner: &'static str, binding: Option<Registration>) {
    if let Some(Registration {
        id,
        callback,
        use_item,
        damage,
        item_spawn,
        passenger_seats,
        named_projectiles,
        hopper,
        shear,
    }) = binding
    {
        KINDS
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                owner,
                Kind {
                    id,
                    owner,
                    callback,
                    hopper,
                    use_item,
                    damage,
                    item_spawn,
                    passenger_seats,
                    shear,
                },
            );
        if hopper.is_some() {
            let _ = pumpkin_core::block::entities::hopper::install_actor_transfer(
                crate::containers::actor_hopper::move_item,
            );
        }
        if item_spawn.is_some() {
            let _ = pumpkin_core::world::install_item_spawn_replacement(replace_item_spawn);
        }
        for (name, factory) in named_projectiles {
            if pumpkin_core::entity::named_entity::register(&name, create_named_projectile) {
                PROJECTILES
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(name, factory);
            } else {
                tracing::error!("moddedmc: duplicate named projectile {name}");
            }
        }
    }
}

fn valid_projectile_name(name: &str) -> bool {
    let Some((namespace, path)) = name.split_once(':') else {
        return false;
    };
    !namespace.is_empty()
        && namespace != "minecraft"
        && !path.is_empty()
        && pumpkin_util::identifier::Identifier::new(namespace.to_owned(), path.to_owned()).is_ok()
}

// Mob and actor factories share the command registry, including within a single mod.
pub fn name_taken(staging: &crate::Staging<'_>, name: &str) -> bool {
    crate::mobs::staged_mob(&staging.mobs, name)
        || staging
            .native_actor
            .as_ref()
            .is_some_and(|actor| actor.named_projectiles.iter().any(|(id, _)| id == name))
        || pumpkin_core::command::argument_types::resource::named_entity_type(name).is_some()
}

unsafe extern "C" fn stage_named_projectile(
    reg: Reg,
    name: Str,
    width: f32,
    height: f32,
    callback: abi::ProjectileFactoryFn,
) -> i32 {
    // SAFETY: the registration and name are borrowed for this call.
    unsafe { stage_named_actor(reg, name, width, height, callback, false) }
}

unsafe extern "C" fn stage_named_physical_actor(
    reg: Reg,
    name: Str,
    width: f32,
    height: f32,
    callback: abi::ProjectileFactoryFn,
) -> i32 {
    // SAFETY: the registration and name are borrowed for this call.
    unsafe { stage_named_actor(reg, name, width, height, callback, true) }
}

unsafe fn stage_named_actor(
    reg: Reg,
    name: Str,
    width: f32,
    height: f32,
    callback: abi::ProjectileFactoryFn,
    physical: bool,
) -> i32 {
    if name.len == 0
        || name.len > 256
        || name.ptr.is_null()
        || !(0.001..=16.0).contains(&width)
        || !(0.001..=16.0).contains(&height)
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the name and registration are borrowed through the call.
    let name = unsafe { name.str() };
    // SAFETY: the registration is borrowed through the call.
    let staging = unsafe { native::staging(reg) };
    if !valid_projectile_name(name) {
        return code::INVALID_DEFINITION;
    }
    if name_taken(staging, name) {
        return code::DUPLICATE_ID;
    }
    let Some(actor) = staging.native_actor.as_mut() else {
        return code::INVALID_DEFINITION;
    };
    actor.named_projectiles.push((
        name.to_owned(),
        NamedProjectile {
            kind: actor.id,
            width,
            height,
            callback,
            summon: None,
            physical,
        },
    ));
    code::OK
}

unsafe extern "C" fn stage_projectile_summon(
    reg: Reg,
    name: Str,
    callback: abi::ProjectileSummonFn,
) -> i32 {
    if name.len == 0 || name.len > 256 || name.ptr.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration and name are borrowed through the call.
    let (staging, name) = unsafe { (native::staging(reg), name.str()) };
    let Some((_, factory)) = staging.native_actor.as_mut().and_then(|actor| {
        actor
            .named_projectiles
            .iter_mut()
            .find(|(id, _)| id == name)
    }) else {
        return code::INVALID_DEFINITION;
    };
    if factory.summon.is_some() {
        return code::DUPLICATE_ID;
    }
    factory.summon = Some(callback);
    code::OK
}

fn prepare_named_projectile(
    settings: &abi::NamedProjectileSpawn,
    nbt: Option<&NbtCompound>,
) -> Option<(Arc<World>, Arc<InteractionEntity>)> {
    if settings.kind.len == 0
        || settings.kind.len > 256
        || settings.kind.ptr.is_null()
        || settings.data.len > abi::MAX_ENTITY_DATA_BYTES
        || (settings.data.len != 0 && settings.data.ptr.is_null())
        || settings.uuid == [0; 16]
        || !settings.position.0.iter().all(|v| v.is_finite())
    {
        return None;
    }
    // SAFETY: caller borrows readable settings and name for this call.
    let name = unsafe { settings.kind.str() };
    let factory = PROJECTILES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(name)
        .copied()?;
    let mut output = ItemSpawnPayload::default();
    let data = if settings.data.len == 0 {
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: collect_item_spawn_payload,
        };
        let accepted = if let (Some(callback), Some(nbt)) = (factory.summon, nbt) {
            let encoded = Nbt::from(nbt.clone()).write_canonical();
            if encoded.len() > abi::MAX_ENTITY_DATA_BYTES {
                return None;
            }
            let context = abi::ProjectileSummon {
                position: settings.position,
                motion: abi::Vec3(summon_motion(nbt)),
                nbt: Str::new(&encoded),
                nbt_context: ptr::from_ref(nbt).cast(),
                number: summon_number,
                uuid: summon_uuid,
            };
            // SAFETY: the name, NBT context and sink are borrowed for the call.
            unsafe { callback(settings.kind, &raw const context, sink) }
        } else {
            // SAFETY: the name and sink are borrowed for the synchronous call.
            unsafe { (factory.callback)(settings.kind, settings.position, sink) }
        };
        if !accepted || output.invalid {
            return None;
        }
        Str::new(output.bytes.as_deref()?)
    } else {
        settings.data
    };
    let (world, carrier) = prepare_spawn(&abi::NativeEntitySpawn {
        world: settings.world,
        kind: factory.kind,
        uuid: settings.uuid,
        position: settings.position,
        width: factory.width,
        height: factory.height,
        physics: factory.physical,
        data,
    })?;
    set_carrier_name(&carrier, name);
    if let Some(nbt) = nbt {
        apply_summon_nbt(&carrier, nbt);
    }
    Some((world, carrier))
}

fn set_carrier_name(carrier: &InteractionEntity, name: &str) {
    carrier.set_named_entity_type(name.to_owned());
    carrier
        .entity
        .set_custom_data(DATA_NAMESPACE, TYPE_KEY, NbtTag::from(name));
}

unsafe extern "C" fn assign_named_actor(raw: abi::EntityRef, name: Str) -> bool {
    if name.len == 0 || name.len > 256 || name.ptr.is_null() {
        return false;
    }
    // SAFETY: actor and name are borrowed for this call.
    let (entity, name) = unsafe { (content::entity(raw), name.str()) };
    let Some(carrier) =
        entity.and_then(|entity| entity.cast_any().downcast_ref::<InteractionEntity>())
    else {
        return false;
    };
    if let Some(existing) = carrier.named_entity_type() {
        return existing == name;
    }
    let Some(NbtTag::String(owner)) = carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY)
    else {
        return false;
    };
    let Some(kind) = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(owner.as_ref())
        .map(|kind| kind.id)
    else {
        return false;
    };
    let physical = !carrier.entity.no_physics.load(Ordering::Relaxed);
    if !PROJECTILES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(name)
        .is_some_and(|factory| factory.kind == kind && factory.physical == physical)
    {
        return false;
    }
    set_carrier_name(carrier, name);
    // Existing saves can receive their release name from the LOADED callback,
    // after the initial presentation publication. Publish that identity too.
    crate::mob_presentation::publish_projectile(carrier);
    true
}

unsafe extern "C" fn spawn_named_projectile(settings: *const abi::NamedProjectileSpawn) -> bool {
    // SAFETY: settings are borrowed for the call.
    let Some(settings) = (unsafe { settings.as_ref() }) else {
        return false;
    };
    let Some((world, carrier)) = prepare_named_projectile(settings, None) else {
        return false;
    };
    world.spawn_entity(carrier)
}

fn create_named_projectile(
    name: &str,
    world: &Arc<World>,
    position: Vector3<f64>,
    nbt: Option<&NbtCompound>,
) -> Option<Arc<dyn EntityBase>> {
    let uuid = nbt
        .and_then(|data| data.get_uuid("UUID"))
        .unwrap_or_else(Uuid::new_v4);
    let (_, carrier) = prepare_named_projectile(
        &abi::NamedProjectileSpawn {
            world: Arc::as_ptr(world).cast(),
            kind: Str::new(name.as_bytes()),
            uuid: *uuid.as_bytes(),
            position: abi::Vec3([position.x, position.y, position.z]),
            data: Str::EMPTY,
        },
        nbt,
    )?;
    Some(carrier)
}

fn summon_motion(nbt: &NbtCompound) -> [f64; 3] {
    let Some(motion) = nbt.get_list("Motion").filter(|motion| motion.len() >= 3) else {
        return [0.; 3];
    };
    std::array::from_fn(|axis| {
        motion[axis]
            .extract_double()
            .filter(|v| (-10.0..=10.0).contains(v))
            .unwrap_or(0.)
    })
}

unsafe extern "C" fn summon_number(raw: *const std::ffi::c_void, key: Str, out: *mut f64) -> bool {
    if key.len > 256 || key.ptr.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: the factory receives this context and borrows the key/output for the call.
    let (nbt, key) = unsafe { (&*raw.cast::<NbtCompound>(), key.str()) };
    let Some(value) = nbt.get_numeric_double(key).filter(|v| v.is_finite()) else {
        return false;
    };
    // SAFETY: the caller supplied a writable output.
    unsafe { out.write(value) };
    true
}

unsafe extern "C" fn summon_uuid(
    raw: *const std::ffi::c_void,
    key: Str,
    out: *mut [u8; 16],
) -> bool {
    if key.len > 256 || key.ptr.is_null() || out.is_null() {
        return false;
    }
    // SAFETY: the factory receives this context and borrows the key/output for the call.
    let (nbt, key) = unsafe { (&*raw.cast::<NbtCompound>(), key.str()) };
    let Some(value) = nbt.get_uuid(key) else {
        return false;
    };
    // SAFETY: the caller supplied a writable output.
    unsafe { out.write(*value.as_bytes()) };
    true
}

fn apply_summon_nbt(carrier: &InteractionEntity, incoming: &NbtCompound) {
    let mut data = NbtCompound::new();
    carrier.entity.write_nbt(&mut data);
    // Placement and the actor's reserved custom data come from the registered
    // factory. Only copy public entity fields into the carrier.
    for name in [
        "Rotation",
        "Fire",
        "OnGround",
        "fall_distance",
        "Air",
        "Invulnerable",
        "PortalCooldown",
        "CustomName",
        "CustomNameVisible",
        "Silent",
        "NoGravity",
        "Glowing",
        "TicksFrozen",
        "HasVisualFire",
        "Tags",
    ] {
        if let Some(value) = incoming.get(name) {
            data.put(name, value.clone());
        }
    }
    if incoming.get("fall_distance").is_none()
        && let Some(distance) = incoming.get("FallDistance")
    {
        data.put("fall_distance", distance.clone());
    }
    data.put_list(
        "Motion",
        summon_motion(incoming)
            .into_iter()
            .map(NbtTag::from)
            .collect(),
    );
    carrier.entity.read_nbt_non_mut(&data);
}

unsafe extern "C" fn on_item_spawn(
    reg: Reg,
    width: f32,
    height: f32,
    physics: bool,
    callback: abi::NativeActorItemSpawnFn,
) -> i32 {
    if !(0.001..=16.0).contains(&width) || !(0.001..=16.0).contains(&height) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: reg is the active registration.
    let Some(actor) = (unsafe { native::staging(reg) }).native_actor.as_mut() else {
        return code::INVALID_DEFINITION;
    };
    if actor.item_spawn.is_some() {
        return code::DUPLICATE_ID;
    }
    actor.item_spawn = Some(ItemSpawn {
        width,
        height,
        physics,
        callback,
    });
    code::OK
}

#[derive(Default)]
struct ItemSpawnPayload {
    bytes: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect_item_spawn_payload(ctx: *mut std::ffi::c_void, key: u64, value: Str) {
    // SAFETY: the host owns the sink context for the synchronous callback.
    let output = unsafe { &mut *ctx.cast::<ItemSpawnPayload>() };
    if output.invalid
        || output.bytes.is_some()
        || key != 0
        || value.len == 0
        || value.len > abi::MAX_ENTITY_DATA_BYTES
        || value.ptr.is_null()
    {
        output.invalid = true;
        return;
    }
    // SAFETY: the callback borrows readable payload bytes until put returns.
    output.bytes = Some(unsafe { value.bytes() }.to_vec());
}

fn replace_item_spawn(item: &ItemEntity) -> Option<Arc<dyn EntityBase>> {
    let (kind, plan, bytes) = {
        let stack = lock(item.get_item_stack());
        if stack.is_empty() {
            return None;
        }
        let (owner, _) = stack.item.registry_key.split_once(':')?;
        let kind = KINDS
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(owner)
            .cloned()?;
        let plan = kind.item_spawn?;
        let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
        if bytes.len() > abi::MAX_STACK_BYTES {
            return None;
        }
        (kind, plan, bytes)
    };
    let mut output = ItemSpawnPayload::default();
    let sink = abi::Sink {
        ctx: (&raw mut output).cast(),
        put: collect_item_spawn_payload,
    };
    // SAFETY: the stack bytes and sink are borrowed until the callback returns.
    if !unsafe { (plan.callback)(Str::new(&bytes), sink) } || output.invalid {
        return None;
    }
    let data = output.bytes?;
    let entity = item.get_entity();
    let world = entity.world.load();
    let position = entity.pos.load();
    let settings = abi::NativeEntitySpawn {
        world: Arc::as_ptr(&world).cast(),
        kind: kind.id,
        uuid: *entity.entity_uuid.as_bytes(),
        position: abi::Vec3([position.x, position.y, position.z]),
        width: plan.width,
        height: plan.height,
        physics: plan.physics,
        data: Str::new(&data),
    };
    let (_, actor) = prepare_spawn_with_id(&settings, Some(entity.entity_id))?;
    actor.entity.set_velocity(entity.velocity.load());
    if entity.has_glowing_tag.load(Ordering::Relaxed) {
        actor.entity.set_glowing(true);
    }
    Some(actor)
}

pub unsafe extern "C" fn on_use_actor(reg: Reg, callback: abi::UseMobFn) -> i32 {
    // SAFETY: reg is the active registration.
    let Some(actor) = (unsafe { native::staging(reg) }).native_actor.as_mut() else {
        return code::INVALID_DEFINITION;
    };
    if actor.use_item.is_some() {
        return code::DUPLICATE_ID;
    }
    actor.use_item = Some(callback);
    code::OK
}

unsafe extern "C" fn on_damage(reg: Reg, callback: abi::NativeEntityDamageFn) -> i32 {
    // SAFETY: registration is borrowed from the current registration callback.
    unsafe { register_damage(reg, DamageCallback::Legacy(callback)) }
}

unsafe extern "C" fn on_damage_details(
    reg: Reg,
    callback: abi::NativeEntityDamageDetailsFn,
) -> i32 {
    // SAFETY: registration is borrowed from the current registration callback.
    unsafe { register_damage(reg, DamageCallback::Details(callback)) }
}

unsafe extern "C" fn on_damage_region(reg: Reg, callback: abi::NativeEntityDamageRegionFn) -> i32 {
    // SAFETY: registration is borrowed from the current registration callback.
    unsafe { register_damage(reg, DamageCallback::Region(callback)) }
}

unsafe extern "C" fn on_passenger_seats(reg: Reg, callback: abi::NativePassengerSeatsFn) -> i32 {
    // SAFETY: reg is the current registration.
    let Some(actor) = (unsafe { native::staging(reg) }).native_actor.as_mut() else {
        return code::INVALID_DEFINITION;
    };
    if actor.passenger_seats.is_some() {
        return code::DUPLICATE_ID;
    }
    actor.passenger_seats = Some(callback);
    code::OK
}

const unsafe fn register_damage(reg: Reg, callback: DamageCallback) -> i32 {
    // SAFETY: reg is the active registration.
    let Some(actor) = (unsafe { native::staging(reg) }).native_actor.as_mut() else {
        return code::INVALID_DEFINITION;
    };
    if actor.damage.is_some() {
        return code::DUPLICATE_ID;
    }
    actor.damage = Some(callback);
    code::OK
}

pub fn projectile_carrier(entity: &dyn EntityBase) -> Option<&InteractionEntity> {
    let carrier = entity.cast_any().downcast_ref::<InteractionEntity>()?;
    if !carrier.entity.no_physics.load(Ordering::Relaxed)
        || !carrier.entity.is_alive()
        || !matches!(
            carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY),
            Some(NbtTag::String(_))
        )
    {
        return None;
    }
    Some(carrier)
}

pub fn damageable(entity: &dyn EntityBase) -> bool {
    entity.cast_any().is::<InteractionEntity>() && entity.can_be_hit_by_projectile()
}

pub unsafe extern "C" fn stage_hopper(reg: Reg, callback: abi::ActorHopperFn) -> i32 {
    // SAFETY: the registry is borrowed for the registration callback.
    unsafe { stage_automation(reg, callback, false) }
}

pub unsafe extern "C" fn stage_hopper_v2(reg: Reg, callback: abi::ActorHopperFn) -> i32 {
    // SAFETY: the registry is borrowed for the registration callback.
    unsafe { stage_automation(reg, callback, true) }
}

unsafe fn stage_automation(reg: Reg, callback: abi::ActorHopperFn, extended: bool) -> i32 {
    // SAFETY: the registry is borrowed for the registration callback.
    let Some(registration) = (unsafe { native::staging(reg) }).native_actor.as_mut() else {
        return code::INVALID_DEFINITION;
    };
    if registration.hopper.is_some() {
        return code::DUPLICATE_ID;
    }
    registration.hopper = Some((callback, extended));
    code::OK
}

pub fn hopper_callback(entity: &dyn EntityBase, extended: bool) -> Option<abi::ActorHopperFn> {
    let carrier = entity.cast_any().downcast_ref::<InteractionEntity>()?;
    if !carrier.entity.is_alive() {
        return None;
    }
    let NbtTag::String(owner) = carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY)? else {
        return None;
    };
    let (callback, allows_extended) = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(owner.as_ref())?
        .hopper?;
    (!extended || allows_extended).then_some(callback)
}

pub fn payload_matches(entity: &Entity, expected: &[u8]) -> bool {
    let Some(NbtTag::ByteArray(data)) = entity.get_custom_data(DATA_NAMESPACE, DATA_KEY) else {
        return false;
    };
    data.iter()
        .map(|byte| byte.cast_unsigned())
        .eq(expected.iter().copied())
}

pub fn use_callback(entity: &dyn EntityBase) -> Option<abi::UseMobFn> {
    let carrier = entity.cast_any().downcast_ref::<InteractionEntity>()?;
    if carrier.entity.is_removed() {
        return None;
    }
    let NbtTag::String(owner) = carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY)? else {
        return None;
    };
    KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(owner.as_ref())?
        .use_item
}

pub fn commit_sheared_leash(data: &mut NbtCompound, holder: &Entity) -> bool {
    let Some(NbtTag::String(owner)) = data
        .get_compound(DATA_NAMESPACE)
        .and_then(|tag| tag.get(OWNER_KEY))
    else {
        return true;
    };
    let Ok(kinds) = KINDS.try_read() else {
        return false;
    };
    let shear = kinds
        .get(owner.as_ref())
        .and_then(|kind| kind.shear.clone());
    drop(kinds);
    shear.is_none_or(|shear| shear.apply(data, holder))
}

pub fn attach(entity: &Arc<dyn EntityBase>) {
    if entity.get_entity().entity_type.id != EntityType::INTERACTION.id {
        return;
    }
    let Some(carrier) = entity.cast_any().downcast_ref::<InteractionEntity>() else {
        return;
    };
    let Some(NbtTag::String(owner)) = carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY)
    else {
        return;
    };
    let Some(kind) = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(owner.as_ref())
        .cloned()
    else {
        return;
    };
    let physics = matches!(
        carrier.entity.get_custom_data(DATA_NAMESPACE, PHYSICS_KEY),
        Some(NbtTag::Byte(1))
    );
    carrier.entity.no_physics.store(!physics, Ordering::Relaxed);
    if carrier.named_entity_type().is_none()
        && let Some(NbtTag::String(name)) = carrier.entity.get_custom_data(DATA_NAMESPACE, TYPE_KEY)
        && PROJECTILES
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name.as_ref())
            .is_some_and(|factory| factory.kind == kind.id)
    {
        carrier.set_named_entity_type(name.to_string());
    }
    carrier.attach(Arc::new(kind));
}

impl Kind {
    fn send(
        &self,
        world: &World,
        carrier: &InteractionEntity,
        player: Option<&Player>,
        phase: u8,
    ) -> bool {
        let base: &dyn EntityBase = carrier;
        let context = abi::NativeEntityContext {
            world: ptr::from_ref(world).cast(),
            entity: ptr::from_ref(&base).cast(),
            player: abi::PlayerRef(player.map_or(ptr::null(), |p| ptr::from_ref(p).cast())),
            uuid: *carrier.entity.entity_uuid.as_bytes(),
            phase,
        };
        // SAFETY: the entity, world and optional player are borrowed for this synchronous event.
        unsafe { (self.callback)(&raw const context) }
    }
}

impl InteractionBehavior for Kind {
    fn passenger_seats(&self, carrier: &InteractionEntity, rider: &dyn EntityBase) -> Option<u64> {
        let callback = self.passenger_seats?;
        let world = carrier.entity.world.load();
        let actor: &dyn EntityBase = carrier;
        // SAFETY: the world and both entities are borrowed through the callback.
        Some(unsafe {
            callback(
                Arc::as_ptr(&world).cast(),
                ptr::from_ref(&actor).cast(),
                ptr::from_ref(&rider).cast(),
            )
        })
    }

    fn accepts_damage(&self) -> bool {
        self.damage.is_some()
    }

    fn damage_region(
        &self,
        carrier: &InteractionEntity,
        amount: f32,
        damage_type: pumpkin_data::damage::DamageType,
        position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        cause: Option<&dyn EntityBase>,
        region: Option<usize>,
    ) -> bool {
        let Some(callback) = self.damage else {
            return false;
        };
        let world = carrier.entity.world.load();
        let actor: &dyn EntityBase = carrier;
        let position = position.map(|pos| abi::Vec3([pos.x, pos.y, pos.z]));
        let event = abi::NativeEntityDamage {
            world: Arc::as_ptr(&world).cast(),
            entity: ptr::from_ref(&actor).cast(),
            source: source
                .as_ref()
                .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast()),
            cause: cause
                .as_ref()
                .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast()),
            position: position.as_ref().map_or(ptr::null(), ptr::from_ref),
            amount,
            message_id: Str::new(damage_type.message_id.as_bytes()),
        };
        match callback {
            // SAFETY: all borrowed handles and the position remain live until the callback returns.
            DamageCallback::Legacy(callback) => unsafe { callback(&raw const event) },
            DamageCallback::Details(_) | DamageCallback::Region(_) => {
                let key = world.server.upgrade().map_or_else(
                    || pumpkin_data::data_component_impl::IDSetContent::to_string(&damage_type),
                    |server| crate::mob_ai::damage_type_name(&server, &damage_type),
                );
                let details = abi::NativeEntityDamageDetails {
                    base: event,
                    registry_key: Str::new(key.as_bytes()),
                    actor_tick: carrier.entity.tick_count.load(Ordering::Relaxed),
                };
                match callback {
                    // SAFETY: all event fields, including the key, live through this synchronous call.
                    DamageCallback::Details(callback) => unsafe { callback(&raw const details) },
                    DamageCallback::Region(callback) => {
                        let event = abi::NativeEntityDamageRegion {
                            base: details,
                            region: region
                                .and_then(|index| i32::try_from(index).ok())
                                .unwrap_or(-1),
                        };
                        // SAFETY: the extended event and all borrowed fields live through the call.
                        unsafe { callback(&raw const event) }
                    }
                    // SAFETY: details.base borrows the same live handles as event above.
                    DamageCallback::Legacy(callback) => unsafe {
                        callback(&raw const details.base)
                    },
                }
            }
        }
    }

    fn loaded(&self, carrier: &InteractionEntity) {
        if carrier.named_entity_type().is_some() {
            crate::mob_presentation::publish_projectile(carrier);
        }
        self.send(&carrier.entity.world.load(), carrier, None, phase::LOADED);
    }

    fn tick(&self, carrier: &InteractionEntity) {
        if !carrier.entity.is_removed() {
            self.send(&carrier.entity.world.load(), carrier, None, phase::TICK);
            crate::actor_visual::follow(&carrier.entity);
        }
    }

    fn interact(&self, carrier: &InteractionEntity, player: &Player) -> bool {
        self.interact_at(carrier, player, None)
    }

    fn interact_at(
        &self,
        carrier: &InteractionEntity,
        player: &Player,
        hit: Option<Vector3<f64>>,
    ) -> bool {
        !carrier.entity.is_removed()
            && with_clicked_hit(carrier, hit, || {
                self.send(
                    &carrier.entity.world.load(),
                    carrier,
                    Some(player),
                    phase::USED,
                )
            })
    }

    fn removed(&self, carrier: &InteractionEntity, reason: RemovalReason) {
        crate::actor_visual::remove(&carrier.entity);
        let phase = if reason.should_destroy() {
            phase::REMOVED
        } else {
            phase::UNLOADED
        };
        self.send(&carrier.entity.world.load(), carrier, None, phase);
    }
}

unsafe extern "C" fn spawn(settings: *const abi::NativeEntitySpawn) -> bool {
    // SAFETY: the caller borrows its spawn settings for the call.
    let Some(settings) = (unsafe { settings.as_ref() }) else {
        return false;
    };
    let Some((world, carrier)) = prepare_spawn(settings) else {
        return false;
    };
    world.spawn_entity(carrier)
}


/// Owner of this exact live, registered named actor and its matching factory.
pub fn named_actor_owner(entity: &dyn EntityBase) -> Option<&'static str> {
    let carrier = entity.cast_any().downcast_ref::<InteractionEntity>()?;
    if carrier.entity.is_removed() {
        return None;
    }
    let name = carrier.named_entity_type()?;
    let NbtTag::String(saved_owner) = carrier.entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY)?
    else {
        return None;
    };
    let (kind, owner) = {
        let kinds = KINDS.read().unwrap_or_else(PoisonError::into_inner);
        let kind = kinds.get(saved_owner.as_ref())?;
        (kind.id, kind.owner)
    };
    let physical = !carrier.entity.no_physics.load(Ordering::Relaxed);
    PROJECTILES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(name)
        .is_some_and(|factory| factory.kind == kind && factory.physical == physical)
        .then_some(owner)
}

pub fn kind_owner(id: u64) -> Option<&'static str> {
    KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .find(|kind| kind.id == id)
        .map(|kind| kind.owner)
}

pub fn prepare_spawn(
    settings: &abi::NativeEntitySpawn,
) -> Option<(Arc<World>, Arc<InteractionEntity>)> {
    prepare_spawn_with_id(settings, None)
}

fn prepare_spawn_with_id(
    settings: &abi::NativeEntitySpawn,
    entity_id: Option<i32>,
) -> Option<(Arc<World>, Arc<InteractionEntity>)> {
    let id = Uuid::from_bytes(settings.uuid);
    let [x, y, z] = settings.position.0;
    let position = Vector3::new(x, y, z);
    if id.is_nil()
        || ![x, y, z].iter().all(|number| number.is_finite())
        || !(0.001..=16.0).contains(&settings.width)
        || !(0.001..=16.0).contains(&settings.height)
        || settings.data.len > abi::MAX_ENTITY_DATA_BYTES
        || (settings.data.len != 0 && settings.data.ptr.is_null())
    {
        return None;
    }
    // SAFETY: the world handle is borrowed during the spawn call.
    let world = (unsafe { content::world(settings.world) }).and_then(content::shared)?;
    let kind = KINDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .find(|kind| kind.id == settings.kind)
        .cloned()?;
    if !world
        .level
        .is_chunk_loaded(&BlockPos::floored_v(position).chunk_position())
    {
        return None;
    }
    let entity = entity_id.map_or_else(
        || Entity::from_uuid(id, world.clone(), position, &EntityType::INTERACTION),
        |entity_id| {
            Entity::from_uuid_with_id(
                entity_id,
                id,
                world.clone(),
                position,
                &EntityType::INTERACTION,
            )
        },
    );
    let carrier = InteractionEntity::new(entity);
    carrier.set_width(settings.width);
    carrier.set_height(settings.height);
    carrier
        .entity
        .set_custom_data(DATA_NAMESPACE, OWNER_KEY, NbtTag::from(kind.owner));
    carrier.entity.set_custom_data(
        DATA_NAMESPACE,
        PHYSICS_KEY,
        NbtTag::Byte(i8::from(settings.physics)),
    );
    // SAFETY: the actor payload is borrowed during the spawn call.
    store_data(&carrier.entity, unsafe { settings.data.bytes() });
    Some((world, carrier))
}

fn store_data(carrier: &Entity, data: &[u8]) {
    carrier.set_custom_data(
        DATA_NAMESPACE,
        DATA_KEY,
        NbtTag::ByteArray(data.iter().map(|&byte| byte.cast_signed()).collect()),
    );
}

unsafe extern "C" fn data(raw: abi::EntityRef, out: abi::Sink) -> bool {
    // SAFETY: the entity is borrowed by the current callback.
    let Some(carrier) = (unsafe { content::entity(raw) })
        .filter(|entity| entity.cast_any().is::<InteractionEntity>())
        .map(EntityBase::get_entity)
    else {
        return false;
    };
    let Some(NbtTag::ByteArray(data)) = carrier.get_custom_data(DATA_NAMESPACE, DATA_KEY) else {
        return false;
    };
    let bytes: Vec<u8> = data.iter().map(|&byte| byte.cast_unsigned()).collect();
    // SAFETY: the caller borrows the sink and the bytes are available until put returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn set_data(raw: abi::EntityRef, data: Str) -> bool {
    if data.len > abi::MAX_ENTITY_DATA_BYTES {
        return false;
    }
    // SAFETY: the entity is borrowed by the current callback.
    let Some(carrier) = (unsafe { content::entity(raw) })
        .filter(|entity| entity.cast_any().is::<InteractionEntity>())
        .map(EntityBase::get_entity)
        .filter(|entity| {
            !entity.is_removed()
                && matches!(
                    entity.get_custom_data(DATA_NAMESPACE, OWNER_KEY),
                    Some(NbtTag::String(_))
                )
        })
    else {
        return false;
    };
    // SAFETY: the data bytes are borrowed through this call and are copied by store_data.
    store_data(carrier, unsafe { data.bytes() });
    true
}

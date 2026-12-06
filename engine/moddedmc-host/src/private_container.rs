//! Dispatch the native engine's immutable private container sources to their owner.
use std::{
    collections::BTreeMap,
    ptr,
    sync::{Arc, Mutex, OnceLock},
};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::entity::{
    EntityBase,
    decoration::item_frame::ItemFrameEntity,
    player::Player,
    private_container::{self, Source},
    vehicle::minecart::{AbstractMinecart, MinecartType},
};
use pumpkin_data::damage::DamageType;
use pumpkin_nbt::{Nbt, compound::NbtCompound};

type Providers = BTreeMap<&'static str, abi::PrivateContainerCallback>;
static PENDING: Mutex<Providers> = Mutex::new(BTreeMap::new());
static PROVIDERS: OnceLock<Providers> = OnceLock::new();

pub static TABLE: abi::PrivateContainersV1Lifecycle = abi::PrivateContainersV1Lifecycle {
    base: abi::PrivateContainersV1Spawn {
        base: abi::PrivateContainersV1 {
            size: size_of::<abi::PrivateContainersV1Lifecycle>(),
            register,
            inspect,
            claim_drops,
        },
        spawn_cart,
    },
    settle_cart,
};

unsafe extern "C" fn spawn_cart(
    raw: abi::WorldRef,
    pos: abi::Pos,
    yaw: f32,
    owner: Str,
    table: Str,
    seed: i64,
) -> bool {
    if !(1..=256).contains(&table.len) || !(1..=128).contains(&owner.len) || !yaw.is_finite() {
        return false;
    }
    // SAFETY: the world and resource identifiers are borrowed for the call.
    let (world, owner, table) = unsafe { (crate::content::world(raw), owner.str(), table.str()) };
    let Some(world) = world.and_then(crate::content::shared) else {
        return false;
    };
    if !PROVIDERS
        .get()
        .is_some_and(|registered| registered.contains_key(owner))
        || world
            .get_block_state_id_if_loaded(&crate::content::block_pos(pos))
            .is_none()
        || !crate::valid_resource_id(table)
        || world.get_loot_table(table).is_none()
    {
        return false;
    }
    let position = crate::content::block_pos(pos).to_f64()
        + pumpkin_util::math::vector3::Vector3::new(0.5, 0.5, 0.5);
    let cart = AbstractMinecart::new(world.clone(), position, MinecartType::Chest);
    cart.get_entity().yaw.store(yaw);
    let mut data = NbtCompound::new();
    data.put_string("LootTable", table.to_owned());
    data.put_long("LootTableSeed", seed);
    cart.read_custom_nbt(&data);
    cart.reserve_private_source(&(table.to_owned(), seed), owner)
        && world.spawn_entity(Arc::new(cart))
}

unsafe extern "C" fn register(reg: Reg, callback: abi::PrivateContainerCallback) -> i32 {
    // SAFETY: registration handle is live only during this callback.
    let slot = &mut unsafe { crate::native::staging(reg) }.private_container;
    if slot.is_some() {
        return code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    code::OK
}

pub fn commit(owner: &'static str, callback: Option<abi::PrivateContainerCallback>) {
    if let Some(callback) = callback {
        crate::lock(&PENDING).insert(owner, callback);
    }
}

pub fn install() -> bool {
    let providers = std::mem::take(&mut *crate::lock(&PENDING));
    if providers.is_empty() {
        return true;
    }
    PROVIDERS.set(providers).is_ok()
        && private_container::install(private_container::Hooks {
            propose,
            interact,
            damage,
            frame_visible,
            cart_tick,
            cart_break,
        })
}

fn encode(source: &Source) -> Option<(u32, bytes::Bytes)> {
    let mut nbt = NbtCompound::new();
    let family = match source {
        Source::Cart { table, seed } => {
            nbt.put_string("LootTable", table.clone());
            nbt.put_long("LootTableSeed", *seed);
            abi::PRIVATE_CART
        }
        Source::Frame(item) => {
            nbt.put_compound("Item", item.to_nbt()?);
            abi::PRIVATE_FRAME
        }
    };
    let bytes = Nbt::from(nbt).write_canonical();
    (bytes.len() <= abi::MAX_BLOCK_ENTITY_BYTES).then_some((family, bytes))
}

fn owned_source(entity: &dyn EntityBase) -> Option<(String, Source)> {
    if let Some(cart) = entity.cast_any().downcast_ref::<AbstractMinecart>() {
        let (owner, table, seed) = cart.private_source()?;
        Some((owner, Source::Cart { table, seed }))
    } else {
        let frame = entity.cast_any().downcast_ref::<ItemFrameEntity>()?;
        let (owner, item) = frame.private_source()?;
        Some((owner, Source::Frame(item)))
    }
}

pub fn matches_cart_source(cart: &AbstractMinecart, owner: &str, expected: &[u8]) -> bool {
    cart.private_source().is_some_and(|(actual, table, seed)| {
        owner == actual
            && encode(&Source::Cart { table, seed })
                .is_some_and(|(_, bytes)| bytes.as_ref() == expected)
    })
}

unsafe extern "C" fn settle_cart(
    raw: abi::EntityRef,
    owner: Str,
    expected: Str,
    mode: u32,
    stacks: *const Str,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    use crate::block_output::CartSettlement;
    let mode = match mode {
        0 => CartSettlement::Keep,
        1 => CartSettlement::Remove,
        2 => CartSettlement::Replace,
        3 => CartSettlement::Destroy,
        _ => return false,
    };
    if count > abi::MAX_BLOCK_BREAK_DROPS
        || (count != 0 && stacks.is_null())
        || owner.ptr.is_null()
        || !(1..=128).contains(&owner.len)
        || expected.ptr.is_null()
        || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&expected.len)
    {
        return false;
    }
    // SAFETY: the caller supplies a borrowed entity and bounded borrowed descriptors.
    let (Some(entity), Some(archive)) = (unsafe { crate::content::entity(raw) }, unsafe {
        archive.as_ref()
    }) else {
        return false;
    };
    let Some(cart) = entity.cast_any().downcast_ref::<AbstractMinecart>() else {
        return false;
    };
    // SAFETY: both byte descriptors were checked above.
    let (owner, expected) = unsafe { (owner.str(), expected.bytes()) };
    if !crate::saved_data::output_archive_key(archive.key).is_some_and(|key| {
        key.split_once(':')
            .is_some_and(|(namespace, _)| namespace == owner)
    }) {
        return false;
    }
    let Some(edit) = crate::block_output::archive_edit(archive) else {
        return false;
    };
    let stacks = if count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(stacks, count) }
    };
    crate::block_output::archive_cart_settlement(cart, owner, expected, mode, stacks, edit)
}

pub fn matches_frame_source(frame: &ItemFrameEntity, owner: &str, expected: &[u8]) -> bool {
    frame.private_source().is_some_and(|(actual, item)| {
        actual == owner
            && encode(&Source::Frame(item)).is_some_and(|(_, bytes)| bytes.as_ref() == expected)
    })
}

unsafe extern "C" fn claim_drops(
    raw: abi::EntityRef,
    owner: Str,
    expected: Str,
    stacks: *const Str,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if count > abi::MAX_BLOCK_BREAK_DROPS
        || (count != 0 && stacks.is_null())
        || owner.ptr.is_null()
        || expected.ptr.is_null()
        || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&expected.len)
    {
        return false;
    }
    // SAFETY: borrowed entity, descriptors and byte slices live until return.
    let (Some(entity), Some(raw_archive)) = (unsafe { crate::content::entity(raw) }, unsafe {
        archive.as_ref()
    }) else {
        return false;
    };
    let Some(frame) = entity.cast_any().downcast_ref::<ItemFrameEntity>() else {
        return false;
    };
    // SAFETY: the owner and source were checked above.
    let (owner, expected) = unsafe { (owner.str(), expected.bytes()) };
    if !crate::saved_data::output_archive_key(raw_archive.key).is_some_and(|key| {
        key.split_once(':')
            .is_some_and(|(namespace, _)| namespace == owner)
    }) {
        return false;
    }
    let Some(archive) = crate::block_output::archive_edit(raw_archive) else {
        return false;
    };
    let stacks = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller borrows count initialized descriptors.
        unsafe { std::slice::from_raw_parts(stacks, count) }
    };
    crate::block_output::archive_frame_claim(frame, owner, expected, stacks, archive)
}

unsafe extern "C" fn inspect(raw: abi::EntityRef, owner: Str, out: abi::Sink) -> bool {
    // SAFETY: entity and owner are borrowed from the current mod callback.
    let Some(entity) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    let Some((actual, source)) = owned_source(entity) else {
        return false;
    };
    // SAFETY: owner is borrowed for the duration of this callback.
    let owner = unsafe { owner.str() };
    if entity.get_entity().is_removed() || actual != owner {
        return false;
    }
    let Some((family, bytes)) = encode(&source) else {
        return false;
    };
    // SAFETY: the mod's sink copies the source synchronously.
    unsafe { (out.put)(out.ctx, u64::from(family), Str::new(&bytes)) };
    true
}

#[derive(Clone, Copy)]
struct Dispatch<'a> {
    phase: u32,
    player: Option<&'a Player>,
    structure: bool,
    held: bool,
    damage: &'a str,
}

impl Dispatch<'_> {
    const fn phase(phase: u32) -> Self {
        Self {
            phase,
            player: None,
            structure: false,
            held: false,
            damage: "",
        }
    }
}

fn call(
    callback: abi::PrivateContainerCallback,
    entity: &dyn EntityBase,
    source: &Source,
    dispatch: Dispatch<'_>,
) -> bool {
    let Some((family, bytes)) = encode(source) else {
        return false;
    };
    let base = entity.get_entity();
    let world = base.world.load();
    let actor = dispatch.player.map(|p| p as &dyn EntityBase);
    let event = abi::PrivateContainerEvent {
        world: Arc::as_ptr(&world).cast(),
        entity: ptr::from_ref(&entity).cast(),
        player: actor
            .as_ref()
            .map_or(ptr::null(), |p| ptr::from_ref(p).cast()),
        uuid: *base.entity_uuid.as_bytes(),
        entity_id: base.entity_id,
        family,
        phase: dispatch.phase,
        structure: dispatch.structure,
        held_item: dispatch.held,
        sneaking: dispatch
            .player
            .is_some_and(|p| p.get_entity().is_sneaking()),
        nbt: Str::new(&bytes),
        damage_type: Str::from(dispatch.damage),
    };
    // SAFETY: all references, including source NBT, live until return.
    unsafe { callback(&raw const event) }
}

fn propose(entity: &dyn EntityBase, source: &Source, structure: bool) -> Option<String> {
    PROVIDERS.get()?.iter().find_map(|(&owner, &callback)| {
        call(
            callback,
            entity,
            source,
            Dispatch {
                structure,
                ..Dispatch::phase(abi::PRIVATE_PROPOSE)
            },
        )
        .then(|| owner.to_owned())
    })
}

fn dispatch_owned(entity: &dyn EntityBase, owner: &str, dispatch: Dispatch<'_>) -> bool {
    let Some(callback) = PROVIDERS.get().and_then(|providers| providers.get(owner)) else {
        return false;
    };
    let Some((actual, source)) = owned_source(entity) else {
        return false;
    };
    actual == owner && call(*callback, entity, &source, dispatch)
}

fn interact(entity: &dyn EntityBase, owner: &str, player: &Arc<Player>, held: bool) -> bool {
    dispatch_owned(
        entity,
        owner,
        Dispatch {
            player: Some(player),
            held,
            ..Dispatch::phase(abi::PRIVATE_USE)
        },
    )
}

fn damage(
    entity: &dyn EntityBase,
    owner: &str,
    _amount: f32,
    kind: DamageType,
    source: Option<&dyn EntityBase>,
    cause: Option<&dyn EntityBase>,
) -> bool {
    let player = cause
        .and_then(EntityBase::get_player)
        .or_else(|| source.and_then(EntityBase::get_player));
    dispatch_owned(
        entity,
        owner,
        Dispatch {
            player,
            damage: kind.message_id,
            ..Dispatch::phase(abi::PRIVATE_DAMAGE)
        },
    )
}

fn frame_visible(entity: &dyn EntityBase, owner: &str, player: &Player) -> bool {
    dispatch_owned(
        entity,
        owner,
        Dispatch {
            player: Some(player),
            ..Dispatch::phase(abi::PRIVATE_VIEW)
        },
    )
}

fn cart_tick(entity: &dyn EntityBase, owner: &str) {
    dispatch_owned(entity, owner, Dispatch::phase(abi::PRIVATE_TICK));
}

fn cart_break(
    entity: &dyn EntityBase,
    owner: &str,
    _amount: f32,
    kind: DamageType,
    source: Option<&dyn EntityBase>,
    cause: Option<&dyn EntityBase>,
) -> bool {
    let player = cause
        .and_then(EntityBase::get_player)
        .or_else(|| source.and_then(EntityBase::get_player));
    dispatch_owned(
        entity,
        owner,
        Dispatch {
            player,
            damage: kind.message_id,
            ..Dispatch::phase(abi::PRIVATE_BREAK)
        },
    )
}

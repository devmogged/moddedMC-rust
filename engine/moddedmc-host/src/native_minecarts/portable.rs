//! Pack a marked native carrier; never accept native entity NBT from an item.
use super::{ASCENDING_RAIL_HEIGHT, FLAT_RAIL_HEIGHT, cargo};
use crate::{
    content, lock,
    menu_checkpoint::{
        DropPlan, dimension_key,
        transfer::{Edit, Target},
    },
    native, player_transactions, saved_data,
};
use moddedmc_api::abi::{self, Str, code};
use pumpkin_core::{
    block::blocks::redstone::rails::rails_tag_shape,
    entity::{
        EntityBase,
        player::Player,
        vehicle::minecart::{AbstractMinecart, MinecartType},
    },
    plugin::api::events::entity::entity_spawn::EntitySpawnEvent,
    world::{World, game_event::GameEventContext},
};
use pumpkin_data::{
    block_properties::HorizontalFacing,
    data_component_impl::{CustomDataImpl, CustomNameImpl},
    game_event::GameEvent,
    item::Item,
    item_stack::ItemStack,
};
use pumpkin_inventory::{inventory::Inventory, player::player_inventory::PlayerInventory};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_util::{
    Hand,
    math::{position::BlockPos, vector3::Vector3},
};
use std::{ptr, sync::Arc};
use uuid::Uuid;

mod dispensing;
pub use dispensing::dispenser_transaction;

#[derive(Clone)]
pub(super) struct Registration {
    wrench: String,
    items: [Option<String>; 3],
    planner: abi::NativeCartPortableFn,
    dispense: Option<abi::NativePortablePlacedFn>,
    survival: Option<Survival>,
}

#[derive(Clone, Copy)]
struct Survival {
    allow_nested: bool,
    picked_up: abi::NativePortablePickupFn,
}

const CHASSIS: [MinecartType; 3] = [
    MinecartType::Rideable,
    MinecartType::Chest,
    MinecartType::Furnace,
];

impl Registration {
    fn item(&self, chassis: MinecartType) -> Option<&str> {
        let index = CHASSIS.iter().position(|kind| *kind == chassis)?;
        self.items[index].as_deref()
    }

    fn chassis(&self, item: &str) -> Option<MinecartType> {
        let index = self
            .items
            .iter()
            .position(|id| id.as_deref() == Some(item))?;
        Some(CHASSIS[index])
    }
}

pub(super) unsafe extern "C" fn stage(
    reg: abi::Reg,
    wrench: Str,
    item: Str,
    planner: abi::NativeCartPortableFn,
) -> i32 {
    // SAFETY: all arguments are borrowed during module registration.
    let (s, wrench, item) = unsafe { (native::staging(reg), wrench.str(), item.str()) };
    stage_items(s, wrench, [Some(item), None, None], planner)
}

pub(super) unsafe extern "C" fn stage_family(
    reg: abi::Reg,
    wrench: Str,
    rideable: Str,
    chest: Str,
    furnace: Str,
    planner: abi::NativeCartPortableFn,
) -> i32 {
    // SAFETY: all arguments are borrowed during module registration.
    let (s, wrench, items) = unsafe {
        (
            native::staging(reg),
            wrench.str(),
            [rideable, chest, furnace].map(|id| Some(id.str())),
        )
    };
    stage_items(s, wrench, items, planner)
}

fn stage_items(
    s: &mut crate::Staging<'_>,
    wrench: &str,
    items: [Option<&str>; 3],
    planner: abi::NativeCartPortableFn,
) -> i32 {
    let Some(owner) = &mut s.native_cart_cargo else {
        return code::INVALID_DEFINITION;
    };
    if std::iter::once(wrench)
        .chain(items.into_iter().flatten())
        .any(|id| {
            id.split_once(':').is_none_or(|(ns, _)| ns != owner.name)
                || !s.content_item_index.contains_key(id)
        })
        || items.iter().enumerate().any(|(index, &item)| {
            item.is_some_and(|id| id == wrench || items[..index].contains(&item))
        })
    {
        return code::INVALID_DEFINITION;
    }
    if owner.portable.is_some() {
        return code::DUPLICATE_ID;
    }
    owner.portable = Some(Registration {
        wrench: wrench.to_owned(),
        items: items.map(|item| item.map(str::to_owned)),
        planner,
        dispense: None,
        survival: None,
    });
    code::OK
}

pub(super) unsafe extern "C" fn stage_dispenser(
    reg: abi::Reg,
    placed: abi::NativePortablePlacedFn,
) -> i32 {
    // SAFETY: the caller lends its current registration record at startup.
    let Some(portable) = (unsafe { native::staging(reg) })
        .native_cart_cargo
        .as_mut()
        .and_then(|cargo| cargo.portable.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if portable.dispense.is_some() {
        return code::DUPLICATE_ID;
    }
    portable.dispense = Some(placed);
    code::OK
}

pub(super) unsafe extern "C" fn stage_survival(
    reg: abi::Reg,
    allow_nested: bool,
    picked_up: abi::NativePortablePickupFn,
) -> i32 {
    // SAFETY: the caller lends its live registration record during startup.
    let Some(portable) = (unsafe { native::staging(reg) })
        .native_cart_cargo
        .as_mut()
        .and_then(|cargo| cargo.portable.as_mut())
    else {
        return code::INVALID_DEFINITION;
    };
    if portable.survival.is_some() {
        return code::DUPLICATE_ID;
    }
    portable.survival = Some(Survival {
        allow_nested,
        picked_up,
    });
    code::OK
}

pub(super) fn allows_nested(item: &Item) -> bool {
    cargo::OWNERS.snapshot().is_none_or(|owners| {
        !owners.iter().any(|owner| {
            owner.portable.as_ref().is_some_and(|reg| {
                reg.survival.is_some_and(|survival| !survival.allow_nested)
                    && reg.chassis(item.registry_key).is_some()
            })
        })
    })
}

fn facing(player: &Player) -> u8 {
    match player.get_entity().get_horizontal_facing() {
        HorizontalFacing::South => 0,
        HorizontalFacing::West => 1,
        HorizontalFacing::North => 2,
        HorizontalFacing::East => 3,
    }
}

#[derive(Default)]
struct Output {
    archive: Option<Vec<u8>>,
    payload: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn copy_output(ctx: *mut std::ffi::c_void, key: u64, v: Str) {
    // SAFETY: ctx is the host's local Output and bytes live for this synchronous sink call.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    let (slot, max) = match key {
        0 => (&mut out.archive, abi::MAX_SAVED_DATA_BYTES),
        1 => (&mut out.payload, abi::MAX_STACK_DATA),
        _ => {
            out.invalid = true;
            return;
        }
    };
    if slot.is_some() || v.len > max || (v.len != 0 && v.ptr.is_null()) {
        out.invalid = true;
        return;
    }
    *slot = Some(if v.len == 0 {
        Vec::new()
    } else {
        // SAFETY: the size and pointer were validated; the module lends the slice only for this call.
        unsafe { v.bytes() }.to_vec()
    });
}

fn plan(
    owner: &cargo::Registration,
    world: &World,
    (facing, creative): (u8, bool),
    id: Uuid,
    position: BlockPos,
    payload: Option<&[u8]>,
) -> Option<(Edit, Option<Vec<u8>>)> {
    let reg = owner.portable.as_ref()?;
    let (key, before) = saved_data::owned_archive_image(world, owner.name, owner.archive)?;
    if payload.is_none() && before.is_none() {
        return None;
    }
    let ctx = abi::NativePortableCart {
        placing: payload.is_some(),
        creative,
        facing,
        cart: *id.as_bytes(),
        dimension: world.dimension.minecraft_name.into(),
        position: native::pos(position),
        archive_present: before.is_some(),
        archive: Str::new(before.as_deref().unwrap_or_default()),
        payload: Str::new(payload.unwrap_or_default()),
    };
    let mut out = Output::default();
    let sink = abi::Sink {
        ctx: ptr::from_mut(&mut out).cast(),
        put: copy_output,
    };
    // SAFETY: the registered planner and all borrowed bytes are valid during this synchronous call.
    if !unsafe { (reg.planner)(&raw const ctx, sink) }
        || out.invalid
        || payload.is_some() == out.payload.is_some()
        || out.payload.as_ref().is_some_and(Vec::is_empty)
    {
        return None;
    }
    let after = out.archive?;
    if before.as_ref() == Some(&after) {
        return None;
    }
    // Motion can stage a new funded archive between saves. Persist only the exact still-current
    // preimage before the normal compare; this operation never writes a proposed replacement.
    if let Some(image) = before.as_ref()
        && !saved_data::persist_exact_archive(&saved_data::world_save_path(world), &key, image)
    {
        return None;
    }
    Some((
        Edit {
            target: Target::Archive(key),
            before,
            after: Some(after),
        },
        out.payload,
    ))
}

/// Return true for an owned wrench gesture even on refusal: don't unexpectedly mount the player.
pub(super) fn pickup(player: &Arc<Player>, cart: &AbstractMinecart, hand: Hand) -> bool {
    let Some(owners) = cargo::OWNERS.snapshot() else {
        return false;
    };
    let actor = cart.get_entity();
    let inv = player.inventory();
    let held = inv.get_stack_in_hand(hand);
    let data = lock(actor.custom_data());
    let mut found = owners
        .iter()
        .filter(|o| data.child_tags.contains_key(o.marker.as_str()));
    let Some(owner) = found.next() else {
        return false;
    };
    let Some(reg) = owner
        .portable
        .as_ref()
        .filter(|r| r.wrench == held.item.registry_key)
    else {
        return false;
    };
    let world = player.world();
    let chassis = cart.minecart_type();
    let Some(item_id) = reg.item(chassis) else {
        return true;
    };
    if found.next().is_some()
        || !data
            .get_compound(&owner.marker)
            .is_some_and(|m| cargo::marker_valid(m, actor, &world))
    {
        return true;
    }
    drop(data);
    let slot = if hand == Hand::Right {
        usize::from(inv.get_selected_slot())
    } else {
        PlayerInventory::OFF_HAND_SLOT
    };
    let mut completed_body = None;
    let committed =
        player_transactions::portable_cart::capture(&world, player, cart, slot, &held, || {
            let data = lock(actor.custom_data());
            if !data
                .get_compound(&owner.marker)
                .is_some_and(|m| cargo::marker_valid(m, actor, &world))
                || owners.iter().any(|o| {
                    o.marker != owner.marker && data.child_tags.contains_key(o.marker.as_str())
                })
            {
                return None;
            }
            drop(data);
            let (archive, payload) = plan(
                owner,
                &world,
                (facing(player), player.is_creative()),
                actor.entity_uuid,
                actor.block_pos.load(),
                None,
            )?;
            let mut item = ItemStack::new(1, Item::from_registry_key(item_id)?);
            let payload = payload?;
            let mut custom = NbtCompound::new();
            custom.put(
                "moddedmc:data",
                NbtTag::ByteArray(payload.iter().copied().map(u8::cast_signed).collect()),
            );
            if reg.survival.is_some() {
                completed_body = Some(payload);
            }
            item.set_data_component(CustomDataImpl::new(custom));
            if let Some(name) = actor.custom_name.load().as_ref().as_ref() {
                item.set_data_component(CustomNameImpl { name: name.clone() });
            }
            Some((archive, item))
        });
    if committed && let (Some(survival), Some(body)) = (reg.survival, completed_body) {
        let player_ref: &dyn EntityBase = player.as_ref();
        // SAFETY: the real player and exact successfully paid body are borrowed
        // for this call only, after the transaction's locks have been released.
        unsafe { (survival.picked_up)((&raw const player_ref).cast(), Str::new(&body)) };
    }
    true
}

pub(super) unsafe extern "C" fn place(raw: abi::EntityRef) -> bool {
    // SAFETY: the borrowed handle is checked against the actual active item-use context below.
    let Some(player) = (unsafe { content::entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    restore(player).is_some()
}

fn restore(player: &Player) -> Option<()> {
    let world = player.world();
    let hands = crate::interaction::transaction_item_hands(player)?;
    let position = hands.clicked_rail(&world)?;
    let slot = hands.held_slot();
    let held = player.inventory().get_stack(slot);
    let owners = cargo::OWNERS.snapshot()?;
    let (owner, chassis) = owners.iter().find_map(|owner| {
        Some((
            owner,
            owner.portable.as_ref()?.chassis(held.item.registry_key)?,
        ))
    })?;
    if held.item_count > held.get_max_stack_size()
        || player.is_spectator()
        || !player.living_entity.is_alive()
        || !player.can_interact_with_block_at(&position, 0.0)
        || world.is_in_spawn_protection(player, &position)
        || !lock(&world.worldborder).contains_block(position.0.x, position.0.z)
        || world
            .server
            .upgrade()?
            .plugin_manager
            .has_handlers::<EntitySpawnEvent>()
    {
        return None;
    }
    let state = world.get_block_state_id_if_loaded(&position)?;
    let shape = rails_tag_shape(pumpkin_data::Block::from_state_id(state), state)?;
    let offset = FLAT_RAIL_HEIGHT
        + if shape.is_ascending() {
            ASCENDING_RAIL_HEIGHT
        } else {
            0.0
        };
    let outputs = plan_restore(
        owner,
        &world,
        &held,
        chassis,
        position,
        Vector3::new(
            f64::from(position.0.x) + 0.5,
            f64::from(position.0.y) + offset,
            f64::from(position.0.z) + 0.5,
        ),
        (facing(player), player.is_creative()),
    )?;
    let [archive, output] = outputs;
    player_transactions::portable_cart::restore(
        &world, player, hands, position, state, held, archive, output,
    )?;
    world.emit_game_event_with_context(
        GameEvent::EntityPlace.name(),
        position.to_centered_f64(),
        &GameEventContext {
            source_entity: Some(player),
        },
    );
    Some(())
}

fn plan_restore(
    owner: &cargo::Registration,
    world: &Arc<World>,
    held: &ItemStack,
    chassis: MinecartType,
    position: BlockPos,
    at: Vector3<f64>,
    source: (u8, bool),
) -> Option<[Edit; 2]> {
    let payload = held
        .get_data_component::<CustomDataImpl>()?
        .data
        .get_byte_array("moddedmc:data")?;
    if payload.is_empty() || payload.len() > abi::MAX_STACK_DATA {
        return None;
    }
    // Never apply EntityData, a stored UUID or velocity from the portable stack.
    let cart = AbstractMinecart::create(world.clone(), at, chassis, ItemStack::EMPTY, None);
    let actor = cart.get_entity();
    if let Some(name) = held.get_custom_name() {
        actor.set_custom_name(name.clone());
    }
    // Separate paid carts may share a rail, matching the released direct useOn.
    let bytes: Vec<u8> = payload.iter().map(|byte| byte.cast_unsigned()).collect();
    let (archive, _) = plan(
        owner,
        world,
        source,
        actor.entity_uuid,
        position,
        Some(&bytes),
    )?;
    let mut record = NbtCompound::new();
    cart.write_nbt(&mut record);
    if !pumpkin_core::entity::vehicle::minecart::mounted::prepare_record(
        &mut record,
        &owner.marker,
        world.dimension.minecraft_name,
    ) {
        return None;
    }
    let output = player_transactions::publication(&DropPlan {
        dimension: dimension_key(world)?,
        record,
    })?;
    Some([archive, output])
}

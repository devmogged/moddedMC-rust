use std::{
    collections::HashMap,
    ptr,
    sync::{Arc, LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Pos, Reg, Str, WorldRef, code};
use pumpkin_core::{
    block::blocks::redstone::rails::rails_tag_shape,
    entity::{
        EntityBase,
        vehicle::minecart::{
            AbstractMinecart, MinecartType, NativeRailAxis, NativeRailHooks, NativeRailPass,
            install_native_rail_hooks, is_minecart,
        },
    },
    world::{World, game_event::GameEventContext},
};
use pumpkin_data::{Block, BlockStateId, game_event::GameEvent, item::Item, tag::Taggable};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::vector3::Vector3;
use pumpkin_world::block::BlockStateCodec;

use crate::{content, native, stacks};

mod block_use;
pub mod cargo;
mod portable;
pub use block_use::{UseCart, tick};
pub use portable::dispenser_transaction;

const DATA_NAMESPACE: &str = "moddedmc";
const VARIANT_KEY: &str = "minecart_variant";
const FLAT_RAIL_HEIGHT: f64 = 0.0625;
const ASCENDING_RAIL_HEIGHT: f64 = 0.5;

pub struct Registration {
    id: String,
    display: BlockStateId,
    block_use: bool,
}

static VARIANTS: LazyLock<RwLock<HashMap<String, Registration>>> = LazyLock::new(RwLock::default);

pub static TABLE: abi::NativeMinecartsV1 = abi::NativeMinecartsV1 {
    size: size_of::<abi::NativeMinecartsV1>(),
    register: stage,
    place,
    enable_block_use: stage_block_use,
    register_straight_rail: content::register_straight_rail,
    register_pre_destroy: cargo::stage,
    settle_mounted_cells: cargo::settle,
    register_portable: portable::stage,
    place_portable: portable::place,
    furnace_state: cargo::furnace_state,
    refill_furnace: cargo::refill_furnace,
    on_cart_click: cargo::stage_click,
    coupled_cart: cargo::coupled_cart,
    move_coupled_cart: cargo::move_coupled_cart,
    settle_mounted_pair: cargo::settle_pair,
    register_portable_family: portable::stage_family,
    enable_portable_dispenser: portable::stage_dispenser,
    configure_portable_survival: portable::stage_survival,
    register_coupling_removal: cargo::coupling_removal::stage,
    settle_coupling_removal: cargo::coupling_removal::settle,
};

pub fn install() {
    block_use::install();
    cargo::install();
    let _ =
        pumpkin_data::item_stack::install_native_container_item_rule(allows_native_item_nesting);
    let _ = install_native_rail_hooks(NativeRailHooks {
        axis: rail_axis,
        pass: rail_pass,
    });
}

// ItemStack's vanilla Shulker and Bundle tests use this single native hook.
// Cart registration supplies the live config rule; the item tag supplies the
// ordinary released item-class facts shared by the mod inventories.
fn allows_native_item_nesting(item: &Item) -> bool {
    portable::allows_nested(item)
        && !item
            .is_tagged_with("moddedmc:non_nestable_container_items")
            .unwrap_or(false)
}

fn rail_axis(state: BlockStateId) -> Option<NativeRailAxis> {
    let entry = pumpkin_data::content::state(state.as_u32())?;
    content::native_rail_callback(entry.block)?;
    match entry.properties.get("shape")? {
        "east_west" => Some(NativeRailAxis::X),
        "north_south" => Some(NativeRailAxis::Z),
        _ => None,
    }
}

fn rail_pass(world: &World, pass: &NativeRailPass) {
    let Some(callback) = content::native_rail_callback(pass.state.to_block()) else {
        return;
    };
    let receipt = abi::NativeRailPass {
        world: ptr::from_ref(world) as usize,
        pos: Pos {
            x: pass.pos.0.x,
            y: pass.pos.0.y,
            z: pass.pos.0.z,
        },
        state: pass.state.as_u32(),
        incarnation: pass.incarnation,
        cart: *pass.cart.as_bytes(),
        axis: match pass.axis {
            NativeRailAxis::X => abi::NATIVE_RAIL_X,
            NativeRailAxis::Z => abi::NATIVE_RAIL_Z,
        },
        direction: pass.direction,
    };
    // SAFETY: the owner installed the callback at registration and the receipt is borrowed.
    unsafe { callback(ptr::from_ref(&receipt)) };
}

unsafe extern "C" fn stage(reg: Reg, id: Str, display: Str) -> i32 {
    // SAFETY: the registrar and both strings are borrowed for this call.
    let (staging, id, display) = unsafe { (native::staging(reg), id.str(), display.str()) };
    if !crate::content_pack::valid_model(id) {
        return code::INVALID_DEFINITION;
    }
    let Some(block) = Block::from_registry_key(display) else {
        return code::INVALID_DEFINITION;
    };
    if VARIANTS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(id)
        || staging.native_minecarts.iter().any(|entry| entry.id == id)
    {
        return code::DUPLICATE_ID;
    }
    staging.native_minecarts.push(Registration {
        id: id.to_owned(),
        display: block.default_state.id,
        block_use: false,
    });
    code::OK
}

unsafe extern "C" fn stage_block_use(reg: Reg, id: Str) -> i32 {
    // SAFETY: the registrar and identifier are borrowed for this call.
    let (staging, id) = unsafe { (native::staging(reg), id.str()) };
    let Some(entry) = staging
        .native_minecarts
        .iter_mut()
        .find(|entry| entry.id == id)
    else {
        return code::INVALID_DEFINITION;
    };
    let id = entry.display.to_block().id;
    if id != Block::CRAFTING_TABLE.id && id != Block::JUKEBOX.id {
        return code::INVALID_DEFINITION;
    }
    entry.block_use = true;
    code::OK
}

pub fn commit(registrations: Vec<Registration>) {
    let mut variants = VARIANTS.write().unwrap_or_else(PoisonError::into_inner);
    for entry in registrations {
        tracing::info!("moddedmc: registered native minecart {}", entry.id);
        variants.insert(entry.id.clone(), entry);
    }
}

unsafe extern "C" fn place(
    raw: WorldRef,
    player: abi::EntityRef,
    pos: Pos,
    id: Str,
    stack: Str,
) -> bool {
    // SAFETY: the world, player and identifier are borrowed for the synchronous call.
    let (Some(world), Some(player), id) = (
        unsafe { content::world(raw) }.and_then(content::shared),
        unsafe { content::entity(player) }.and_then(EntityBase::get_player),
        unsafe { id.str() },
    ) else {
        return false;
    };
    let Some(display) = VARIANTS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(id)
        .map(|entry| entry.display)
    else {
        return false;
    };
    let position = content::block_pos(pos);
    let Some(state) = world.get_block_state_id_if_loaded(&position) else {
        return false;
    };
    let Some(track) = rails_tag_shape(world.get_block(&position), state) else {
        return false;
    };
    let Some(stack) = stacks::read_stack(stack).filter(|stack| stack.item.registry_key == id)
    else {
        return false;
    };
    let y = FLAT_RAIL_HEIGHT
        + if track.is_ascending() {
            ASCENDING_RAIL_HEIGHT
        } else {
            0.0
        };
    let cart = Arc::new(AbstractMinecart::create(
        Arc::clone(&world),
        Vector3::new(
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + y,
            f64::from(pos.z) + 0.5,
        ),
        MinecartType::Rideable,
        &stack,
        Some(player),
    ));
    let entity = cart.get_entity();
    if cart.uses_experimental_movement()
        && !world
            .get_entities_of_type_at_box(&entity.bounding_box.load(), is_minecart)
            .is_empty()
    {
        return false;
    }
    let mut nbt = NbtCompound::new();
    nbt.put_compound("DisplayState", BlockStateCodec::state_to_nbt(display));
    cart.read_custom_nbt(&nbt);
    entity.set_custom_data(DATA_NAMESPACE, VARIANT_KEY, NbtTag::String(id.into()));
    if !world.spawn_entity(cart) {
        return false;
    }
    world.emit_game_event_with_context(
        GameEvent::EntityPlace.name(),
        position.to_centered_f64(),
        &GameEventContext {
            source_entity: Some(player),
        },
    );
    true
}

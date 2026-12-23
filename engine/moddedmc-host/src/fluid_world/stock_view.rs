//! Exact measures from loaded, native or explicitly opted-in physical banks.
use std::{ffi::c_void, ptr};

use moddedmc_api::{
    abi::{self, Pos, WorldRef},
    services::{
        fluid_handlers::{STOCK_VERSION, StockTable, StockTableV2, visit_stock_tanks},
        item_fluid::{Fluid, Tank, Visit, inspect_tanks},
    },
};
use pumpkin_core::world::World;

use crate::{block_output, containers::mixed::linked_world_server, content};

pub static TABLE: abi::FluidStockViewV2 = abi::FluidStockViewV2 {
    base: abi::FluidStockViewV1 {
        size: size_of::<abi::FluidStockViewV2>(),
        read,
    },
    variants,
};

const fn unknown(status: u8) -> abi::FluidStockAmount {
    abi::FluidStockAmount {
        status,
        bank: Pos { x: 0, y: 0, z: 0 },
        amount: 0,
    }
}

const REFUSED: abi::FluidStockAmount = unknown(abi::FLUID_STOCK_REFUSED);
const UNSUPPORTED: abi::FluidStockAmount = unknown(abi::FLUID_STOCK_UNSUPPORTED);

unsafe extern "C" fn read(
    caller: WorldRef,
    raw: WorldRef,
    request: *const abi::FluidStockRequest,
) -> abi::FluidStockAmount {
    with_loaded_stock(caller, raw, request, |world, request| {
        observed(raw, world, request)
    })
    .unwrap_or(REFUSED)
}

unsafe extern "C" fn variants(
    caller: WorldRef,
    raw: WorldRef,
    request: *const abi::FluidStockRequest,
    context: *mut c_void,
    visit: Visit,
) -> abi::FluidStockAmount {
    with_loaded_stock(caller, raw, request, |world, query| {
        if query.components.len != 0 {
            return None;
        }
        let (result, tanks) = observed_variants(raw, world, query)?;
        // SAFETY: the requesting mod lends its synchronous callback during this query.
        unsafe { visit_stock_tanks(&tanks, context, visit) };
        Some(result)
    })
    .unwrap_or(REFUSED)
}

fn with_loaded_stock<T>(
    caller: WorldRef,
    raw: WorldRef,
    request: *const abi::FluidStockRequest,
    observe: impl FnOnce(&World, &abi::FluidStockRequest) -> Option<T>,
) -> Option<T> {
    // SAFETY: the caller borrows the loaded worlds and bounded resource descriptor.
    let (origin, world, request) = unsafe {
        (
            content::world(caller)?,
            content::world(raw)?,
            request.as_ref()?,
        )
    };
    if !content::in_world_tick(caller)
        || linked_world_server(origin, world).is_none()
        || !valid(request)
    {
        return None;
    }
    // Never wait on another dimension or lend it the caller's owner context.
    let _borrowed = if ptr::eq(origin, world) {
        None
    } else {
        Some(world.try_entity_checkpoint()?)
    };
    observe(world, request)
}

fn valid(request: &abi::FluidStockRequest) -> bool {
    if request.face >= 6
        || request.fluid.ptr.is_null()
        || !(1..=1024).contains(&request.fluid.len)
        || request.components.len > abi::MAX_STACK_BYTES
        || (request.components.len != 0 && request.components.ptr.is_null())
        || request.expected.len > abi::MAX_BLOCK_ENTITY_BYTES
        || (request.expected.len != 0 && request.expected.ptr.is_null())
        || ((request.incarnation == 0) != (request.expected.len == 0))
    {
        return false;
    }
    // SAFETY: both resource spans were bounded above and are borrowed until return.
    let (id, patch) = unsafe { (request.fluid.str(), request.components.bytes()) };
    id.split_once(':')
        .is_some_and(|(namespace, resource)| !namespace.is_empty() && !resource.is_empty())
        && (patch.is_empty() || content::read_nbt(patch).is_some())
}

fn observed(
    raw: WorldRef,
    world: &World,
    query: &abi::FluidStockRequest,
) -> Option<abi::FluidStockAmount> {
    let site = content::block_pos(query.position);
    let state = world.get_block_state_id_if_loaded(&site)?;
    if state.as_u32() != query.state {
        return None;
    }
    let Some(owner) = content::block_owner(state.to_block()) else {
        if !matches!(
            state.to_block().name,
            "cauldron" | "water_cauldron" | "lava_cauldron"
        ) {
            return Some(UNSUPPORTED);
        }
        if query.incarnation != 0 {
            return None;
        }
        let (fluid, amount) = super::vanilla_tank(state)?;
        // SAFETY: the requested resource identifier was already validated by read.
        let matches = query.components.len == 0 && unsafe { query.fluid.str() } == fluid;
        return Some(abi::FluidStockAmount {
            status: abi::FLUID_STOCK_LOADED,
            bank: query.position,
            amount: if matches { amount } else { 0 },
        });
    };
    let table = crate::services::lookup(&format!("{owner}:fluid_stock_view"), STOCK_VERSION);
    // SAFETY: a registered service's size header is readable for the process lifetime.
    if table.is_null() || unsafe { table.cast::<usize>().read() } < size_of::<StockTable>() {
        return Some(UNSUPPORTED);
    }
    validate_provider(world, query, state.as_u32())?;
    let result = content::without_tick_owner(|| {
        // SAFETY: this owner registered the checked offset and borrows its exact read request.
        unsafe { ((*table.cast::<StockTable>()).read)(raw, query) }
    });
    match result.status {
        abi::FLUID_STOCK_UNSUPPORTED => return Some(UNSUPPORTED),
        abi::FLUID_STOCK_LOADED => {}
        _ => return None,
    }
    owned_bank(world, result.bank, owner).then_some(result)
}

fn validate_provider(world: &World, query: &abi::FluidStockRequest, state: u32) -> Option<()> {
    let (current, incarnation, nbt) =
        world.content_entity_snapshot(&content::block_pos(query.position))?;
    // SAFETY: valid() already bounded the optional expected-byte descriptor.
    let expected = block_output::optional_entity(query.expected).flatten()?;
    (current.as_u32() == state && incarnation == query.incarnation && nbt == expected).then_some(())
}

fn owned_bank(world: &World, bank: Pos, owner: &str) -> bool {
    world
        .get_block_state_id_if_loaded(&content::block_pos(bank))
        .and_then(|state| content::block_owner(state.to_block()))
        .is_some_and(|actual| actual == owner)
}

fn observed_variants(
    raw: WorldRef,
    world: &World,
    query: &abi::FluidStockRequest,
) -> Option<(abi::FluidStockAmount, Vec<Tank>)> {
    let state = world.get_block_state_id_if_loaded(&content::block_pos(query.position))?;
    if state.as_u32() != query.state {
        return None;
    }
    // SAFETY: the requested base ID was already bounded and validated.
    let wanted = unsafe { query.fluid.str() };
    let Some(owner) = content::block_owner(state.to_block()) else {
        if !matches!(
            state.to_block().name,
            "cauldron" | "water_cauldron" | "lava_cauldron"
        ) {
            return Some((UNSUPPORTED, Vec::new()));
        }
        if query.incarnation != 0 {
            return None;
        }
        let (id, stored) = super::vanilla_tank(state)?;
        let amount = if id == wanted { stored } else { 0 };
        return Some((
            abi::FluidStockAmount {
                status: abi::FLUID_STOCK_LOADED,
                bank: query.position,
                amount: 0,
            },
            vec![Tank {
                fluid: (amount != 0).then(|| Fluid {
                    id: id.to_owned(),
                    components: Vec::new(),
                }),
                amount,
                capacity: 1_000,
            }],
        ));
    };
    let table = crate::services::lookup(&format!("{owner}:fluid_stock_view"), STOCK_VERSION);
    // SAFETY: the service's size header is stable; old exact-only providers do not opt in.
    if table.is_null() || unsafe { table.cast::<usize>().read() } < size_of::<StockTableV2>() {
        return Some((UNSUPPORTED, Vec::new()));
    }
    validate_provider(world, query, state.as_u32())?;
    let mut result = REFUSED;
    let tanks = inspect_tanks(|context, visit| {
        result = content::without_tick_owner(|| {
            // SAFETY: the sized provider is synchronous and the world/request are lent here.
            unsafe { ((*table.cast::<StockTableV2>()).variants)(raw, query, context, visit) }
        });
        result.status == abi::FLUID_STOCK_LOADED
    });
    if result.status == abi::FLUID_STOCK_UNSUPPORTED {
        return Some((UNSUPPORTED, Vec::new()));
    }
    let tanks = tanks?;
    if !owned_bank(world, result.bank, owner)
        || tanks
            .iter()
            .filter_map(|tank| tank.fluid.as_ref())
            .any(|fluid| {
                fluid.id != wanted
                    || (!fluid.components.is_empty()
                        && content::read_nbt(&fluid.components).is_none())
            })
    {
        return None;
    }
    Some((result, tanks))
}

//! Exact measures from loaded, native or explicitly opted-in physical banks.
use std::ptr;

use moddedmc_api::{
    abi::{self, Pos, WorldRef},
    services::fluid_handlers::{STOCK_VERSION, StockTable},
};
use pumpkin_core::world::World;

use crate::{block_output, containers::mixed::linked_world_server, content};

pub static TABLE: abi::FluidStockViewV1 = abi::FluidStockViewV1 {
    size: size_of::<abi::FluidStockViewV1>(),
    read,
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
    // SAFETY: the calling mod borrows the loaded worlds and exact resource descriptor.
    let (Some(origin), Some(world), Some(request)) = (unsafe {
        (
            content::world(caller),
            content::world(raw),
            request.as_ref(),
        )
    }) else {
        return REFUSED;
    };
    if !content::in_world_tick(caller)
        || linked_world_server(origin, world).is_none()
        || !valid(request)
    {
        return REFUSED;
    }
    // Never wait on another dimension or lend it the caller's owner context.
    let _borrowed = if ptr::eq(origin, world) {
        None
    } else {
        let Some(gate) = world.try_entity_checkpoint() else {
            return REFUSED;
        };
        Some(gate)
    };
    observed(raw, world, request).unwrap_or(REFUSED)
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
    let (current, incarnation, nbt) = world.content_entity_snapshot(&site)?;
    // SAFETY: the optional entity decoder only reads the validated immutable input span.
    let expected = block_output::optional_entity(query.expected).flatten()?;
    if current != state || incarnation != query.incarnation || nbt != expected {
        return None;
    }
    let result = content::without_tick_owner(|| {
        // SAFETY: this owner registered the checked offset and borrows its exact read request.
        unsafe { ((*table.cast::<StockTable>()).read)(raw, query) }
    });
    match result.status {
        abi::FLUID_STOCK_UNSUPPORTED => return Some(UNSUPPORTED),
        abi::FLUID_STOCK_LOADED => {}
        _ => return None,
    }
    let bank = world.get_block_state_id_if_loaded(&content::block_pos(result.bank))?;
    (content::block_owner(bank.to_block()) == Some(owner)).then_some(result)
}

//! Context-rich native player placement, replacement and state support registration.
use std::{marker::PhantomData, sync::OnceLock};

use super::{WORLD_TABLE, World};
use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, guard, require_interface, s};

#[derive(Clone, Copy)]
pub struct BlockPlacement(&'static abi::BlockPlacementV1);

pub struct Context<'a> {
    pub world: World<'a>,
    pub hit: abi::PlacementContext,
}

pub type Select = fn(Context<'_>) -> Option<u32>;
pub type CanReplace = fn(Context<'_>) -> bool;
static SELECT: OnceLock<Select> = OnceLock::new();
static REPLACE: OnceLock<CanReplace> = OnceLock::new();

pub fn require() -> Result<BlockPlacement, InterfaceUnavailable> {
    super::require()?;
    // SAFETY: this is the version-one placement table.
    unsafe { require_interface(abi::BLOCK_PLACEMENT, 1) }.map(BlockPlacement)
}

fn context<'a>(hit: &'a abi::PlacementContext) -> Option<Context<'a>> {
    Some(Context {
        world: World {
            raw: hit.world,
            api: *WORLD_TABLE.get()?,
            scope: PhantomData,
        },
        hit: *hit,
    })
}

unsafe extern "C" fn select(hit: *const abi::PlacementContext) -> u32 {
    guard("native placement", abi::UNLOADED_STATE, || {
        // SAFETY: the context and world live for this synchronous callback.
        let Some(hit) = (unsafe { hit.as_ref() }).and_then(context) else {
            return abi::UNLOADED_STATE;
        };
        SELECT
            .get()
            .and_then(|callback| callback(hit))
            .unwrap_or(abi::UNLOADED_STATE)
    })
}

unsafe extern "C" fn can_replace(hit: *const abi::PlacementContext) -> bool {
    guard("native replacement", false, || {
        // SAFETY: the context and world live for this synchronous callback.
        let Some(hit) = (unsafe { hit.as_ref() }).and_then(context) else {
            return false;
        };
        REPLACE.get().is_some_and(|callback| callback(hit))
    })
}

impl BlockPlacement {
    /// Callbacks must only read world state; the engine owns placement, collision and consumption.
    /// One callback pair per mod, dispatching by default_state as needed.
    pub fn set(
        self,
        reg: &mut Registry<'_>,
        block: &str,
        choose: Select,
        replace: CanReplace,
        schedule_water_updates: bool,
    ) -> Result<(), RegistrationError> {
        if !std::ptr::fn_addr_eq(*SELECT.get_or_init(|| choose), choose)
            || !std::ptr::fn_addr_eq(*REPLACE.get_or_init(|| replace), replace)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        // SAFETY: registration and identifier are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.set)(
                reg.reg,
                s(block),
                select,
                can_replace,
                schedule_water_updates,
            )
        })
    }

    pub fn set_face_support(
        self,
        reg: &mut Registry<'_>,
        state: &str,
        mask: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and selector are borrowed for the call.
        RegistrationError::from_code(unsafe { (self.0.set_face_support)(reg.reg, s(state), mask) })
    }

    pub fn set_water_fill(
        self,
        reg: &mut Registry<'_>,
        state: &str,
        allowed: bool,
    ) -> Result<(), RegistrationError> {
        // SAFETY: registration and selector are borrowed for the call.
        RegistrationError::from_code(unsafe { (self.0.set_water_fill)(reg.reg, s(state), allowed) })
    }
}

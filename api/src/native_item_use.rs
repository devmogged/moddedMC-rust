//! Opt-in ordinary use of native items and an exact physical-hand exchange.
use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, Entity},
    guard, require_interface,
};

pub struct Use<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub stack_nbt: &'a [u8],
    pub yaw: f32,
    pub pitch: f32,
    pub main_hand: bool,
}

impl Use<'_> {
    /// Debit one unit of the exact held stack before inserting the saved output.
    /// Overflow is dropped; creative retains the input unless explicitly requested.
    /// A failed comparison performs no mutation. Return true from the callback
    /// when the exchange succeeds to consume the ordinary native use.
    pub fn exchange(&self, output: &[u8], consume_creative: bool) -> bool {
        let Ok(NativeItemUse(table)) = require() else {
            return false;
        };
        // SAFETY: these handles and stack images are borrowed during the callback.
        unsafe {
            (table.exchange)(
                self.world.raw(),
                self.player.raw(),
                self.main_hand,
                abi::Str::new(self.stack_nbt),
                abi::Str::new(output),
                consume_creative,
            )
        }
    }
}

pub type Callback = fn(&Use<'_>) -> bool;
static CALLBACK: OnceLock<Callback> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct NativeItemUse(&'static abi::NativeItemUseV1);

pub fn require() -> Result<NativeItemUse, InterfaceUnavailable> {
    // SAFETY: request the complete published table.
    let table = unsafe { require_interface(abi::NATIVE_ITEM_USE, 1) }?;
    content::require()?;
    entities::require()?;
    Ok(NativeItemUse(table))
}

unsafe extern "C" fn dispatch(context: *const abi::NativeItemUseContext) -> bool {
    guard("native item use", false, || {
        // SAFETY: the host lends this context and the stack for this synchronous call.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        let (Some(world), Some(player), Some(callback)) = (
            World::borrowed(context.world),
            Entity::borrowed(context.player),
            CALLBACK.get(),
        ) else {
            return false;
        };
        callback(&Use {
            world,
            player,
            // SAFETY: the host keeps the stack bytes alive until this callback returns.
            stack_nbt: unsafe { context.stack.bytes() },
            yaw: context.yaw,
            pitch: context.pitch,
            main_hand: context.main_hand,
        })
    })
}

impl NativeItemUse {
    /// Register one callback per mod for the named native items. Returning false
    /// continues the normal item behavior. Block-use callbacks are unaffected.
    pub fn on_use(
        self,
        registry: &mut Registry<'_>,
        items: &[&str],
        callback: Callback,
    ) -> Result<(), RegistrationError> {
        if items.is_empty() {
            return Err(RegistrationError::InvalidDefinition);
        }
        CALLBACK
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for item in items {
            // SAFETY: registration and the ID are valid for this call.
            RegistrationError::from_code(unsafe {
                (self.0.on_use)(registry.reg, crate::s(item), dispatch)
            })?;
        }
        Ok(())
    }
}

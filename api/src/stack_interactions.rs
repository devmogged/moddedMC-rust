//! Item overrides for normal clicks in the player inventory and open containers.
use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{self, World},
    entities::{self, Entity},
    guard, require_interface, s,
};

#[derive(Clone, Copy)]
pub struct StackInteractions(&'static abi::StackInteractionsV1);

pub fn require() -> Result<StackInteractions, InterfaceUnavailable> {
    content::require()?;
    entities::require()?;
    // SAFETY: the host publishes the full v1 registration table.
    unsafe { require_interface(abi::STACK_INTERACTIONS, 1) }.map(StackInteractions)
}

/// Both replacements are complete saved stacks. Empty bytes clear that side.
pub struct Change {
    pub stack: Vec<u8>,
    pub other: Vec<u8>,
    /// Pass zero to skip the committed callback.
    pub event: u32,
}

pub trait Interaction {
    /// The registered stack is first, whether on the cursor or in the slot.
    /// This may run on a trial inventory. Do not cause side effects here.
    fn click(stack: &[u8], other: &[u8], on_cursor: bool, secondary: bool) -> Option<Change>;

    /// Feedback for a committed interaction. The menu is locked, so avoid inventory access.
    fn committed(_world: World<'_>, _player: Entity<'_>, _event: u32) {}
}

impl StackInteractions {
    pub fn register<T: Interaction>(
        self,
        reg: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn click<T: Interaction>(
            stack: abi::Str,
            other: abi::Str,
            on_cursor: bool,
            secondary: bool,
            ctx: *mut std::ffi::c_void,
            emit: abi::StackInteractionEmitFn,
        ) {
            guard("item stack click", (), || {
                // SAFETY: the host lends the two stack images and sink for this call.
                let (stack, other) = unsafe { (stack.bytes(), other.bytes()) };
                if let Some(change) = T::click(stack, other, on_cursor, secondary) {
                    // SAFETY: the sink copies both images synchronously.
                    unsafe {
                        emit(
                            ctx,
                            abi::Str::new(&change.stack),
                            abi::Str::new(&change.other),
                            change.event,
                        );
                    }
                }
            });
        }
        unsafe extern "C" fn committed<T: Interaction>(
            world: abi::WorldRef,
            player: abi::EntityRef,
            event: u32,
        ) {
            guard("item stack click feedback", (), || {
                if let (Some(world), Some(player)) =
                    (World::borrowed(world), Entity::borrowed(player))
                {
                    T::committed(world, player, event);
                }
            });
        }
        // SAFETY: the registration is live and both callbacks have process lifetime.
        RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, s(item), click::<T>, committed::<T>)
        })
    }
}

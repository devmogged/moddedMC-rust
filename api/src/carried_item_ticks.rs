//! Observe mod items carried in a player's server inventory.

use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi, content::World, entities::Entity,
    guard, require_interface,
};

#[derive(Clone, Copy)]
pub struct CarriedItemTicks(&'static abi::CarriedItemTicksV1);

pub struct InventoryTick<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub item: &'a str,
    /// Slots 0–35 are the main inventory, 36–39 are feet to head, and 40 is offhand.
    pub slot: u32,
    pub count: u32,
}

pub trait CarriedItem {
    fn inventory_tick(event: InventoryTick<'_>);
}

pub fn require() -> Result<CarriedItemTicks, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: this is the complete v1 table for the named capability.
    unsafe { require_interface(abi::CARRIED_ITEM_TICKS, 1) }.map(CarriedItemTicks)
}

impl CarriedItemTicks {
    /// Register one callback for a staged content item or block item the mod owns.
    /// Called once per matching occupied slot from the tick's inventory snapshot.
    pub fn register<I: CarriedItem>(
        self,
        registry: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn inventory_tick<I: CarriedItem>(
            world: abi::WorldRef,
            player: abi::EntityRef,
            item: abi::Str,
            slot: u32,
            count: u32,
        ) {
            guard("carried item tick", (), || {
                let (Some(world), Some(player)) =
                    (World::borrowed(world), Entity::borrowed(player))
                else {
                    return;
                };
                // SAFETY: the host borrows a registry ID for the callback.
                let item = unsafe { item.str() };
                I::inventory_tick(InventoryTick {
                    world,
                    player,
                    item,
                    slot,
                    count,
                });
            });
        }
        // SAFETY: the registrar and ID are borrowed, and the trampoline is static.
        RegistrationError::from_code(unsafe {
            (self.0.register)(registry.reg, item.into(), inventory_tick::<I>)
        })
    }
}

/// Immutable real item from a physically worn registered container. It has
/// no ordinary player slot; an observer cannot mutate a virtual detached stack.
pub struct NestedWearerTick<'a> {
    pub world: World<'a>,
    pub player: Entity<'a>,
    pub item: &'a str,
    pub stack: &'a [u8],
    pub count: u32,
}

pub trait NestedWearerObserver {
    fn observe(event: NestedWearerTick<'_>);
}

#[derive(Clone, Copy)]
pub struct NestedWearerObservers(&'static abi::NestedWearerObserversV1);

pub fn require_nested_wearer_observers() -> Result<NestedWearerObservers, InterfaceUnavailable> {
    crate::content::require()?;
    crate::entities::require()?;
    // SAFETY: this is the complete fixed v1 table.
    unsafe { require_interface(abi::NESTED_WEARER_OBSERVERS, 1) }.map(NestedWearerObservers)
}

impl NestedWearerObservers {
    /// Register an explicit wearer effect for a staged owned item.
    pub fn register<I: NestedWearerObserver>(
        self,
        registry: &mut Registry<'_>,
        item: &str,
    ) -> Result<(), RegistrationError> {
        unsafe extern "C" fn observe<I: NestedWearerObserver>(
            world: abi::WorldRef,
            player: abi::EntityRef,
            item: abi::Str,
            stack: abi::Str,
            count: u32,
        ) {
            guard("nested wearer item observer", (), || {
                let (Some(world), Some(player)) =
                    (World::borrowed(world), Entity::borrowed(player))
                else {
                    return;
                };
                I::observe(NestedWearerTick {
                    world,
                    player,
                    // SAFETY: the host lends the exact item ID and native stack
                    // image for this synchronous, read-only observation.
                    item: unsafe { item.str() },
                    stack: unsafe { stack.bytes() },
                    count,
                });
            });
        }
        // SAFETY: registration and ID are borrowed; trampoline is static.
        RegistrationError::from_code(unsafe {
            (self.0.register_observer)(registry.reg, item.into(), observe::<I>)
        })
    }

    /// Opt in a count-one owned item with a bounded native Container component.
    /// Only its actual occupied player chest slot is observed, after its
    /// normal inventory tick. No recursion, nonplayer or stack writeback.
    pub fn register_container(
        self,
        registry: &mut Registry<'_>,
        item: &str,
        slots: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration and item identifier are borrowed for the call.
        RegistrationError::from_code(unsafe {
            (self.0.register_container)(registry.reg, item.into(), slots)
        })
    }
}

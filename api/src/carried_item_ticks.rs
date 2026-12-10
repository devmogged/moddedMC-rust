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

//! Add-on standard-gauge track registration and lifecycle.
use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{ContentEvent, World},
    interaction::{UseOnBlock, UseResult},
    services,
};

pub const NAME: &str = "create:tracks";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// reg, block/item ID, display name, material ID, block model prefix, item model.
    pub register:
        unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, abi::Str, abi::Str) -> i32,
    pub events: abi::ContentTick,
    pub use_item: abi::UseOnBlockFn,
}

#[derive(Clone, Copy)]
pub struct Tracks(&'static Table);

pub fn require() -> Result<Tracks, InterfaceUnavailable> {
    // SAFETY: Create publishes this static C table under NAME and VERSION.
    unsafe { services::require(NAME, VERSION) }.map(Tracks)
}

pub struct StandardTrack<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub material: &'a str,
    pub model_prefix: &'a str,
    pub item_model: &'a str,
}

impl Tracks {
    /// Register the standard track states and their normal placement callback.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        track: &StandardTrack<'_>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and all definition strings are live until return.
        let result = unsafe {
            (self.0.register)(
                reg.reg,
                track.id.into(),
                track.name.into(),
                track.material.into(),
                track.model_prefix.into(),
                track.item_model.into(),
            )
        };
        RegistrationError::from_code(result)
    }

    /// Forward the track owner's content events from its tick callback.
    pub fn events(self, world: World<'_>, tick: u64, events: &[ContentEvent]) {
        // SAFETY: the callback borrows the world and the event array synchronously.
        unsafe { (self.0.events)(world.as_raw(), tick, events.as_ptr(), events.len()) };
    }

    /// Use a registered standard track through Create's track item behavior.
    pub fn use_item(self, context: &mut UseOnBlock<'_>) -> UseResult {
        context.forward(self.0.use_item)
    }
}

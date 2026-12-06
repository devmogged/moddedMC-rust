//! Add-on standard-gauge track registration and lifecycle.
use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{ContentEvent, World},
    interaction::{UseOnBlock, UseResult},
};

pub const NAME: &str = "create:tracks";
pub const VERSION: u32 = 1;

type RegisterTrack =
    unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, abi::Str, abi::Str) -> i32;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// reg, block/item ID, display name, material ID, block model prefix, item model.
    pub register: RegisterTrack,
    pub events: abi::ContentTick,
    pub use_item: abi::UseOnBlockFn,
    pub register_without_collision: RegisterTrack,
}

#[derive(Clone, Copy)]
pub struct Tracks(InterfacePrefix<Table>);

pub fn require() -> Result<Tracks, InterfaceUnavailable> {
    // SAFETY: Create publishes this static C table under NAME and VERSION.
    unsafe {
        InterfacePrefix::require(
            NAME,
            VERSION,
            std::mem::offset_of!(Table, register_without_collision),
        )
    }
    .map(Tracks)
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
        // SAFETY: the validated prefix contains register.
        let register = unsafe { (&raw const (*self.0.ptr).register).read() };
        Self::register_using(register, reg, track)
    }

    /// Require support for tracks with empty collision geometry.
    pub fn require_without_collision(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, register_without_collision))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.register_without_collision",
                version: VERSION,
            })
    }

    /// Register a track whose state supplies no collision geometry.
    pub fn register_without_collision(
        self,
        reg: &mut Registry<'_>,
        track: &StandardTrack<'_>,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(Table, register_without_collision))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: upto checked the complete appended field.
        let register = unsafe { (&raw const (*table).register_without_collision).read() };
        Self::register_using(register, reg, track)
    }

    fn register_using(
        register: RegisterTrack,
        reg: &mut Registry<'_>,
        track: &StandardTrack<'_>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the provider borrows the registrar and strings synchronously.
        let result = unsafe {
            register(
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
        unsafe {
            ((&raw const (*self.0.ptr).events).read())(
                world.as_raw(),
                tick,
                events.as_ptr(),
                events.len(),
            )
        };
    }

    /// Use a registered standard track through Create's track item behavior.
    pub fn use_item(self, context: &mut UseOnBlock<'_>) -> UseResult {
        // SAFETY: the validated prefix contains use_item.
        let callback = unsafe { (&raw const (*self.0.ptr).use_item).read() };
        context.forward(callback)
    }
}

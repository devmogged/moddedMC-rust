//! Add-on track registration and lifecycle.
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
    /// reg, block ID, display name, graph material, piece model root.
    pub register_mixed_crossing:
        unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, abi::Str) -> i32,
    /// reg, block/item ID, display name, material ID, block model prefix, item model, gauge, collision.
    pub register_gauged: unsafe extern "C" fn(
        abi::Reg,
        abi::Str,
        abi::Str,
        abi::Str,
        abi::Str,
        abi::Str,
        u8,
        bool,
    ) -> i32,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Gauge {
    Standard = 0,
    Narrow = 1,
    Wide = 2,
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

    /// Require support for a block with two independently oriented track pieces.
    pub fn require_mixed_crossing(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, register_mixed_crossing))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.register_mixed_crossing",
                version: VERSION,
            })
    }

    /// Register the add-on-owned mixed crossing and its saved material-pair format.
    pub fn register_mixed_crossing(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        name: &str,
        graph_material: &str,
        model_root: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(Table, register_mixed_crossing))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the checked field exists and the registrar and strings are live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).register_mixed_crossing).read())(
                reg.reg,
                id.into(),
                name.into(),
                graph_material.into(),
                model_root.into(),
            )
        })
    }

    pub fn require_gauges(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, register_gauged))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.register_gauged",
                version: VERSION,
            })
    }

    /// Register a material with its rail gauge and collision behavior.
    pub fn register_gauged(
        self,
        reg: &mut Registry<'_>,
        track: &StandardTrack<'_>,
        gauge: Gauge,
        has_collision: bool,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(Table, register_gauged))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the gauge field is present and the provider borrows the registrar and strings.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).register_gauged).read())(
                reg.reg,
                track.id.into(),
                track.name.into(),
                track.material.into(),
                track.model_prefix.into(),
                track.item_model.into(),
                gauge as u8,
                has_collision,
            )
        })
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

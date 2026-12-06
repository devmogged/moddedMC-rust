//! Native Create sliding and folding doors with add-on supplied models.
use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{ContentEvent, World},
    services,
};

pub const NAME: &str = "create:doors";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// Registrar, ID, display name, block model root, item model, display model root, folding.
    pub register: unsafe extern "C" fn(
        abi::Reg,
        abi::Str,
        abi::Str,
        abi::Str,
        abi::Str,
        abi::Str,
        bool,
    ) -> i32,
    pub events: abi::ContentTick,
}

/// Model roots include the namespace and end in a slash.
pub struct Door<'a> {
    pub id: &'a str,
    pub display_name: &'a str,
    pub block_models: &'a str,
    pub item_model: &'a str,
    pub display_models: &'a str,
    pub folding: bool,
}

#[derive(Clone, Copy)]
pub struct Doors(&'static Table);

pub fn require() -> Result<Doors, InterfaceUnavailable> {
    // SAFETY: Create publishes the immutable table under this name and version.
    unsafe { services::require(NAME, VERSION) }.map(Doors)
}

impl Doors {
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        door: &Door<'_>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registrar and strings are live for this registration call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(
                registry.reg,
                door.id.into(),
                door.display_name.into(),
                door.block_models.into(),
                door.item_model.into(),
                door.display_models.into(),
                door.folding,
            )
        })
    }

    pub fn events(self, world: World<'_>, tick: u64, events: &[ContentEvent]) {
        // SAFETY: the event array and world are borrowed for this synchronous call.
        unsafe { (self.0.events)(world.as_raw(), tick, events.as_ptr(), events.len()) };
    }
}

//! Create kinetic flywheels with add-on supplied models.
use crate::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{ContentEvent, World},
    interaction::{UseOnBlock, UseResult},
    services,
};

pub const NAME: &str = "create:flywheels";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register: unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, abi::Str) -> i32,
    pub events: abi::ContentTick,
    pub apply_recipe: abi::UseOnBlockFn,
}

#[derive(Clone, Copy)]
pub struct Flywheels(&'static Table);

pub fn require() -> Result<Flywheels, InterfaceUnavailable> {
    // SAFETY: Create publishes this immutable table under the advertised version.
    unsafe { services::require(NAME, VERSION) }.map(Flywheels)
}

impl Flywheels {
    /// The moving model is a direct item model ID for a Y-axis flywheel.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        name: &str,
        block_model: &str,
        moving_model: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the caller lends the live registrar and model IDs during this call.
        RegistrationError::from_code(unsafe {
            (self.0.register)(
                registry.reg,
                id.into(),
                name.into(),
                block_model.into(),
                moving_model.into(),
            )
        })
    }

    pub fn events(self, world: World<'_>, time: u64, events: &[ContentEvent]) {
        // SAFETY: the world and events remain borrowed until the call returns.
        unsafe { (self.0.events)(world.as_raw(), time, events.as_ptr(), events.len()) };
    }

    /// Try a Create item application using a held item owned by the add-on.
    pub fn apply_recipe(self, context: &mut UseOnBlock<'_>) -> UseResult {
        context.forward(self.0.apply_recipe)
    }
}

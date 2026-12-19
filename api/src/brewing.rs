//! Native brewing stand recipes and effects for named potion contents.
use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

pub struct Brewing(&'static abi::BrewingV1);
pub struct BrewingMatching(&'static abi::BrewingV2);
pub struct RegisteredBrewing(&'static abi::RegisteredBrewingV1);

pub fn require_matching() -> Result<BrewingMatching, InterfaceUnavailable> {
    // SAFETY: this is the version-two brewing lookup table.
    unsafe { require_interface(abi::BREWING, 2) }.map(BrewingMatching)
}

impl BrewingMatching {
    /// Compute the built-in native winner without consuming either stack or firing an event.
    /// Inputs and result are full saved stack NBT; unsupported recipes return None.
    pub fn vanilla_result(
        &self,
        world: crate::content::World<'_>,
        input: &[u8],
        reagent: &[u8],
    ) -> Option<Vec<u8>> {
        lookup(self.0.vanilla_result, world, input, reagent)
    }
}

/// Negotiate the registered-only preview independently from the stock lookup.
pub fn require_registered() -> Result<RegisteredBrewing, InterfaceUnavailable> {
    // SAFETY: this is the published registered brewing version-one table.
    unsafe { require_interface(abi::REGISTERED_BREWING, 1) }.map(RegisteredBrewing)
}

impl RegisteredBrewing {
    /// Compute the registered native result without touching either stack.
    /// An exact saved input (including components) and reagent ID select the result.
    pub fn result(
        &self,
        world: crate::content::World<'_>,
        input: &[u8],
        reagent: &[u8],
    ) -> Option<Vec<u8>> {
        lookup(self.0.result, world, input, reagent)
    }
}

fn lookup(
    query: unsafe extern "C" fn(abi::WorldRef, abi::Str, abi::Str, abi::Sink) -> bool,
    world: crate::content::World<'_>,
    input: &[u8],
    reagent: &[u8],
) -> Option<Vec<u8>> {
    unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
        if key == 0 && !value.ptr.is_null() && (1..=abi::MAX_STACK_BYTES).contains(&value.len) {
            // SAFETY: the host calls back synchronously with a borrowed result.
            unsafe { *ctx.cast::<Vec<u8>>() = value.bytes().to_vec() };
        }
    }
    let mut bytes = Vec::new();
    let sink = abi::Sink {
        ctx: (&raw mut bytes).cast(),
        put: collect,
    };
    // SAFETY: the world, buffers and sink context are borrowed for this call.
    let ok = unsafe {
        query(
            world.raw(),
            abi::Str::new(input),
            abi::Str::new(reagent),
            sink,
        )
    };
    (ok && !bytes.is_empty()).then_some(bytes)
}

pub fn require() -> Result<Brewing, InterfaceUnavailable> {
    crate::content::require()?;
    // SAFETY: this is the published version-one table.
    unsafe { require_interface(abi::BREWING, 1) }.map(Brewing)
}

impl Brewing {
    /// Register a recipe matched by the whole input stack's item and components, ignoring count.
    /// The ingredient matches by item ID. Input and output are saved one-item stack compounds.
    pub fn add_recipe(
        &self,
        reg: &mut Registry<'_>,
        input: &[u8],
        ingredient: &str,
        output: &[u8],
    ) -> Result<(), RegistrationError> {
        // SAFETY: all buffers are borrowed during registration.
        RegistrationError::from_code(unsafe {
            (self.0.add_recipe)(
                reg.reg,
                abi::Str::new(input),
                s(ingredient),
                abi::Str::new(output),
            )
        })
    }

    /// Bind a native effect to a mod-owned PotionContents custom name.
    pub fn add_named_effect(
        &self,
        reg: &mut Registry<'_>,
        name: &str,
        effect: &str,
        duration: i32,
        amplifier: u8,
    ) -> Result<(), RegistrationError> {
        // SAFETY: both identifiers are borrowed during registration.
        RegistrationError::from_code(unsafe {
            (self.0.add_named_effect)(reg.reg, s(name), s(effect), duration, amplifier)
        })
    }
}

//! Pure snapshots and edits for the six ingredient slots of a Farmer's Delight pot.
use std::ffi::c_void;

use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "farmersdelight:pot_unpack";
pub const VERSION: u32 = 1;
pub const SLOTS: usize = 6;
pub const MAX_SAMPLES: usize = 32;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub read: unsafe extern "C" fn(abi::Str, abi::Sink) -> bool,
    pub compose: unsafe extern "C" fn(abi::Str, *const abi::Str, usize, abi::Sink) -> bool,
    pub recipes: unsafe extern "C" fn(*const abi::Str, usize, abi::Sink) -> bool,
    pub refresh: unsafe extern "C" fn(abi::WorldRef, Pos),
}

#[derive(Clone, Copy)]
pub struct PotUnpack(&'static Table);

pub fn require() -> Result<PotUnpack, InterfaceUnavailable> {
    // SAFETY: the named service publishes this immutable process-lifetime C table.
    unsafe { services::require(NAME, VERSION) }.map(PotUnpack)
}

impl PotUnpack {
    /// Read the exact saved stack in each ingredient slot. Empty entries are omitted.
    pub fn read(self, entity: &[u8]) -> Option<[Vec<u8>; SLOTS]> {
        let mut slots = std::array::from_fn(|_| Vec::new());
        let sink = abi::Sink {
            ctx: (&raw mut slots).cast(),
            put: slot,
        };
        // SAFETY: the input and sink context live through this synchronous call.
        unsafe { (self.0.read)(abi::Str::new(entity), sink) }.then_some(slots)
    }

    /// Compose a full replacement snapshot that credits only the supplied additions.
    /// The caller atomically commits it with the package debit.
    pub fn compose(self, entity: &[u8], additions: &[Vec<u8>; SLOTS]) -> Option<Vec<u8>> {
        let inputs: [abi::Str; SLOTS] = std::array::from_fn(|i| abi::Str::new(&additions[i]));
        let mut replacement = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut replacement).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the snapshot, addition array and output sink are borrowed for this call.
        unsafe { (self.0.compose)(abi::Str::new(entity), inputs.as_ptr(), inputs.len(), sink) }
            .then_some(replacement)
    }

    /// Each emitted JSON record contains a recipe ID and one sample bitmask per ingredient.
    /// A set bit indicates acceptance of the item ID at that position in samples.
    pub fn recipes(self, samples: &[&str]) -> Option<Vec<Vec<u8>>> {
        if !(1..=MAX_SAMPLES).contains(&samples.len()) {
            return None;
        }
        let input: Vec<_> = samples.iter().map(|item| abi::Str::from(*item)).collect();
        let mut output = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: recipe,
        };
        // SAFETY: all sampled IDs and the sink are available for this synchronous call.
        unsafe { (self.0.recipes)(input.as_ptr(), input.len(), sink) }.then_some(output)
    }

    pub fn refresh(self, world: World<'_>, pos: Pos) {
        // SAFETY: the provider borrows the world to publish the committed contents.
        unsafe { (self.0.refresh)(world.raw(), pos) };
    }
}

unsafe extern "C" fn slot(ctx: *mut c_void, key: u64, bytes: abi::Str) {
    // SAFETY: PotUnpack::read supplies the fixed slot array and the provider lends bytes.
    let slots = unsafe { &mut *ctx.cast::<[Vec<u8>; SLOTS]>() };
    if let Some(output) = key
        .try_into()
        .ok()
        .and_then(|key: usize| slots.get_mut(key))
        && (1..=abi::MAX_STACK_BYTES).contains(&bytes.len)
    {
        // SAFETY: the saved bytes are live until this synchronous sink returns.
        *output = unsafe { bytes.bytes() }.to_vec();
    }
}

unsafe extern "C" fn recipe(ctx: *mut c_void, _: u64, bytes: abi::Str) {
    // SAFETY: PotUnpack::recipes supplies this vector for the duration of the callback.
    let recipes = unsafe { &mut *ctx.cast::<Vec<Vec<u8>>>() };
    if (1..=4096).contains(&bytes.len) {
        // SAFETY: the provider lends the JSON record for this copy.
        recipes.push(unsafe { bytes.bytes() }.to_vec());
    }
}

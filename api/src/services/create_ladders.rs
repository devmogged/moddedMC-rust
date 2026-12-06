//! Shared placement assistance for Create and add-on metal ladders.
use crate::{
    InterfaceUnavailable, Pos, abi,
    interaction::{BlockUseResult, UseBlock},
    services,
};

pub const NAME: &str = "create:ladders";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub use_block: abi::UseBlockFn,
    pub assisted_state: extern "C" fn(Pos) -> u32,
}

#[derive(Clone, Copy)]
pub struct Ladders(&'static Table);

pub fn require() -> Result<Ladders, InterfaceUnavailable> {
    // SAFETY: Create supplies a process-lifetime table under NAME and VERSION.
    unsafe { services::require(NAME, VERSION) }.map(Ladders)
}

impl Ladders {
    pub fn use_block(self, context: &mut UseBlock<'_>) -> BlockUseResult {
        // SAFETY: the validated service uses the standard block-use ABI.
        match unsafe { context.forward(self.0.use_block) } {
            abi::USE_SUCCESS => BlockUseResult::Success,
            abi::USE_CONSUME => BlockUseResult::Consume,
            abi::USE_FAIL => BlockUseResult::Fail,
            abi::USE_TRY_EMPTY_HAND => BlockUseResult::TryEmptyHand,
            _ => BlockUseResult::Pass,
        }
    }

    pub fn assisted_state(self, pos: Pos) -> Option<u32> {
        let state = (self.0.assisted_state)(pos);
        (state != abi::UNLOADED_STATE).then_some(state)
    }
}

//! Recipe-eligible offers to Farmer's Delight's cutting board.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "farmersdelight:board";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub offer: unsafe extern "C" fn(abi::WorldRef, Pos, abi::Str, bool) -> u32,
}

#[derive(Clone, Copy)]
pub struct Boards(&'static Table);

pub fn require() -> Result<Boards, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify this immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(Boards)
}

impl Boards {
    /// Propose or commit a recipe-eligible offer. Returns the exact count accepted.
    pub fn offer(self, world: World<'_>, position: Pos, stack: &[u8], simulate: bool) -> u32 {
        // SAFETY: world and stack are borrowed only during the synchronous offer.
        unsafe { (self.0.offer)(world.raw(), position, abi::Str::new(stack), simulate) }
    }
}

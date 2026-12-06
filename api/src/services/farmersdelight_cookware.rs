//! Read and write automation slots in native Farmer's Delight cookware.
use crate::{InterfaceUnavailable, Pos, abi, content::World, services};

pub const NAME: &str = "farmersdelight:cookware";
pub const VERSION: u32 = 1;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub insert: unsafe extern "C" fn(abi::WorldRef, Pos, abi::Str, bool) -> u32,
    pub extract: unsafe extern "C" fn(abi::WorldRef, Pos, u32, abi::Str, abi::Sink) -> bool,
}

#[repr(C)]
pub struct PortionsTable {
    pub base: Table,
    pub replace_portion:
        unsafe extern "C" fn(abi::WorldRef, Pos, abi::Str, bool, abi::Sink) -> bool,
}

#[derive(Clone, Copy)]
pub struct Portions(&'static PortionsTable);

pub fn require_portions() -> Result<Portions, InterfaceUnavailable> {
    // SAFETY: the length check covers the complete append-only table.
    unsafe { services::require(NAME, VERSION) }.map(Portions)
}

impl Portions {
    /// Replace the last portion's block with a whole one and return the removed serving.
    pub fn replace(
        self,
        world: World<'_>,
        pos: Pos,
        stack: &[u8],
        simulate: bool,
    ) -> Option<Vec<u8>> {
        let mut output = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the world, offered stack and sink remain live for this call.
        unsafe { (self.0.replace_portion)(world.raw(), pos, abi::Str::new(stack), simulate, sink) }
            .then_some(output)
    }
}

#[derive(Clone, Copy)]
pub struct Cookware(&'static Table);

pub fn require() -> Result<Cookware, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify this immutable process-lifetime table.
    unsafe { services::require(NAME, VERSION) }.map(Cookware)
}

impl Cookware {
    /// Offer a stove ingredient, skillet ingredient or pot container.
    pub fn insert(self, world: World<'_>, pos: Pos, stack: &[u8], simulate: bool) -> u32 {
        // SAFETY: the world and stack remain live through the synchronous call.
        unsafe { (self.0.insert)(world.raw(), pos, abi::Str::new(stack), simulate) }
    }

    /// Peek at pot servings, or take them if their item and components match the expected stack.
    pub fn extract(
        self,
        world: World<'_>,
        pos: Pos,
        count: u32,
        expected: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        let mut result = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut result).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the stack, sink and world are borrowed through this call only.
        unsafe {
            (self.0.extract)(
                world.raw(),
                pos,
                count,
                abi::Str::new(expected.unwrap_or_default()),
                sink,
            )
        }
        .then_some(result)
    }
}

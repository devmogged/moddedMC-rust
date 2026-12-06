//! Loaded dimensions and the dimension of a command source.

use std::mem::offset_of;

use crate::{Command, InterfacePrefix, InterfaceUnavailable, abi, s};

pub use abi::DimensionBounds;

#[derive(Clone, Copy)]
pub struct World(InterfacePrefix<abi::WorldV1>);

pub fn require() -> Result<World, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:world v1.
    unsafe { InterfacePrefix::require(abi::WORLD, 1, offset_of!(abi::WorldV1, selection_bounds)) }
        .map(World)
}

impl World {
    pub fn dimensions(self) -> impl Iterator<Item = &'static str> {
        // SAFETY: dimension names are static.
        (0..)
            .map(move |index| unsafe { ((&raw const (*self.0.ptr).dimension).read())(index).str() })
            .take_while(|name| !name.is_empty())
    }

    pub fn command_dimension(self, command: &Command<'_>) -> Option<&'static str> {
        // SAFETY: the source is live for the call and dimension names are static.
        let name =
            unsafe { ((&raw const (*self.0.ptr).command_dimension).read())(command.source).str() };
        (!name.is_empty()).then_some(name)
    }

    pub fn selection_bounds(self, dimension: &str) -> Option<DimensionBounds> {
        let table = self.0.upto(offset_of!(abi::WorldV1, selection_bounds))?;
        let mut out = DimensionBounds::default();
        // SAFETY: the negotiated field, input and output are live for the synchronous call.
        unsafe { ((&raw const (*table).selection_bounds).read())(s(dimension), &raw mut out) }
            .then_some(out)
    }

    pub fn has_online_players(self, count: usize) -> Option<bool> {
        let table = self.0.upto(offset_of!(abi::WorldV1, has_online_players))?;
        // SAFETY: the negotiated field requires no borrowed state.
        Some(unsafe { ((&raw const (*table).has_online_players).read())(count) })
    }
}

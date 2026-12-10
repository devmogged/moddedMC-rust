//! Recipe catalog and placement for an explicitly opted-in managed inventory.
use std::sync::OnceLock;

use crate::{InterfacePrefix, InterfaceUnavailable, Player, abi, guard, inventory_menu::MenuKind};

#[derive(Clone, Copy)]
pub struct Books(InterfacePrefix<abi::ManagedRecipeBookV1>);

/// Return a UTF-8 JSON catalog of the current recipes for the opening context.
/// The callback must be read-only and must not open or mutate a menu.
pub type Catalog = fn(&[u8]) -> Option<Vec<u8>>;
static CATALOG: OnceLock<Catalog> = OnceLock::new();

pub struct Layout<'a> {
    pub inputs: &'a [u8],
    pub result: u8,
    pub container: Option<u8>,
}

pub fn require() -> Result<Books, InterfaceUnavailable> {
    // SAFETY: this is the complete published v1 named interface.
    unsafe {
        InterfacePrefix::require(
            abi::MANAGED_RECIPE_BOOK,
            1,
            size_of::<abi::ManagedRecipeBookV1>(),
        )
    }
    .map(Books)
}

impl Books {
    /// Attach once after opening the exact managed inventory. The host queries
    /// the provider again after a datapack reload and owns all recipe placement.
    pub fn attach(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        layout: Layout<'_>,
        catalog: Catalog,
    ) -> bool {
        if !std::ptr::fn_addr_eq(*CATALOG.get_or_init(|| catalog), catalog) {
            return false;
        }
        let layout = abi::ManagedRecipeBookLayout {
            inputs: layout.inputs.as_ptr(),
            input_count: layout.inputs.len(),
            result: layout.result,
            container: layout.container.map_or(-1, i16::from),
        };
        // SAFETY: all handles, layout and its slots are borrowed for this call.
        unsafe {
            ((&raw const (*self.0.ptr).attach).read())(
                player.raw,
                kind.0,
                inventory,
                &raw const layout,
                dispatch,
            )
        }
    }
}

unsafe extern "C" fn dispatch(context: abi::Str, out: abi::Sink) -> bool {
    guard("managed recipe catalog", false, || {
        // SAFETY: context is borrowed from the active managed menu until return.
        let Some(bytes) = CATALOG
            .get()
            .and_then(|catalog| catalog(unsafe { context.bytes() }))
        else {
            return false;
        };
        // SAFETY: the host's sink consumes the borrowed bytes synchronously.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(&bytes)) };
        true
    })
}

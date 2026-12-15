//! A companion-only sample grid over a searchable managed catalogue.
//! All real items and controls stay on the original inventory menu.

use crate::{
    InterfaceUnavailable, Player, abi,
    inventory_menu::{GhostClick, MenuKind},
    native_screen::{Layout, Texture},
    require_interface,
};

#[derive(Clone, Copy)]
pub struct Panels(&'static abi::CataloguePanelV1);

pub fn require() -> Result<Panels, InterfaceUnavailable> {
    // SAFETY: the host publishes this independent size-checked v1 table.
    unsafe { require_interface(abi::CATALOGUE_PANEL, 1) }.map(Panels)
}

pub struct Page<'a> {
    pub layout: Layout<'a>,
    pub texture: Option<Texture<'a>>,
    /// First item X and Y, columns and rows.
    pub grid: [u16; 4],
    /// Search field X, Y and width.
    pub search: [u16; 3],
    /// Existing previous and next control slots.
    pub scroll: [u8; 2],
}

impl Panels {
    pub fn available(self, player: &Player<'_>) -> bool {
        // SAFETY: the caller lends the player until return.
        unsafe { (self.0.available)(player.raw) }
    }

    /// Present the current page after opening or refreshing the native menu.
    /// Keep the layout fixed through refreshes. Each sample pairs a saved display
    /// stack with its exact available stock. On failure, page the physical menu.
    pub fn show<'a>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        page: Page<'_>,
        samples: impl IntoIterator<Item = (&'a [u8], u64)>,
    ) -> bool {
        let samples: Vec<_> = samples
            .into_iter()
            .take(abi::MAX_CATALOGUE_CELLS + 1)
            .map(|(stack, total)| abi::CatalogueSample {
                stack: abi::Str::new(stack),
                total,
            })
            .collect();
        let texture = page.texture.as_ref().map(Texture::raw);
        let raw = abi::CataloguePage {
            layout: page.layout.raw(),
            texture: texture
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
            grid: page.grid,
            search: page.search,
            scroll: page.scroll,
            samples: samples.as_ptr(),
            count: samples.len(),
        };
        // SAFETY: all descriptors and their backing storage live through this synchronous call.
        unsafe { (self.0.show)(player.raw, kind.0, inventory, &raw const raw) }
    }
}

impl GhostClick<'_> {
    /// Zero-based row-major index for a panel click, including an empty deposit cell.
    pub fn panel_cell(&self) -> Option<usize> {
        self.slot?
            .checked_sub(abi::CATALOGUE_CELL)
            .filter(|i| *i < abi::MAX_CATALOGUE_CELLS)
    }
}

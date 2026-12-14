//! Opt in to crafting recipe transfers from a viewer on an open managed menu.
use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, Player, abi, content::World, guard, inventory_menu::MenuKind,
    require_interface,
};

/// Server-resolved ingredients in the viewer's 3×3 layout, row by row.
/// Empty cells must stay empty. The mod owns inventory movement and crafting.
pub struct Recipe<'a> {
    pub id: &'a str,
    pub cells: [Vec<&'a str>; 9],
}

pub type Transfer = fn(World<'_>, &Player<'_>, u64, Recipe<'_>);
static TRANSFER: OnceLock<Transfer> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct Transfers(&'static abi::ManagedRecipeTransferV1);

pub fn require() -> Result<Transfers, InterfaceUnavailable> {
    // SAFETY: this is the published, complete v1 interface.
    unsafe { require_interface(abi::MANAGED_RECIPE_TRANSFER, 1) }.map(Transfers)
}

impl Transfers {
    /// Bind one callback per mod. A client without a companion keeps the stock menu.
    pub fn attach(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        callback: Transfer,
    ) -> bool {
        if !std::ptr::fn_addr_eq(*TRANSFER.get_or_init(|| callback), callback) {
            return false;
        }
        // SAFETY: the host borrows the player and the trampoline is static.
        unsafe { (self.0.attach)(player.raw, kind.0, inventory, dispatch) }
    }
}

unsafe extern "C" fn dispatch(
    world: abi::WorldRef,
    player: abi::PlayerRef,
    inventory: u64,
    id: abi::Str,
    cells: *const [abi::ManagedRecipeCell; 9],
) {
    guard("managed recipe transfer", (), || {
        let (Some(world), Some(player), Some(callback), Some(cells)) = (
            World::borrowed(world),
            Player::new(player),
            TRANSFER.get(),
            // SAFETY: the host lends the nine cells for this callback.
            unsafe { cells.as_ref() },
        ) else {
            return;
        };
        // SAFETY: all names are borrowed from the server's recipe snapshot.
        let id = unsafe { id.str() };
        let mut input = std::array::from_fn(|_| Vec::new());
        for (out, cell) in input.iter_mut().zip(cells) {
            if cell.count != 0 {
                // SAFETY: the ABI provides exactly count strings for a nonempty slot.
                let names = unsafe { std::slice::from_raw_parts(cell.alternatives, cell.count) };
                // SAFETY: the strings live as long as the slots above.
                out.extend(names.iter().map(|name| unsafe { name.str() }));
            }
        }
        callback(world, &player, inventory, Recipe { id, cells: input });
    });
}

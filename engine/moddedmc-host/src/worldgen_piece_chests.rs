//! Freeze piece-local loot declarations only after their owning mods load.
use std::{io, sync::Mutex};

use moddedmc_api::abi::{self, Pos, Reg, Str, code};
use pumpkin_world::generation::structure::piece_chests;

pub use piece_chests::PieceChest;

pub static TABLE: abi::WorldgenPieceChestsV1 = abi::WorldgenPieceChestsV1 {
    size: size_of::<abi::WorldgenPieceChestsV1>(),
    register,
};

static PENDING: Mutex<Vec<PieceChest>> = Mutex::new(Vec::new());

unsafe extern "C" fn register(reg: Reg, piece: Str, local: Pos, loot_table: Str) -> i32 {
    if crate::native::SERVER.get().is_some() || piece.len > 256 || loot_table.len > 256 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: both identifiers are borrowed for this registration.
    let (piece, loot_table) = unsafe { (piece.str(), loot_table.str()) };
    if !crate::valid_resource_id(loot_table) {
        return code::INVALID_DEFINITION;
    }
    let Some(chest) = PieceChest::new(piece, [local.x, local.y, local.z], loot_table.to_owned())
    else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: reg belongs to the current mod's live staging context.
    let staging = unsafe { crate::native::staging(reg) };
    if staging
        .piece_chests
        .iter()
        .chain(crate::lock(&PENDING).iter())
        .any(|old| chest.overlaps(old))
    {
        return code::DUPLICATE_ID;
    }
    staging.piece_chests.push(chest);
    code::OK
}

pub fn commit(chests: Vec<PieceChest>) {
    crate::lock(&PENDING).extend(chests);
}

pub fn install() -> io::Result<()> {
    let chests = std::mem::take(&mut *crate::lock(&PENDING));
    if chests.is_empty() {
        return Ok(());
    }
    piece_chests::install(chests).map_err(io::Error::other)
}

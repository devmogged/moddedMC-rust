//! Quark's ImprovedSpongesModule.onUse: place a sponge *in* the hit water source.
//! The native sponge owns drainage, including waterlogged blocks and the configured limits.
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, block_output,
    content::{Content, World, WorldExtension},
    effects, mobs, native_item_use,
    player_transactions::{self, ArchiveEdit, CellEdit, SlotEdit},
    saved_data,
};
use serde::{Deserialize, Serialize};

use crate::{CONTENT, adjacent, change_count, exchange};

pub(crate) const ITEM: &str = "minecraft:sponge";
const MAX_PENDING: usize = 256;
static KEY: OnceLock<saved_data::Key> = OnceLock::new();
static RETRY: AtomicBool = AtomicBool::new(true);

#[derive(Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Wake {
    dimension: String,
    pos: [i32; 3],
    side: Option<u8>,
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    // A previously committed placement still needs its update if the module
    // is switched off between the crash and the first recovery boot.
    for ext in [
        WorldExtension::FluidId,
        WorldExtension::Signal,
        WorldExtension::Dimension,
    ] {
        content.require_extension(ext)?;
    }
    player_transactions::require_archive_transfers()?;
    saved_data::require()?;
    saved_data::require_checked()?;
    if crate::environmental_rules::place_on_water() {
        exchange::require_water_ray()?;
        player_transactions::require_archive_placement_transfers()?;
        effects::require()?;
    }
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = saved_data::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(reg, "sponge_wakeups")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)
}

fn decode(bytes: Option<&[u8]>) -> Option<Vec<Wake>> {
    let rows: Vec<Wake> = serde_json::from_slice(bytes.unwrap_or(b"[]")).ok()?;
    (rows.len() <= MAX_PENDING
        && rows
            .iter()
            .all(|w| !w.dimension.is_empty() && w.side.is_none_or(|side| side < 6)))
    .then_some(rows)
}

fn read(world: World<'_>) -> Option<Option<Vec<u8>>> {
    player_transactions::require_archive_transfers()
        .ok()?
        .read(world, *KEY.get()?)
}

impl Wake {
    // Player/cell publication alone does not invoke the vanilla sponge's
    // on-place callback. Notify from one still-wet neighbour, never replay the
    // item use, and leave unloaded work until its dimension and chunk return.
    fn done(&self, world: World<'_>, dry: u32) -> bool {
        let Some(side) = self.side else { return true };
        if world.dimension_id() != Some(self.dimension.as_str()) {
            return false;
        }
        let [x, y, z] = self.pos;
        let pos = Pos { x, y, z };
        let Some(state) = world.block_state(pos) else {
            return false;
        };
        if state != dry {
            return true;
        }
        let Some(next) = adjacent(pos, side) else {
            return false;
        };
        if world.block_state(next).is_none() {
            return false;
        }
        !world.is_water(next) || world.update_neighbors(next)
    }
}

fn finish(world: World<'_>, bytes: &[u8], mut rows: Vec<Wake>) -> Option<()> {
    let dry = CONTENT.get()?.state(ITEM)?;
    let n = rows.len();
    rows.retain(|row| !row.done(world, dry));
    if rows.len() != n {
        saved_data::require_checked()
            .ok()?
            .write(
                world,
                block_output::ArchiveEdit {
                    key: *KEY.get()?,
                    expected: Some(bytes),
                    replacement: &serde_json::to_vec(&rows).ok()?,
                },
            )
            .then_some(())?;
    }
    rows.is_empty().then_some(())
}

pub(crate) fn tick(world: World<'_>, tick: u64) {
    if !tick.is_multiple_of(10) || !RETRY.swap(false, Ordering::AcqRel) {
        return;
    }
    match read(world) {
        Some(None) => return,
        Some(Some(bytes)) => {
            let Some(rows) = decode(Some(&bytes)) else {
                moddedmc_api::error("quark: invalid pending sponge updates; preserving archive");
                return;
            };
            if rows.is_empty() || finish(world, &bytes, rows).is_some() {
                return;
            }
        }
        None => {}
    }
    RETRY.store(true, Ordering::Release);
}

pub(crate) fn place(action: &native_item_use::Use<'_>) -> Option<()> {
    let (world, player) = (action.world, action.player);
    let (pos, water) = exchange::water_ray(action)?;
    let [x, y, z] = [pos.x, pos.y, pos.z];
    let before = read(world)?;
    let mut rows = decode(before.as_deref())?;
    let dimension = world.dimension_id()?;
    if rows.len() == MAX_PENDING
        || rows
            .iter()
            .any(|w| w.dimension == dimension && w.pos == [x, y, z])
    {
        return None;
    }
    rows.push(Wake {
        dimension: dimension.to_owned(),
        pos: [x, y, z],
        side: (0..6).find(|&side| adjacent(pos, side).is_some_and(|p| world.is_water(p))),
    });
    let bytes = serde_json::to_vec(&rows).ok()?;
    let selected = u8::try_from(player.player_selected_slot()?)
        .ok()
        .filter(|s| *s < 9)?;
    let replacement = match mobs::require().ok()?.game_mode(player)? {
        0 => change_count(action.stack_nbt, -1)?,
        1 => action.stack_nbt.to_vec(),
        _ => return None,
    };
    let edit = ArchiveEdit {
        key: *KEY.get()?,
        expected: before.as_deref(),
        replacement: &bytes,
        slots: &[SlotEdit {
            slot: if action.main_hand {
                u32::from(selected)
            } else {
                40
            },
            expected: action.stack_nbt,
            replacement: &replacement,
        }],
        selected: action.main_hand.then_some(selected),
        selected_after: None,
        cursor: None,
        item: None,
    };
    let cell = CellEdit {
        position: pos,
        state: water,
        replacement_state: CONTENT.get()?.state(ITEM)?,
        incarnation: 0,
        expected: None,
        replacement: None,
    };
    // The host checks placement permission and native collision, then journals
    // this exact cell, the physical hand and its wake-up in one decision.
    player_transactions::require_archive_placement_transfers()
        .ok()?
        .place(world, player, edit, cell)
        .then_some(())?;
    if finish(world, &bytes, rows).is_none() {
        RETRY.store(true, Ordering::Release);
    }
    if let Ok(fx) = effects::require() {
        fx.play_sound(
            world,
            [x, y, z].map(|v| f64::from(v) + 0.5),
            "minecraft:block.sponge.place",
            abi::SOUND_BLOCKS,
            1.0,
            0.8,
        );
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_bounded_wakes_with_real_faces() {
        assert!(decode(None).unwrap().is_empty());
        let wake = |side| Wake {
            dimension: "minecraft:overworld".into(),
            pos: [-3, 42, 17],
            side,
        };
        let rows = [wake(None), wake(Some(5))];
        assert_eq!(
            decode(Some(&serde_json::to_vec(&rows).unwrap())).unwrap(),
            rows
        );
        assert!(decode(Some(&serde_json::to_vec(&[wake(Some(6))]).unwrap())).is_none());
        let excess: Vec<_> = (0..=MAX_PENDING).map(|_| wake(Some(0))).collect();
        assert!(decode(Some(&serde_json::to_vec(&excess).unwrap())).is_none());
        assert!(decode(Some(b"not a queue")).is_none());
    }
}

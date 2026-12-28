//! Loaded-column queries shared by the released Caves flight goals.
use std::sync::OnceLock;

use moddedmc_api::{Pos, abi::UNLOADED_STATE, content::World};

pub(crate) fn support_below(world: World<'_>, mut pos: Pos, bottom: i32) -> Option<Pos> {
    while pos.y > bottom && !world.block_solid(pos)? {
        pos.y -= 1;
    }
    Some(pos)
}

pub(crate) fn over_fluid_or_void(world: World<'_>, mut pos: Pos, bottom: i32) -> Option<bool> {
    static AIR: OnceLock<Option<[u32; 3]>> = OnceLock::new();
    let content = crate::CONTENT.get()?;
    let air = AIR
        .get_or_init(|| {
            Some([
                content.state("minecraft:air")?,
                content.state("minecraft:cave_air")?,
                content.state("minecraft:void_air")?,
            ])
        })
        .as_ref()?;
    // Sample the column in small loaded batches. Empty space does not require
    // any string lookups, even in a high chamber or in void.
    while pos.y > bottom {
        let len = usize::try_from((pos.y - bottom).min(16)).ok()?;
        let mut positions = [pos; 16];
        let mut states = [UNLOADED_STATE; 16];
        for (offset, p) in positions[..len].iter_mut().enumerate() {
            p.y -= offset as i32;
        }
        if !world.read(&positions[..len], &mut states[..len]) {
            return None;
        }
        for (&cell, &state) in positions[..len].iter().zip(&states) {
            if state == UNLOADED_STATE {
                return None;
            }
            if !air.contains(&state) {
                let desc = content.describe_state(state)?;
                return Some(
                    desc.split('[').next()? == "minecraft:vine"
                        || world.with_fluid_id(cell, |id| id != "minecraft:empty")?,
                );
            }
        }
        pos.y -= len as i32;
    }
    Some(true)
}

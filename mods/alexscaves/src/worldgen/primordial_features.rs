//! Cycad and Amber Monolith placement from Alex's Caves 2.0.2.

use moddedmc_api::{
    Pos, tags,
    worldgen_configured_features::{Context, Region},
};

use super::{block_id, has_tag, roll, shift};
use crate::CONTENT;

const UNMOVABLE: &str = "alexscaves:unmovable";

// Cycads may replace dry cells only, including when another mod has
// registered a liquid or a block retaining one. Unknown fluid evidence must
// not authorize replacement.
fn cycad_cell_allowed(
    replaceable: bool,
    fluid: impl FnOnce() -> Option<String>,
    block: impl FnOnce() -> Option<String>,
    unmovable: impl FnOnce(&str) -> bool,
) -> bool {
    replaceable
        && fluid().as_deref() == Some("minecraft:empty")
        && block().is_some_and(|id| id != "minecraft:lava" && !unmovable(&id))
}

pub(super) fn cycad(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let (Some(content), Ok(tags)) = (CONTENT.get(), tags::require()) else {
        return false;
    };
    let origin = context.origin;
    if !has_tag(tags, region, shift(origin, -1), "minecraft:dirt") {
        return false;
    }

    let [Some(trunk), Some(top)] =
        ["alexscaves:cycad[top=false]", "alexscaves:cycad[top=true]"].map(|id| content.state(id))
    else {
        return false;
    };
    let height = 1 + (region.next_float() * 2.5).ceil() as i32;
    for dy in 0..=height {
        let pos = shift(origin, dy);
        let Some(old) = region.read(pos) else {
            continue;
        };
        if cycad_cell_allowed(
            region.replaceable(pos),
            || region.fluid_at(pos).map(|(id, _)| id),
            || block_id(old),
            |id| tags.contains("block", UNMOVABLE, id),
        ) {
            region.replace(pos, old, if dy == height { top } else { trunk });
        }
    }
    true
}

pub(super) fn amber_monolith(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let mut pillar = context.origin;
    if !region.face_sturdy(shift(pillar, -1), 1) {
        return false;
    }
    let [
        Some(vertical),
        Some(monolith),
        Some(slab),
        Some(east_west),
        Some(north_south),
        Some(amber),
    ] = [
        "alexscaves:limestone_pillar[axis=y]",
        "alexscaves:amber_monolith",
        "alexscaves:limestone_slab[type=bottom,waterlogged=false]",
        "alexscaves:limestone_pillar[axis=x]",
        "alexscaves:limestone_pillar[axis=z]",
        "alexscaves:amber",
    ]
    .map(|id| content.state(id))
    else {
        return false;
    };

    let mut placed = 0;
    // The Java loops resample their upper bounds on each condition check.
    while placed < 4 + roll(region, 2) {
        set(region, pillar, vertical);
        pillar = shift(pillar, 1);
        placed += 1;
    }
    set(region, pillar, monolith);
    if roll(region, 2) != 0 {
        pillar = shift(pillar, 1);
        set(region, pillar, slab);
    }

    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    let is_air =
        |region: &Region<'_>, pos| region.read(pos).is_some_and(|s| air.contains(&Some(s)));
    let mut scattered = 0;
    while scattered < 4 + roll(region, 6) {
        let mut base = Pos {
            x: pillar.x + roll(region, 6) - 3,
            y: pillar.y + 1,
            z: pillar.z + roll(region, 6) - 3,
        };
        scattered += 1;
        while base.y > context.bottom_y && is_air(region, base) {
            base = shift(base, -1);
        }
        let surface = shift(base, 1);
        if region.face_sturdy(base, 1) && is_air(region, surface) {
            let roll = region.next_float();
            let decoration = if roll < 0.3 {
                slab
            } else if roll < 0.6 {
                east_west
            } else if roll < 0.9 {
                north_south
            } else {
                amber
            };
            set(region, surface, decoration);
        }
    }
    true
}

fn set(region: &mut Region<'_>, pos: Pos, next: u32) {
    if let Some(old) = region.read(pos) {
        region.replace(pos, old, next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn cycad_requires_known_empty_fluid() {
        for (fluid, expected) in [
            (Some("minecraft:empty"), true),
            (Some("minecraft:water"), false),
            (Some("minecraft:flowing_water"), false),
            (Some("minecraft:lava"), false),
            (Some("minecraft:flowing_lava"), false),
            (Some("fixture:brine"), false),
            (Some("fixture:flowing_brine"), false),
            (None, false),
        ] {
            let block_reads = Cell::new(0);
            assert_eq!(
                cycad_cell_allowed(
                    true,
                    || fluid.map(str::to_owned),
                    || {
                        block_reads.set(block_reads.get() + 1);
                        Some("minecraft:short_grass".to_owned())
                    },
                    |_| false,
                ),
                expected,
                "{fluid:?}",
            );
            assert_eq!(block_reads.get(), u8::from(expected));
        }
    }

    #[test]
    fn cycad_preserves_replaceability_and_block_exclusions() {
        let fluid_reads = Cell::new(0);
        let block_reads = Cell::new(0);
        assert!(!cycad_cell_allowed(
            false,
            || {
                fluid_reads.set(fluid_reads.get() + 1);
                Some("minecraft:empty".to_owned())
            },
            || {
                block_reads.set(block_reads.get() + 1);
                Some("minecraft:short_grass".to_owned())
            },
            |_| false,
        ));
        assert_eq!((fluid_reads.get(), block_reads.get()), (0, 0));

        for (block, forbidden, expected) in [
            (Some("minecraft:short_grass"), false, true),
            (Some("minecraft:short_grass"), true, false),
            (Some("minecraft:lava"), false, false),
            (None, false, false),
        ] {
            let tag_reads = Cell::new(0);
            assert_eq!(
                cycad_cell_allowed(
                    true,
                    || Some("minecraft:empty".to_owned()),
                    || block.map(str::to_owned),
                    |_| {
                        tag_reads.set(tag_reads.get() + 1);
                        forbidden
                    },
                ),
                expected,
                "{block:?}",
            );
            assert_eq!(
                tag_reads.get(),
                u8::from(block == Some("minecraft:short_grass")),
            );
        }
    }
}

//! Cycad and Amber Monolith placement from Alex's Caves 2.0.2.

use moddedmc_api::{
    Pos, tags,
    worldgen_configured_features::{Context, Region},
};

use super::{block_id, has_tag, roll, shift};
use crate::CONTENT;

const UNMOVABLE: &str = "alexscaves:unmovable";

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
        if region.replaceable(pos)
            && !region.has_water(pos)
            && block_id(old)
                .is_some_and(|id| id != "minecraft:lava" && !tags.contains("block", UNMOVABLE, &id))
        {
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

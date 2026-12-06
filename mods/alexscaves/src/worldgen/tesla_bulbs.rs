//! Floor and ceiling clusters from TeslaBulbFeature in Alex's Caves 2.0.2.

use moddedmc_api::{
    Pos,
    tags::{self, Tags},
    worldgen_configured_features::{Context, Region},
};

use crate::{CONTENT, spire, tesla_bulb};

const BASE_BLOCKS: &str = "alexscaves:tesla_bulb_base_blocks";
const UNMOVABLE: &str = "alexscaves:unmovable";
const MAX_PILLAR_STEPS: usize = 25;

pub(crate) fn place(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let Ok(tags) = tags::require() else {
        return false;
    };
    let down = roll(region, 2) != 0;
    let origin = context.origin;
    let Some(origin_state) = region.read(origin) else {
        return false;
    };
    if !region.has_water(origin)
        && !["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
            .into_iter()
            .any(|id| content.state(id) == Some(origin_state))
    {
        return false;
    }
    let Some(base) = find_base(region, origin, down, true) else {
        return false;
    };
    if !has_tag(tags, region, base, BASE_BLOCKS) {
        return false;
    }
    let height = 3 + roll(region, 3);
    let tesla = region.next_float() < 0.25;
    pillar(region, tags, base, height, down, tesla);

    let mut spawned = 0;
    while spawned < 4 + roll(region, 4) {
        let offset = Pos {
            x: base.x + roll(region, 8) - 4,
            y: base.y + if down { -3 } else { 3 },
            z: base.z + roll(region, 8) - 4,
        };
        spawned += 1;
        if offset.x == base.x && offset.z == base.z {
            continue;
        }
        let Some(support) = find_base(region, offset, down, false) else {
            continue;
        };
        let back = shift(support, if down { 1 } else { -1 });
        if !has_tag(tags, region, back, BASE_BLOCKS) {
            continue;
        }
        let manhattan =
            (support.x - base.x).abs() + (support.y - base.y).abs() + (support.z - base.z).abs();
        let height = (height - (manhattan as f32 * 0.2).ceil() as i32).min(1) + roll(region, 2);
        pillar(region, tags, support, height, down, false);
    }
    true
}

fn find_base(region: &Region<'_>, mut pos: Pos, down: bool, skip_water: bool) -> Option<Pos> {
    let face = u8::from(!down);
    let dy = if down { 1 } else { -1 };
    while region.read(pos).is_some() {
        if region.face_sturdy(pos, face) && (!skip_water || !region.has_water(pos)) {
            return Some(pos);
        }
        pos = shift(pos, dy);
    }
    None
}

fn pillar(region: &mut Region<'_>, tags: Tags, support: Pos, height: i32, down: bool, tesla: bool) {
    let dy = if down { -1 } else { 1 };
    let mut pos = shift(support, -3 * dy);
    let mut count = 0;
    for _ in 0..MAX_PILLAR_STEPS {
        if count > height {
            break;
        }
        pos = shift(pos, dy);
        let Some(old) = region.read(pos) else { break };
        if spire::handles_state(old) || block_id(old).as_deref() == Some("minecraft:lava") {
            break;
        }
        if !region.replaceable(pos) || has_tag(tags, region, pos, UNMOVABLE) {
            continue;
        }
        let wet = region.has_water(pos);
        let shape = if count == height {
            3
        } else if count == height - 1 {
            2
        } else {
            usize::from(count >= 1)
        };
        if shape == 3 && tesla {
            if let Some(bulb) = tesla_bulb::state(down, wet) {
                region.replace(pos, old, bulb);
            }
            break;
        }
        if let Some(next) = spire::state(down, wet, shape) {
            region.replace(pos, old, next);
        }
        count += 1;
    }
}

fn shift(pos: Pos, dy: i32) -> Pos {
    Pos {
        y: pos.y + dy,
        ..pos
    }
}

fn has_tag(tags: Tags, region: &Region<'_>, pos: Pos, tag: &str) -> bool {
    region
        .read(pos)
        .and_then(block_id)
        .is_some_and(|id| tags.contains("block", tag, &id))
}

fn block_id(state: u32) -> Option<String> {
    let mut description = CONTENT.get()?.describe_state(state)?;
    if let Some(index) = description.find('[') {
        description.truncate(index);
    }
    Some(description)
}

fn roll(region: &mut Region<'_>, bound: i32) -> i32 {
    region.next_int(bound).unwrap_or_default()
}

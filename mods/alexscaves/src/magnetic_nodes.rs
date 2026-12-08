//! MagneticNodeFeature placement from the 2.0.2 release.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    worldgen_configured_features::{ConfiguredFeatures, Context, Region},
};
use serde::Deserialize;

use crate::neodymium::{FACES, relative, state};

const TESLA_BULB_FEATURE: u64 = 1;
const AMBERSOL_FEATURE: u64 = 2;

#[derive(Deserialize)]
struct Config<'a> {
    #[serde(borrow)]
    node: SimpleProvider<'a>,
    #[serde(borrow)]
    pillar: SimpleProvider<'a>,
}

#[derive(Deserialize)]
struct SimpleProvider<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(borrow)]
    state: ProviderState<'a>,
}

#[derive(Deserialize)]
struct ProviderState<'a> {
    #[serde(rename = "Name")]
    id: &'a str,
}

impl SimpleProvider<'_> {
    fn block(&self) -> Option<usize> {
        if self.kind != "minecraft:simple_state_provider" {
            return None;
        }
        crate::neodymium::block_index(self.state.id)
    }
}

pub(crate) fn register(
    features: ConfiguredFeatures,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    // Outer pillars can be two blocks from the anchor, and side nodes one more.
    // Along the growth axis a pillar can extend five blocks plus its terminal node.
    features.register(registry, "alexscaves:magnetic_node", 8, 0, place_feature)?;
    features.register(
        registry,
        crate::tesla_bulb::ID,
        4,
        TESLA_BULB_FEATURE,
        place_feature,
    )?;
    features.register(
        registry,
        crate::ambersol::AMBERSOL,
        5,
        AMBERSOL_FEATURE,
        place_feature,
    )
}

fn place_feature(region: &mut Region<'_>, context: Context<'_>) -> bool {
    match context.tag {
        TESLA_BULB_FEATURE => crate::worldgen::tesla_bulbs::place(region, context),
        AMBERSOL_FEATURE => crate::ambersol::generate(region, context),
        _ => place(region, context),
    }
}

fn place(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let Ok(config) = serde_json::from_str::<Config<'_>>(context.config) else {
        return false;
    };
    let (Some(node), Some(pillar)) = (config.node.block(), config.pillar.block()) else {
        return false;
    };
    let origin = context.origin;
    if !region.replaceable(origin) {
        return false;
    }

    let mut facing_options = [0; 6];
    let mut choices = 0;
    for support in 0..FACES.len() {
        let neighbor = relative(origin, support);
        let facing = support ^ 1;
        if origin.x >> 4 == neighbor.x >> 4
            && origin.z >> 4 == neighbor.z >> 4
            && region.face_sturdy(neighbor, facing as u8)
        {
            facing_options[choices] = facing;
            choices += 1;
        }
    }
    let index = match choices {
        0 => return false,
        1 => 0,
        // The release excludes the last candidate whenever there is a choice.
        _ => roll(region, choices as i32 - 1) as usize,
    };
    let face = facing_options[index];
    let height = 3 + roll(region, 3);
    draw_pillar(region, origin, face, height, pillar, node);

    let [dx, dy, dz] = FACES[face].1.map(|direction| i32::from(direction == 0));
    let mut i = 0;
    // Java samples the upper limit again every time the loop condition runs.
    while i < 2 + roll(region, 3) {
        let x = (roll(region, 4) - 2) * dx;
        let y = (roll(region, 4) - 2) * dy;
        let z = (roll(region, 4) - 2) * dz;
        let distance = x.abs() + y.abs() + z.abs();
        if distance > 0 {
            let extension = (height - distance - roll(region, 2)).max(1) + 2;
            draw_pillar(
                region,
                Pos {
                    x: origin.x + x,
                    y: origin.y + y,
                    z: origin.z + z,
                },
                face,
                extension,
                pillar,
                node,
            );
        }
        i += 1;
    }
    true
}

fn roll(region: &mut Region<'_>, bound: i32) -> i32 {
    region.next_int(bound).unwrap_or_default()
}

fn draw_pillar(
    region: &mut Region<'_>,
    origin: Pos,
    face: usize,
    height: i32,
    pillar: usize,
    node: usize,
) {
    let mut begin = origin;
    let mut below = 0;
    while below < 5 && region.replaceable(begin) {
        below += 1;
        begin = relative(begin, face ^ 1);
    }
    for _ in 0..height + below {
        begin = relative(begin, face);
        if region.replaceable(begin) {
            set(region, begin, pillar, face, false);
        }
        if roll(region, 3) == 0 {
            let side = roll(region, 6) as usize;
            if side / 2 != face / 2 {
                attach_node(region, relative(begin, side), node, side);
            }
        }
    }
    set(region, begin, pillar, face, true);
    attach_node(region, relative(begin, face), node, face);
}

fn attach_node(region: &mut Region<'_>, pos: Pos, node: usize, facing: usize) {
    if region.replaceable(pos) {
        let wet = region.has_water(pos);
        set(region, pos, node, facing, wet);
    }
}

fn set(region: &mut Region<'_>, pos: Pos, block: usize, facing: usize, flag: bool) {
    if let (Some(expected), Some(next)) = (region.read(pos), state(block, facing, flag)) {
        region.replace(pos, expected, next);
    }
}

//! Redstone-driven Nuclear Siren output and natural cinder pedestals.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Content, ContentEvent, World, WorldExtension},
    worldgen_configured_features::{Context, Region},
};

pub(crate) const ID: &str = "alexscaves:nuclear_siren";

static POWERED_STATES: OnceLock<[Option<u32>; 2]> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_comparator_output()?;
    content.require_extension(WorldExtension::ComparatorOutputUpdate)
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for powered in [false, true] {
        for wet in [false, true] {
            content.set_comparator_output(
                registry,
                &format!("{ID}[powered={powered},waterlogged={wet}]"),
                if powered { 15 } else { 0 },
            )?;
        }
    }
    Ok(())
}

fn is_powered(state: u32) -> bool {
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    POWERED_STATES
        .get_or_init(|| {
            [false, true].map(|wet| content.state(&format!("{ID}[powered=true,waterlogged={wet}]")))
        })
        .contains(&Some(state))
}

pub(crate) fn on_changes(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if event.reason != content::UNLOADED
            && is_powered(event.previous) != is_powered(event.state)
        {
            world.update_comparator_output(event.position);
        }
    }
}

pub(crate) fn generate(region: &mut Region<'_>, context: Context<'_>) -> bool {
    let Some(content) = crate::CONTENT.get() else {
        return false;
    };
    let mut pos = context.origin;
    if !region.face_sturdy(
        Pos {
            y: pos.y - 1,
            ..pos
        },
        1,
    ) {
        return false;
    }
    let [Some(cinder), Some(wall), Some(fence), Some(siren)] = [
        "alexscaves:cinder_block",
        "alexscaves:cinder_block_wall[up=true,east=none,north=none,south=none,west=none,waterlogged=false]",
        "minecraft:dark_oak_fence",
        "alexscaves:nuclear_siren[powered=false,waterlogged=false]",
    ]
    .map(|id| content.state(id))
    else {
        return false;
    };
    let mut concrete = 0;
    while let Some(old) = region.read(pos) {
        if concrete > 0
            && !region.has_water(pos)
            && !crate::worldgen::block_id(old)
                .is_some_and(|id| matches!(id.as_str(), "alexscaves:acid" | "minecraft:lava"))
        {
            break;
        }
        region.replace(pos, old, cinder);
        pos.y += 1;
        concrete += 1;
    }
    if let Some(old) = region.read(pos) {
        region.replace(pos, old, wall);
    }
    pos.y += 1;
    let mut fences = 0;
    while fences < 1 + crate::worldgen::roll(region, 2) {
        if let Some(old) = region.read(pos) {
            region.replace(pos, old, fence);
        }
        pos.y += 1;
        fences += 1;
    }
    region
        .read(pos)
        .is_some_and(|old| region.replace(pos, old, siren))
}

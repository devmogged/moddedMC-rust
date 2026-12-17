//! Shared IAnimatedMiniBoss behavior used by the Ancient Guardian and
//! Overgrown Colossus. Their immunities and retaliation remain independent.
use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    entities::{DimensionTravel, Entity},
    tags::Tags,
};
use std::{collections::HashMap, sync::OnceLock};

static TAGS: OnceLock<Tags> = OnceLock::new();
static TRAVEL: OnceLock<DimensionTravel> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(moddedmc_api::tags::require()?);
    let _ = TRAVEL.set(moddedmc_api::entities::require_dimension_travel()?);
    Ok(())
}

pub fn bypasses_invulnerability(damage: &str) -> bool {
    TAGS.get().is_some_and(|tags| {
        tags.contains("damage_type", "minecraft:bypasses_invulnerability", damage)
    })
}

// Both default projectile filters inspect getDirectEntity,
// not the causing player, the retaliation target, or a guessed damage tag.
pub fn rejects_direct(path: &str) -> bool {
    matches!(
        path,
        "arrow"
            | "spectral_arrow"
            | "trident"
            | "potion"
            | "splash_potion"
            | "lingering_potion"
            | "area_effect_cloud"
    )
}

pub(super) fn travel_home(world: World<'_>, mob: Entity<'_>, home: [f64; 3], yaw: f32, pitch: f32) {
    if let (Some(travel), Some(dimension)) = (TRAVEL.get(), world.dimension_id()) {
        // The home can be outside this entity island and in an unloaded chunk.
        travel.teleport(mob, dimension, home, yaw, pitch, |_| {});
    }
}

pub(super) fn first_home(mob: Entity<'_>, position: [f64; 3], key: &str) -> [f64; 3] {
    let block = mob
        .data(key)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, [i32; 3]>>(&bytes).ok())
        .and_then(|fields| fields.get("pos").copied())
        .unwrap_or_else(|| {
            let block = position.map(|axis| axis.floor() as i32);
            if let Ok(bytes) = fastnbt::to_bytes(&HashMap::from([("pos", block)])) {
                mob.set_data(key, &bytes);
            }
            block
        });
    let [x, y, z] = block.map(f64::from);
    [x + 0.5, y, z + 0.5]
}

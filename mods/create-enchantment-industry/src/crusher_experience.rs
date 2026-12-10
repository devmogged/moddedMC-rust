//! Fabric CEI 2.5.4 `CrushingWheelExperience`: mobs crushed by Create drop experience nuggets.

use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    content::World,
    services::create_crusher_kills::{self, CrusherKill, CrusherKills},
};

// CEIKineticsConfig defaults: crushingWheelKillDropXpChance and crushingWheelKillDropXpScale.
const DROP_CHANCE: f32 = 0.3;
const DROP_SCALE: f32 = 0.34;
const NUGGET: &str = "create:experience_nugget";

static KILLS: OnceLock<CrusherKills> = OnceLock::new();

/// Create is optional; without it there are no crushing wheels to observe.
pub(crate) fn require() {
    if let Ok(kills) = create_crusher_kills::require()
        && kills.observe::<CrusherExperience>()
    {
        let _ = KILLS.set(kills);
    }
}

struct CrusherExperience;

impl CrusherKill for CrusherExperience {
    fn killed(world: World<'_>, controller: Pos, facing: u8, experience: u32) {
        let (Some(kills), Some(nuggets)) = (KILLS.get(), nuggets(world, experience)) else {
            return;
        };
        if let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({ "id": NUGGET, "count": nuggets })) {
            kills.eject(world, controller, facing, &stack);
        }
    }
}

/// `dropForCrushedEntity` without the spawn, consuming randomness in the same order.
fn nuggets(world: World<'_>, base: u32) -> Option<i32> {
    let scaled = base as f32 * DROP_SCALE;
    if scaled <= 0.0 {
        return None;
    }
    let mut experience = scaled.floor() as i32;
    if world.random_float()? < scaled - experience as f32 {
        experience += 1;
    }
    let experience = experience.max(1);
    if world.random_float()? >= DROP_CHANCE {
        return None;
    }
    let mut nuggets = experience / 3;
    if world.random_float()? < (experience % 3) as f32 / 3.0 {
        nuggets += 1;
    }
    Some(nuggets.max(1))
}

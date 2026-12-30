//! Water seeking and shore selection for the released semi-aquatic Anaconda.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    mob_ai, mobs,
};

const CLOCK: &str = "alexsmobs:anaconda_swim_clock";
fn immersed(mob: Entity<'_>) -> bool {
    mob.water_contact().is_some_and(|(water, _, _)| water)
}

fn clock(mob: Entity<'_>, wet: bool) -> (i32, Option<[u8; 5]>) {
    let age = mob.age().unwrap_or_default();
    let recorded = mob.opaque_data(CLOCK).and_then(|bytes| {
        let [x, y, z, w, was_wet]: [u8; 5] = bytes.try_into().ok()?;
        (age > 1 && (was_wet != 0) == wet).then_some(i32::from_le_bytes([x, y, z, w]))
    });
    if let Some(since) = recorded {
        return (age.saturating_sub(since), None);
    }
    let since = if age <= 1 && !wet { -1000 } else { age };
    let [x, y, z, w] = since.to_le_bytes();
    (age.saturating_sub(since), Some([x, y, z, w, u8::from(wet)]))
}

pub(super) fn tick(mob: Entity<'_>) {
    let wet = immersed(mob);
    // EntityAnaconda and its linked parts both override canBreatheUnderwater.
    if wet {
        mob.set_air_supply(300);
    }
    super::semi_aquatic::switch_sink(mob, wet);
    if let Some(update) = clock(mob, wet).1 {
        mob.set_opaque_data(CLOCK, &update);
    }
}

pub(crate) fn leave(world: World<'_>, mob: Entity<'_>) -> bool {
    if mobs::require().is_ok_and(|mobs| !mobs.passengers(mob).is_empty()) {
        return false;
    }
    if let (Some(id), Ok(entities)) = (
        mob_ai::require().ok().and_then(|ai| ai.target(mob)),
        entities::require(),
    ) && entities.with_entity(world, id, |prey| !immersed(prey)) == Some(true)
    {
        return true;
    }
    let wet = immersed(mob);
    super::anaconda_digestion::shedding(mob) || (wet && clock(mob, wet).0 > 600)
}

pub(crate) fn enter(world: World<'_>, mob: Entity<'_>) -> bool {
    mob_ai::require().is_ok_and(|ai| ai.target(mob).is_none())
        && !leave(world, mob)
        && !immersed(mob)
        && clock(mob, false).0 >= 1000
}

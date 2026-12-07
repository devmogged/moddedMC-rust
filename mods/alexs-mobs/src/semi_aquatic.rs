//! Shared release movement for the AquaticMoveController species.
use moddedmc_api::{
    Pos,
    abi::MobNavigator,
    content::World,
    entities::{self, Entity, EntityChange},
    mob_ai, mobs,
};

const NAVIGATION: &str = "alexsmobs:aquatic_navigation";

pub(super) fn switch(mob: Entity<'_>, wet: bool, multiplier: f32, lava: bool) {
    if mob.age() != Some(1) && mob.opaque_data(NAVIGATION).as_deref() == Some(&[u8::from(wet)]) {
        return;
    }
    let Ok(ai) = mob_ai::require() else { return };
    let navigator = match (wet, lava) {
        (true, true) => MobNavigator::LiquidBreachingSwimmer,
        (true, false) => MobNavigator::Amphibious,
        (false, true) => MobNavigator::LiquidGround,
        (false, false) => MobNavigator::Ground,
    };
    if ai.set_navigator(mob, navigator)
        && ai.set_aquatic_control(mob, if wet { multiplier } else { 0. }, 3., lava)
    {
        mob.set_opaque_data(NAVIGATION, &[u8::from(wet)]);
    }
}

pub(super) fn travel(
    mob: Entity<'_>,
    input: [f64; 3],
    sitting: bool,
    stopped: bool,
    lava: bool,
) -> bool {
    let (Ok(ai), Ok(physics), Ok(lifecycle)) = (
        mob_ai::require(),
        mobs::require_physics(),
        mobs::require_lifecycle(),
    ) else {
        return false;
    };
    if sitting
        || lifecycle.no_ai(mob) != Some(false)
        || !mob
            .water_contact()
            .is_some_and(|(water, _, hot)| water || (lava && hot))
    {
        return false;
    }
    let Some(state) = physics.travel_state(mob) else {
        return false;
    };
    if !stopped && !physics.move_relative(mob, input, f64::from(state.speed)) {
        return false;
    }
    if let Some(view) = mob.view() {
        mob.move_by(view.motion);
    }
    if let Some(view) = mob.view() {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: drag(view.motion, ai.target(mob).is_some()),
            ..Default::default()
        });
    }
    true
}

fn drag(motion: [f64; 3], has_target: bool) -> [f64; 3] {
    let mut result = motion.map(|v| v * 0.9);
    if !has_target {
        result[1] -= 0.005;
    }
    result
}

pub(super) fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}

pub(super) fn find_water(
    world: World<'_>,
    origin: Pos,
    range: u64,
    home: Option<Pos>,
) -> Option<Pos> {
    let mut selected = None;
    for _ in 0..15 {
        let mut p = Pos {
            x: origin.x + super::random(range) as i32 - range as i32 / 2,
            y: origin.y + 3,
            z: origin.z + super::random(range) as i32 - range as i32 / 2,
        };
        while p.y > 1
            && super::pack5::block_at(world, p).is_some_and(|id| {
                matches!(
                    id.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
        {
            p.y -= 1;
        }
        if water(world, p) && super::caiman::inside_home(home, p) {
            selected = Some(p);
        }
    }
    selected
}

pub(super) fn shore(world: World<'_>, mob: Entity<'_>, home: Option<Pos>) -> Option<Pos> {
    let ai = mob_ai::require().ok()?;
    for _ in 0..8 {
        let [x, y, z] = ai
            .sample_land_pos(mob, 23, 7, None)?
            .map(|v| v.floor() as i32);
        let p = Pos { x, y, z };
        if super::caiman::inside_home(home, p)
            && !(x - 2..=x + 2).any(|x| {
                (z - 2..=z + 2).any(|z| (y - 1..=y).any(|y| water(world, Pos { x, y, z })))
            })
        {
            return Some(p);
        }
    }
    None
}

#[test]
fn release_drag_sinks_only_without_target() {
    assert_eq!(drag([1., 0., -1.], true), [0.9, 0., -0.9]);
    assert_eq!(drag([1., 0., -1.], false), [0.9, -0.005, -0.9]);
}

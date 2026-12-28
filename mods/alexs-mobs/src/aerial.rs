//! Release-qualified visual selectors for Alex's Mobs aerial rigs.
//! Called from the living lifecycle, including NoAI subjects.

use fastnbt::Value;
use moddedmc_api::{
    client_presentation,
    content::World,
    entities::Entity,
    mobs::{self, MobPart},
};

pub(super) fn overlay(world: World<'_>, mob: Entity<'_>, name: &str) {
    if let Ok(client) = client_presentation::require() {
        client.set_mob_overlay(world, mob, name);
    }
}

pub(super) fn present(world: World<'_>, mob: Entity<'_>, pose: &str, variant: &str) {
    if let Ok(p) = mobs::require_presentation() {
        p.set(world, mob, pose, variant);
    }
}

pub(super) fn parts(world: World<'_>, mob: Entity<'_>, sample: &[MobPart<'_>]) {
    if let Ok(p) = mobs::require_presentation() {
        p.set_parts(world, mob, sample);
    }
}

fn flight_pose(ground: bool, motion: [f64; 3]) -> &'static str {
    if ground && motion.into_iter().map(|x| x * x).sum::<f64>() < 1e-7 {
        "rest"
    } else {
        "fly"
    }
}

pub(super) fn fly(world: World<'_>, mob: Entity<'_>) {
    if let Some(view) = mob.view() {
        present(world, mob, flight_pose(view.on_ground, view.motion), "");
    }
}

fn hummingbird_pose(motion: [f64; 3], sipping: bool) -> &'static str {
    let moving = motion[0] * motion[0] + motion[2] * motion[2] >= 1e-3;
    match (moving, sipping) {
        (false, false) => "hover",
        (true, false) => "zoom",
        (false, true) => "sip",
        (true, true) => "zoom_sip",
    }
}

pub(super) fn hummingbird(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else { return };
    let key = super::insects::BIRD;
    let mut state = match mob.data(key) {
        Some(bytes) => {
            let Ok(state) = fastnbt::from_bytes::<super::MobNbt>(&bytes) else {
                return;
            };
            state
        }
        None => super::MobNbt::new(),
    };
    let variant = match state.get("Variant") {
        Some(Value::Int(n)) => *n,
        Some(Value::Byte(n)) => i32::from(*n),
        Some(_) => return,
        None => {
            let n = super::random(3) as i32;
            state.insert("Variant".into(), Value::Int(n));
            if !fastnbt::to_bytes(&state).is_ok_and(|bytes| mob.set_data(key, &bytes)) {
                return;
            }
            n
        }
    };
    let texture = match variant {
        0 => "0",
        1 => "1",
        _ => "2",
    };
    let sipping = matches!(
        state.get("IdleAtFlowerTime"),
        Some(Value::Int(n)) if *n > 0
    );
    present(world, mob, hummingbird_pose(view.motion, sipping), texture);
}

pub(super) fn emu_texture(variant: i32, baby: bool) -> &'static str {
    match (variant, baby) {
        (2, true) => "baby_blonde",
        (_, true) => "baby",
        (2, false) => "2",
        (1, false) => "1",
        _ => "0",
    }
}

fn mosquito_texture(from_fly: bool, sick: bool) -> &'static str {
    match (from_fly, sick) {
        (false, false) => "",
        (true, false) => "fly",
        (false, true) => "blue",
        (true, true) => "fly_blue",
    }
}

pub(super) fn mosquito(
    world: World<'_>,
    mob: Entity<'_>,
    flying: bool,
    sick: bool,
    state: &super::MobNbt,
) {
    let from_fly = matches!(state.get("IsFromFly"), Some(Value::Byte(1)));
    let blood = match state.get("BloodLevel") {
        Some(Value::Int(n)) => (*n).clamp(0, 4),
        _ => 0,
    };
    let pose = if mob.vehicle().is_some() {
        "feeding"
    } else if flying {
        "fly"
    } else {
        "rest"
    };
    present(world, mob, pose, mosquito_texture(from_fly, sick));
    overlay(
        world,
        mob,
        match (blood > 0, sick) {
            (false, _) => "",
            (true, false) => "blood",
            (true, true) => "blood_blue",
        },
    );
    let mut tail = MobPart::new("tail");
    tail.scale = [1. + blood as f32 * 0.1; 3];
    tail.rotation[0] = -(blood as f32) * 0.05;
    parts(world, mob, &[tail]);
}

pub(super) fn eagle(world: World<'_>, mob: Entity<'_>, pose: &str, hood: bool) {
    present(world, mob, pose, if hood { "hooded" } else { "" });
    overlay(world, mob, if hood { "hooded" } else { "" });
    let mut cap = MobPart::new("hood");
    cap.scale = [1.1; 3];
    cap.visible = hood;
    let mut tie = MobPart::new("hood_tie");
    tie.visible = hood;
    parts(world, mob, &[cap, tie]);
}

pub(super) fn potoo(world: World<'_>, mob: Entity<'_>, sleeping: bool, mouth: u8, light: u8) {
    let mut left = MobPart::new("left_pupil");
    let mut right = MobPart::new("right_pupil");
    let expansion = 1. + f32::from(15_u8.saturating_sub(light)) / 15. * 2.1;
    left.scale = [0.5, expansion, expansion];
    right.scale = left.scale;
    left.translation[0] = 0.5;
    right.translation[0] = -0.5;
    left.visible = !sleeping;
    right.visible = !sleeping;
    let mut left_eye = MobPart::new("left_eye");
    let mut right_eye = MobPart::new("right_eye");
    left_eye.visible = !sleeping;
    right_eye.visible = !sleeping;
    let mut head = MobPart::new("head");
    let amount = f32::from(mouth.min(5)) * 0.2;
    head.rotation[0] = -70_f32.to_radians() * amount;
    head.translation = [0., 0.5 * amount, -0.5 * amount];
    parts(world, mob, &[left, right, left_eye, right_eye, head]);
}

pub(super) fn vulture(world: World<'_>, mob: Entity<'_>, soul: u8) {
    let mut heart = MobPart::new("heart");
    heart.scale = [1. + (f32::from(soul) * 0.5).min(1.); 3];
    parts(world, mob, &[heart]);
    let flame = if soul > 2 {
        match mob.age().unwrap_or_default() / 3 % 3 {
            1 => "flame1",
            2 => "flame2",
            _ => "flame0",
        }
    } else {
        ""
    };
    overlay(world, mob, flame);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fly_rest_requires_both_conditions() {
        assert_eq!(flight_pose(true, [0.; 3]), "rest");
        assert_eq!(flight_pose(false, [0.; 3]), "fly");
        assert_eq!(flight_pose(true, [0.001, 0., 0.]), "fly");
        assert_eq!(flight_pose(true, [0., 0.001, 0.]), "fly");
    }

    #[test]
    fn hummingbird_motion_is_horizontal() {
        assert_eq!(hummingbird_pose([0., 2., 0.], false), "hover");
        assert_eq!(hummingbird_pose([0., 0., 0.1], false), "zoom");
        assert_eq!(hummingbird_pose([0.; 3], true), "sip");
        assert_eq!(hummingbird_pose([0.1, 0., 0.], true), "zoom_sip");
    }

    #[test]
    fn emu_juveniles_have_no_blue_skin() {
        assert_eq!(emu_texture(1, false), "1");
        assert_eq!(emu_texture(1, true), "baby");
        assert_eq!(emu_texture(2, true), "baby_blonde");
        assert_eq!(emu_texture(2, false), "2");
        assert_eq!(emu_texture(0, false), "0");
    }

    #[test]
    fn mosquito_skin_uses_both_flags() {
        assert_eq!(mosquito_texture(false, false), "");
        assert_eq!(mosquito_texture(true, false), "fly");
        assert_eq!(mosquito_texture(false, true), "blue");
        assert_eq!(mosquito_texture(true, true), "fly_blue");
    }
}

//! Released paid creature food presentation. The particle RNG here is
//! presentation-only: it never changes the actor's combat/taming random stream.
use moddedmc_api::{
    content::World,
    effects::{self, ParticleOption, SOUND_NEUTRAL},
    entities::Entity,
    mobs::Mobs,
};

// Mojang Vec3.xRot / yRot order and signs, following both original callsites.
fn rotate([x, y, z]: [f64; 3], pitch: f32, yaw: f32) -> [f64; 3] {
    let (sp, cp) = (-pitch.to_radians()).sin_cos();
    let (y, z) = (
        y * f64::from(cp) + z * f64::from(sp),
        z * f64::from(cp) - y * f64::from(sp),
    );
    let (sy, cy) = (-yaw.to_radians()).sin_cos();
    [
        x * f64::from(cy) + z * f64::from(sy),
        y,
        z * f64::from(cy) - x * f64::from(sy),
    ]
}

pub(crate) fn gammaroach_bribe(world: World<'_>, mob: Entity<'_>) {
    let (Some(view), Some(body), Ok(fx)) = (mob.view(), mob.body(), effects::require()) else {
        return;
    };
    // Original byte 49 creates a fresh default Spelunkie, not a copy of the
    // payer's potentially marked or multi-count hand image.
    let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "alexscaves:spelunkie",
        "count": 1i32,
    })) else {
        return;
    };
    let offset = rotate([0., 0.1, 0.5], view.pitch, view.body_yaw);
    let position = [
        view.position[0] + offset[0],
        view.position[1] + (body.max[1] - body.min[1]) * 0.5 + offset[1],
        view.position[2] + offset[2],
    ];
    for _ in 0..8 {
        let velocity = [
            f64::from((rand::random::<f32>() - 0.5) * 0.1),
            f64::from(rand::random::<f32>() * 0.15),
            f64::from((rand::random::<f32>() - 0.5) * 0.1),
        ];
        // Native count-zero packet semantics emit a single item particle
        // with this directional velocity, not a Gaussian cloud of eight.
        fx.item_stack_particles(world, &stack, position, velocity, 1., 0, None);
    }
}

pub(crate) fn tremorzilla_chew(world: World<'_>, mob: Entity<'_>, api: Mobs) {
    let (Some(view), Some(breeding_age), Ok(fx)) = (mob.view(), api.age(mob), effects::require())
    else {
        return;
    };
    let baby = breeding_age < 0;
    // Match the existing ordinary native kaiju bite cue's voice policy;
    // exact released inherited RNG ordering remains a separate presentation
    // consideration. No original media is generated or packaged here.
    let pitch =
        (if baby { 1.5 } else { 1. }) + (rand::random::<f32>() - rand::random::<f32>()) * 0.2;
    fx.play_entity_sound(
        world,
        mob.id(),
        "alexscaves:tremorzilla_eat",
        SOUND_NEUTRAL,
        4.,
        pitch,
    );
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let (Some(uranium), Some(drum)) = (
        content.state("alexscaves:block_of_uranium"),
        content.state("alexscaves:waste_drum[facing=north]"),
    ) else {
        return;
    };
    let scale = if baby { f64::from(0.15_f32) } else { 1. };
    // Released getBeamShootFrom: physical base + 7.5 * getScale().
    let centre = [
        view.position[0],
        view.position[1] + 7.5 * scale,
        view.position[2],
    ];
    for _ in 0..8 {
        let side = if rand::random::<bool>() {
            -0.8_f32
        } else {
            0.8_f32
        };
        let local = [
            f64::from(side),
            2.,
            f64::from(2.5_f32 + rand::random::<f32>()),
        ]
        .map(|component| component * scale);
        let offset = rotate(local, view.pitch, view.head_yaw);
        let position = std::array::from_fn(|axis| centre[axis] + offset[axis]);
        let state = if rand::random_range(0..3) == 0 {
            drum
        } else {
            uranium
        };
        fx.particles_with_options(
            world,
            "minecraft:block",
            position,
            [0.; 3],
            0.,
            0,
            ParticleOption::Block(state),
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::rotate;

    #[test]
    fn released_mouth_rotations_use_pitch_then_body_or_head_yaw() {
        let straight = rotate([0., 0.1, 0.5], 0., 0.);
        assert_eq!(straight, [0., 0.1, 0.5]);
        let turned = rotate([0., 0.1, 0.5], 0., 90.);
        assert!((turned[0] + 0.5).abs() < 1e-6);
        assert!((turned[1] - 0.1).abs() < 1e-6);
        assert!(turned[2].abs() < 1e-6);
        let pitched = rotate([0., 0.1, 0.5], 90., 0.);
        assert!((pitched[1] + 0.5).abs() < 1e-6);
        assert!((pitched[2] - 0.1).abs() < 1e-6);
    }
}

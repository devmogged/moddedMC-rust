//! Ivy's venom arrow throw (Java IvyCombatBrain 1016–1048).
use crate::{MOBS, ivy_inventory, taming, venom_arrow};
use moddedmc_api::{content::World, entities::Entity};

pub fn can_throw(world: World<'_>, ivy: Entity<'_>) -> bool {
    MOBS.get().is_some_and(|m| {
        m.require_extension(moddedmc_api::mobs::MobsExtension::ArrowProjectiles)
            .is_ok()
    }) && (!taming::is_tamed(ivy) || ivy_inventory::has_item(world, ivy, venom_arrow::ID))
}

fn norm(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    (n > 1e-4 && n.is_finite()).then(|| v.map(|x| x / n))
}

/// Conservative sampled collision ray; the host does not expose a native LOS query.
pub fn visible(world: World<'_>, from: [f64; 3], to: [f64; 3]) -> bool {
    let delta: [f64; 3] = std::array::from_fn(|i| to[i] - from[i]);
    let steps = (delta.iter().map(|x| x * x).sum::<f64>().sqrt() * 8.)
        .ceil()
        .clamp(1., 512.) as usize;
    (1..steps).all(|step| {
        let point = std::array::from_fn(|i| from[i] + delta[i] * step as f64 / steps as f64);
        let cell = crate::flight::cell(point);
        world.collision_shape(cell).is_some_and(|boxes| {
            let local = [
                point[0] - f64::from(cell.x),
                point[1] - f64::from(cell.y),
                point[2] - f64::from(cell.z),
            ];
            !boxes
                .iter()
                .any(|b| (0..3).all(|i| local[i] >= b.min[i] && local[i] <= b.max[i]))
        })
    })
}

pub fn throw(world: World<'_>, ivy: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(m), Some(a), Some(b), Some(ab), Some(bb)) = (
        MOBS.get(),
        ivy.view(),
        target.view(),
        ivy.body(),
        target.body(),
    ) else {
        return false;
    };
    if !can_throw(world, ivy) || target.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
        return false;
    }
    let (yaw, pitch) = (
        f64::from(a.yaw).to_radians(),
        f64::from(a.pitch).to_radians(),
    );
    let look = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let look = if look[0] * look[0] + look[2] * look[2] < 1e-4 {
        norm(std::array::from_fn(|i| b.position[i] - a.position[i])).unwrap_or(look)
    } else {
        look
    };
    let mut origin = std::array::from_fn(|i| a.position[i] + look[i] * 0.55);
    origin[1] += (ab.max[1] - ab.min[1]) * 0.62;
    let mut aim = b.position;
    aim[1] += (bb.max[1] - bb.min[1]) * 0.55;
    if !visible(world, origin, aim) {
        return false;
    }
    aim[0] += b.motion[0] * 4.;
    aim[2] += b.motion[2] * 4.;
    let direction = norm(std::array::from_fn(|i| aim[i] - origin[i])).unwrap_or(look);
    if taming::is_tamed(ivy) && !ivy_inventory::consume_one(world, ivy, venom_arrow::ID, None) {
        return false;
    }
    m.shoot_arrow(world, ivy, venom_arrow::ID, origin, direction, 1.55, 2.)
}

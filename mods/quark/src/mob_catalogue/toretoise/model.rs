//! ToretoiseModel.renderToBuffer, in model pixels and radians.
use std::{
    collections::BTreeMap,
    f32::consts::{FRAC_PI_4, PI},
    sync::{Mutex, PoisonError},
};

use super::Host;
use moddedmc_api::{content::World, entities::Entity, mobs::MobPart};

#[derive(Clone, Copy, Default)]
struct Walk {
    last: [f64; 2],
    speed: f32,
    frames: f32,
    riding: u8,
    tick: u64,
}

struct Walks {
    next_prune: u64,
    entries: BTreeMap<i32, Walk>,
}

static WALKS: Mutex<Walks> = Mutex::new(Walks {
    next_prune: 0,
    entries: BTreeMap::new(),
});

fn sample(mob: Entity<'_>, [x, _, z]: [f64; 3]) -> Walk {
    let now = moddedmc_api::tick_count();
    let riding = mob.vehicle().is_some();
    let mut walks = WALKS.lock().unwrap_or_else(PoisonError::into_inner);
    if now >= walks.next_prune {
        walks
            .entries
            .retain(|_, walk| now.saturating_sub(walk.tick) <= 20);
        walks.next_prune = now + 200;
    }
    let walk = walks.entries.entry(mob.id()).or_insert_with(|| Walk {
        last: [x, z],
        ..Walk::default()
    });
    let distance = (x - walk.last[0]).hypot(z - walk.last[1]) as f32;
    walk.speed += ((distance * 4.).min(1.) - walk.speed) * 0.4;
    walk.frames = (walk.frames + walk.speed * 10.) % 120.;
    walk.riding = if riding { (walk.riding + 1).min(31) } else { 0 };
    walk.last = [x, z];
    walk.tick = now;
    *walk
}

pub(super) fn animate(
    host: &Host,
    world: World<'_>,
    mob: Entity<'_>,
    position: [f64; 3],
    angry: u8,
) {
    let walk = sample(mob, position);
    let ride = f32::from(walk.riding.saturating_sub(1)) / 30.;
    let bob = ((walk.frames / 60. * PI).sin() + 1.) * 0.02 * (1. - ride);
    let mut tilt = MobPart::new("tilt");
    if angry < 10 {
        tilt.rotation[0] = -20_f32.to_radians() * (f32::from(angry) / 10. * PI).sin();
    }
    let mut motion = MobPart::new("motion");
    motion.translation[1] = bob * 16.;
    motion.rotation[2] = (bob - 0.02) * 0.5;
    let mut head = MobPart::new("head");
    head.translation = [0., bob * 16., ride * 4.8];
    head.rotation[0] = bob * 2.;
    let leg = |name, offset: f32, x: f32, z: f32| {
        let mut part = MobPart::new(name);
        let phase = (walk.frames + offset) % 60_f32;
        let lift = (phase.min(18.) / 18. * PI).sin() * -0.06 * (1. - ride) - ride * 0.2;
        part.translation = [x * ride * (-1.8), lift * 16., z * ride * (-1.8)];
        part.rotation[0] = ((phase / 60. * PI).sin() + 1.) * (-0.25) * (1. - ride);
        part.rotation[1] = x * FRAC_PI_4 * ride;
        part
    };
    host.parts.set_parts(
        world,
        mob,
        &[
            tilt,
            motion,
            head,
            leg("leftFrontLeg", 0., 1., -1.),
            leg("rightFrontLeg", 30., -1., -1.),
            leg("leftBackLeg", 15., 1., 1.),
            leg("rightBackLeg", 45., -1., 1.),
        ],
    );
}

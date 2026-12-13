//! The sheathed stack follows the torso while the other follows the weapon arm.
use std::{
    collections::BTreeMap,
    f32::consts::{FRAC_PI_2, FRAC_PI_4, PI},
    sync::{Mutex, MutexGuard, PoisonError},
};

use moddedmc_api::{
    abi::ItemDisplay,
    content::World,
    entities::{Entity, EntityView},
    mobs::MobPart,
};

use super::{BOW, CONFIG, Config, HOST, Host, SWORD, prepare};

pub(super) struct Visual {
    dimension: &'static str,
    pub(super) bow: bool,
    active: Option<i32>,
    sheathed: Option<i32>,
    last: [f64; 2],
    speed: f32,
    swing: f32,
}

static VISUALS: Mutex<BTreeMap<i32, Visual>> = Mutex::new(BTreeMap::new());

fn visuals() -> MutexGuard<'static, BTreeMap<i32, Visual>> {
    VISUALS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn take(
    host: &Host,
    config: &Config,
    world: World<'_>,
    mob: Entity<'_>,
    view: &EntityView,
) -> Option<Visual> {
    if let Some(state) = visuals().remove(&mob.id()) {
        return Some(state);
    }
    // Older saves contain only the carrier. Initialize its equipment once.
    if host.mobs.state(mob)?.is_empty() {
        prepare(host, config, mob, || {
            world.random_int(32).unwrap_or(0) as u32
        })?;
    }
    let bow = match host.equipment.living_held_item(mob, true)?.as_str() {
        BOW => true,
        SWORD => false,
        _ => return None,
    };
    let [x, _, z] = view.position;
    Some(Visual {
        dimension: world.dimension_id()?,
        bow,
        active: None,
        sheathed: None,
        last: [x, z],
        speed: 0.,
        swing: 0.,
    })
}

fn item_pose(
    view: &EntityView,
    [side, height, depth]: [f32; 3],
    angle: f32,
    scale: f32,
) -> ItemDisplay {
    let [x, y, z] = view.position;
    let yaw = -view.body_yaw.to_radians();
    let (sin, cos) = yaw.sin_cos();
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sz, cz) = (angle * 0.5).sin_cos();
    ItemDisplay {
        position: [
            x + f64::from(cos * side + sin * depth),
            y + f64::from(height),
            z + f64::from(cos * depth - sin * side),
        ],
        rotation: [sy * sz, sy * cz, cy * sz, cy * cz],
        scale,
        context: 0,
        interpolation: 1,
    }
}

impl Visual {
    pub(super) fn switch(&mut self) {
        self.bow = !self.bow;
        std::mem::swap(&mut self.active, &mut self.sheathed);
    }

    pub(super) fn animate(
        mut self,
        host: &Host,
        config: &Config,
        world: World<'_>,
        mob: Entity<'_>,
        view: &EntityView,
    ) {
        let [x, _, z] = view.position;
        let distance = (x - self.last[0]).hypot(z - self.last[1]) as f32;
        self.last = [x, z];
        self.speed += ((distance * 4.).min(1.) - self.speed) * 0.4;
        self.swing = (self.swing + self.speed * 0.6662) % (2. * PI);
        let walk = self.swing.cos() * self.speed;
        let head_yaw = (view.head_yaw - view.body_yaw).to_radians();
        let pitch = view.pitch.to_radians();
        let mut head = MobPart::new("head");
        head.rotation = [pitch, head_yaw, 0.];
        let mut hat = MobPart::new("hat");
        hat.uv_scale = [1., 0.5];
        let mut right = MobPart::new("right_arm");
        let mut left = MobPart::new("left_arm");
        let mut right_leg = MobPart::new("right_leg");
        let mut left_leg = MobPart::new("left_leg");
        right_leg.rotation[0] = 1.4 * walk;
        left_leg.rotation[0] = -1.4 * walk;
        let aiming = self.bow
            && host
                .equipment
                .living_use_state(mob)
                .is_some_and(|u| u.main_hand == Some(true));
        let pose = if aiming {
            right.rotation = [pitch - FRAC_PI_2, head_yaw - 0.1, 0.];
            left.rotation = [pitch - FRAC_PI_2, head_yaw + 0.5, 0.];
            "aim"
        } else if self.bow {
            right.rotation[0] = -walk * 0.5 - FRAC_PI_4;
            left.rotation[0] = walk;
            "bow"
        } else {
            right.rotation = [-FRAC_PI_2, -0.1, 0.];
            left.rotation = [-FRAC_PI_2, 0.1, 0.];
            "sword"
        };
        host.parts.set(world, mob, pose, "");
        host.parts
            .set_parts(world, mob, &[head, hat, right, left, right_leg, left_leg]);
        let (s, c) = right.rotation[0].sin_cos();
        let active = item_pose(view, [0.375, 1.65 - 0.75 * c, -0.75 * s], -FRAC_PI_4, 1.2);
        let sheathed = item_pose(view, [-0.12, 1.56, -0.18], FRAC_PI_2, 0.9);
        if !self
            .active
            .is_some_and(|id| config.displays.update(world, id, &active))
        {
            self.active = host
                .equipment
                .living_held_stack(mob, true)
                .and_then(|stack| config.displays.spawn_item(world, &stack, &active));
        }
        if !self
            .sheathed
            .is_some_and(|id| config.displays.update(world, id, &sheathed))
        {
            self.sheathed = host
                .mobs
                .state(mob)
                .and_then(|stack| config.displays.spawn_item(world, &stack, &sheathed));
        }
        visuals().insert(mob.id(), self);
    }
}

pub(in crate::mob_catalogue) fn remove(world: World<'_>, id: i32) {
    let Some(visual) = visuals().remove(&id) else {
        return;
    };
    if let Some(config) = CONFIG.get() {
        for display in [visual.active, visual.sheathed].into_iter().flatten() {
            config.displays.remove(world, display);
        }
    }
}

pub(in crate::mob_catalogue) fn clean_up(world: World<'_>) {
    let (Some(host), Some(dimension)) = (HOST.get(), world.dimension_id()) else {
        return;
    };
    let ids: Vec<_> = visuals()
        .iter()
        .filter_map(|(&id, visual)| (visual.dimension == dimension).then_some(id))
        .collect();
    for id in ids {
        if host.entities.with_entity(world, id, |_| ()).is_none() {
            remove(world, id);
        }
    }
}

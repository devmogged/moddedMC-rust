//! HullbreakerEntity's physical head and four delayed tail links from 2.0.2.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    abi::{EntityView, MultipartRegion},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    mobs,
};

use crate::{
    mob_catalog::turn,
    multipart_motion::{self as multipart, Trail},
};

const LINKS: [(f64, f64, usize, f32, f32); 4] = [
    (-3.5, 2.0, 2, 1.0, 4.0),
    (-2.0, 1.5, 4, 1.0, 3.0),
    (-(2.65_f32 as f64), 1.5, 6, 2.0, 2.0),
    (-3.0, 1.0, 8, 1.5, 1.0),
];
const TAIL_WIDTHS: [f64; 4] = [2.0, 2.0, 2.5, 1.5];
type Bodies = HashMap<(&'static str, i32), (i64, Body)>;
static BODIES: LazyLock<Mutex<Bodies>> = LazyLock::new(Mutex::default);

struct Body {
    head: MultipartRegion,
    yaw: Trail<f32>,
    body_yaw: f32,
    fish_pitch: f32,
    dry_progress: u8,
    walk_position: f32,
    walk_speed: f32,
    previous: [f64; 3],
}

impl Body {
    fn new(view: EntityView) -> Self {
        Self {
            head: multipart::region([0.0; 3], 3.0, 2.0),
            yaw: Trail::new(view.body_yaw),
            body_yaw: view.body_yaw,
            fish_pitch: 0.0,
            dry_progress: 0,
            walk_position: 0.0,
            walk_speed: 0.0,
            previous: view.position,
        }
    }

    fn update(
        &mut self,
        view: EntityView,
        height: f64,
        age: i32,
        wet: bool,
    ) -> [MultipartRegion; 5] {
        self.yaw.push(self.body_yaw);
        self.head = multipart::region(head_center(view, height, self.fish_pitch), 3.0, 2.0);
        let mut tail = [0.0, height / 2.0, 0.0];
        let regions = std::array::from_fn(|index| {
            if index == 0 {
                return self.head;
            }
            let i = index - 1;
            let (length, height, delay, amplitude, phase) = LINKS[i];
            let offset = rotate(
                [self.sway(age, amplitude, phase), 0.0, length],
                self.fish_pitch,
                self.yaw.delayed(delay),
            );
            tail = std::array::from_fn(|axis| tail[axis] + offset[axis]);
            multipart::region(tail, TAIL_WIDTHS[i], height)
        });

        // tickMultipart precedes the next WaterAnimal animation advance.
        let moved = view
            .position
            .into_iter()
            .zip(self.previous)
            .map(|(now, last)| (now - last).powi(2))
            .sum::<f64>()
            .sqrt() as f32;
        self.walk_speed += ((moved * 3.0).min(1.0) - self.walk_speed) * 0.4;
        self.walk_position += self.walk_speed;
        self.previous = view.position;
        self.body_yaw = turn(view.head_yaw, self.body_yaw, 5.0);
        self.fish_pitch = turn(
            (view.motion[1] as f32 * 2.0).clamp(-1.4, 1.4) * -57.295_776,
            self.fish_pitch,
            2.5,
        );
        if view.on_ground && !wet {
            self.dry_progress = self.dry_progress.saturating_add(1).min(5);
        } else {
            self.dry_progress = self.dry_progress.saturating_sub(1);
        }
        regions
    }

    fn sway(&self, age: i32, amplitude: f32, phase: f32) -> f64 {
        let moving = f64::from(self.walk_position * 0.33 + phase).cos()
            * f64::from(self.walk_speed)
            * f64::from(amplitude)
            * f64::from(0.8_f32);
        let resting = f64::from(age as f32 * 0.05 + phase).sin() * f64::from(amplitude) * 0.5;
        (moving + resting * f64::from(1.0 - self.walk_speed))
            * f64::from(1.0 - f32::from(self.dry_progress) * 0.2)
    }
}

pub(super) fn rotate([x, y, z]: [f64; 3], pitch: f32, yaw: f32) -> [f64; 3] {
    let (sp, cp) = f64::from(-pitch * 0.017_453_292).sin_cos();
    let (sy, cy) = f64::from(-yaw * 0.017_453_292).sin_cos();
    let depth = z * cp - y * sp;
    [x * cy + depth * sy, y * cp + z * sp, depth * cy - x * sy]
}

fn head_center(view: EntityView, height: f64, swim_pitch: f32) -> [f64; 3] {
    let [x, y, z] = rotate([0.0, 0.0, 3.5], swim_pitch + view.pitch, view.head_yaw);
    [x, y + height / 2.0, z]
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(dim), Some(now), Some(view), Some(base), Some(age), Ok(native)) = (
        world.dimension_id(),
        world.game_time(),
        mob.view(),
        mob.body(),
        mob.age(),
        mobs::require(),
    ) else {
        return;
    };
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let height = base.max[1] - base.min[1];
    let parts = {
        let mut bodies = BODIES.lock().unwrap_or_else(PoisonError::into_inner);
        if now.rem_euclid(128) == 0 {
            bodies.retain(|(world, _), (last, _)| *world != dim || now.saturating_sub(*last) < 160);
        }
        let (last, body) = bodies
            .entry((dim, mob.id()))
            .or_insert_with(|| (now, Body::new(view)));
        if now.saturating_sub(*last) > 1 {
            *body = Body::new(view);
        }
        *last = now;
        body.update(view, height, age, super::wet(mob))
    };
    let core = MultipartRegion {
        min: std::array::from_fn(|axis| base.min[axis] - view.position[axis]),
        max: std::array::from_fn(|axis| base.max[axis] - view.position[axis]),
        damage_multiplier: 1.0,
    };
    // Region zero is the ordinary body. The five native parts get the
    // release's special projectile rule, not a blanket melee multiplier.
    let [head, one, two, three, four] = parts;
    native.set_multipart_regions(mob, &[core, head, one, two, three, four]);
}

pub(super) fn head_region(world: World<'_>, mob: Entity<'_>) -> Option<MultipartRegion> {
    let dim = world.dimension_id()?;
    let now = world.game_time()?;
    let bodies = BODIES.lock().unwrap_or_else(PoisonError::into_inner);
    let (last, body) = bodies.get(&(dim, mob.id()))?;
    (now.saturating_sub(*last) <= 2).then_some(body.head)
}

pub(super) fn death_mouth(world: World<'_>, mob: Entity<'_>) -> Option<([f64; 3], [f64; 3])> {
    let view = mob.view()?;
    let bounds = mob.body()?;
    let forward = rotate([0.0, 0.0, 1.0], 0.0, view.yaw);
    // Death resets pitch; spawn half a block behind the head center and
    // half a block above the lower face of its two-block head.
    let head = head_center(
        EntityView {
            pitch: 0.0,
            head_yaw: view.yaw,
            ..view
        },
        bounds.max[1] - bounds.min[1],
        0.0,
    );
    let position = [
        view.position[0] + head[0] - forward[0] * 0.5,
        view.position[1] + head[1] - 0.5,
        view.position[2] + head[2] - forward[2] * 0.5,
    ];
    let mut direction = forward;
    for axis in &mut direction {
        *axis += f64::from(mob.combat_random_float()? * 0.2 - 0.1);
    }
    let speed = f64::from(0.8 + world.random_float()? * 0.3);
    let length = direction.into_iter().map(|v| v * v).sum::<f64>().sqrt();
    (length > 0.0).then(|| (position, direction.map(|v| v * speed / length)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_head_and_tail_links_follow_their_whole_parent() {
        let view = EntityView::default();
        let mut body = Body::new(view);
        body.dry_progress = 5; // no incidental fin sway in the geometry control
        let [head, one, two, three, four] = body.update(view, 4.5, 0, false);
        assert_eq!(head.min, [-1.5, 1.25, 2.0]);
        assert_eq!(head.max, [1.5, 3.25, 5.0]);
        assert_eq!(one.min[2], -4.5);
        assert_eq!(two.min[2], -6.5);
        assert!((three.min[2] + 9.4).abs() < 1e-6);
        assert!((four.min[2] + 11.9).abs() < 1e-6);
        assert_eq!(four.max[1] - four.min[1], 1.0);
    }
}

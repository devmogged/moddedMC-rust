//! Loaded server-side Tremorzilla tail sweep. Each of the five regions
//! advances from the preceding one, not a single enlarged body radius.

use moddedmc_api::{
    abi::{CollisionBox, EntityView},
    content::World,
    entities::Entity,
    loaded_volume,
};

#[derive(Clone)]
pub(super) struct Pose {
    yaw: [f32; 21],
    cursor: usize,
    pitch: f32,
    twist: f32,
    feet: [f32; 2],
}
impl Pose {
    pub(super) fn new(yaw: f32) -> Self {
        Self {
            yaw: [yaw; 21],
            cursor: 0,
            pitch: 0.,
            twist: 0.,
            feet: [0.; 2],
        }
    }

    pub(super) fn step(&mut self, view: EntityView, transient: TailStep) {
        self.cursor = (self.cursor + 1) % self.yaw.len();
        self.yaw[self.cursor] = view.body_yaw;
        let delay = if transient.swimming { 2 } else { 20 };
        let prior = self.yaw[(self.cursor + self.yaw.len() - delay) % self.yaw.len()];
        let pitch = if transient.whip.is_some_and(|(_, frame)| frame > 10) {
            45.
        } else {
            0.
        };
        let twist = if let Some((before, frame)) = transient.whip {
            if before - view.body_yaw + frame as f32 > 15. {
                -70.
            } else {
                70.
            }
        } else if transient.sitting {
            prior - view.body_yaw + 90.
        } else {
            let age = transient.age as f32;
            prior - view.body_yaw
                + (f64::from(age * 0.4).sin() * f64::from(transient.swim_blend) * 25.) as f32
                + (f64::from(age * 0.03).sin() * 10.) as f32
        };
        let rate = if transient.whip.is_some() {
            25.
        } else if transient.swimming {
            20.
        } else {
            5.
        };
        self.pitch = approach(self.pitch, pitch, rate) % 360.;
        self.twist = approach(self.twist, twist, rate) % 360.;
    }

    /// The release samples the hind legs one block below the living body's
    /// feet. Native collision boxes preserve slabs and partial blocks.
    pub(super) fn settle_feet(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        view: EntityView,
        unturned_yaw: f32,
        scale: f32,
    ) {
        let (Ok(shapes), Some(min_y)) = (loaded_volume::require_movement_shapes(), world.min_y())
        else {
            return;
        };
        let yaw = f64::from(unturned_yaw).to_radians();
        let (sin, cos) = yaw.sin_cos();
        let [x, y, z] = view.position;
        for (index, height) in self.feet.iter_mut().enumerate() {
            let side = if index == 0 { 2.15_f32 } else { -2.15 };
            let at = [
                x + (cos * f64::from(side) - sin) * f64::from(scale),
                y - 1.,
                z + (sin * f64::from(side) + cos) * f64::from(scale),
            ];
            let [bx, _, bz] = at.map(f64::floor);
            let by = (at[1] + 0.001).floor();
            let base = (by - 3.).max(f64::from(min_y));
            if base >= by + 1. {
                continue;
            }
            let Some(boxes) = shapes.blocks(
                world,
                mob,
                CollisionBox {
                    min: [bx, base, bz],
                    max: [bx + 1., by + 1., bz + 1.],
                },
                &[],
            ) else {
                continue;
            };
            let distance = probe(&boxes, at, bx, by, bz, min_y);
            let next = if view.on_ground && *height < distance {
                (*height + 0.15).min(distance)
            } else if *height > 0. && *height != distance {
                (*height - 0.15).max(distance)
            } else {
                *height
            };
            *height = next.clamp(-3. * scale, 3. * scale);
        }
    }

    pub(super) fn leg_offset(&self, swim_blend: f32) -> f64 {
        f64::from(self.feet[0].max(self.feet[1]) * 0.8 * (1. - swim_blend))
    }

    pub(super) fn centres(
        &self,
        view: EntityView,
        height: f64,
        swimming: bool,
        leg_offset: f64,
    ) -> [[f64; 3]; 5] {
        let mut cursor = view.position;
        cursor[1] += height * 0.5 - leg_offset;
        let def = [
            [0., if swimming { 0. } else { -4. }, -3.5],
            [0., -0.25, -3.25],
            [0., 0., -2.5],
            [0., 0., -2.5],
            [0., 0., -2.],
        ];
        // This attack is selected only by an adult; juvenile scale never
        // enters the weapon volumes. Other body/visual geometry is separate.
        let (sp, cp) = (-self.pitch / 5.).to_radians().sin_cos();
        std::array::from_fn(|i| {
            let [x, y, z] = def[i];
            let yaw = view.body_yaw + self.twist / 5. * (i as f32 + 1.);
            let y_new = y * f64::from(cp) + z * f64::from(sp);
            let z_new = z * f64::from(cp) - y * f64::from(sp);
            let (s, c) = (-yaw).to_radians().sin_cos();
            cursor[0] += x * f64::from(c) + z_new * f64::from(s);
            cursor[1] += y_new;
            cursor[2] += z_new * f64::from(c) - x * f64::from(s);
            cursor
        })
    }
}

fn probe(boxes: &[CollisionBox], at: [f64; 3], bx: f64, by: f64, bz: f64, min_y: i32) -> f32 {
    let local = at.map(|axis| axis % 1.);
    let mut travel = 0.;
    for depth in 0..=3 {
        let yy = by - f64::from(depth);
        if yy < f64::from(min_y) {
            return travel;
        }
        let cell = [bx, yy, bz];
        let closest = boxes
            .iter()
            .filter_map(|bounds| {
                if (0..3).any(|i| bounds.min[i] >= cell[i] + 1. || bounds.max[i] <= cell[i]) {
                    return None;
                }
                let inside = std::array::from_fn::<_, 3, _>(|i| {
                    local[i].clamp(
                        (bounds.min[i] - cell[i]).max(0.),
                        (bounds.max[i] - cell[i]).min(1.),
                    )
                });
                let distance: f64 = (0..3).map(|i| (local[i] - inside[i]).powi(2)).sum();
                Some((distance, inside[1]))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, y)) = closest else {
            travel += 1.;
            continue;
        };
        let gap = (if at[1] < 0. { y } else { 1. - y }) as f32;
        travel += gap;
        if gap != 1. {
            break;
        }
    }
    travel
}

pub(super) struct TailStep {
    pub age: i32,
    pub swimming: bool,
    pub swim_blend: f32,
    pub sitting: bool,
    pub whip: Option<(f32, i64)>,
}

pub(super) fn whip_yaw(from: f32, current: f32, left: bool, frame: i64) -> f32 {
    if frame > 25 {
        return approach(current, from, 15.);
    }
    let turn = if frame < 5 {
        frame as f32 / 5. * -10.
    } else {
        ((frame as f32 - 10.) / 15.).clamp(0., 1.) * 170.
    };
    approach(current, from + if left { turn } else { -turn }, 70.)
}

fn approach(from: f32, to: f32, rate: f32) -> f32 {
    let turn = (to - from + 180.).rem_euclid(360.) - 180.;
    from + turn.clamp(-rate, rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hind_leg_samples_volume_below_feet_instead_of_assuming_a_full_block() {
        let lower_slab = CollisionBox {
            min: [0., 149., 0.],
            max: [1., 149.5, 1.],
        };
        let full = CollisionBox {
            min: [0., 149., 0.],
            max: [1., 150., 1.],
        };
        assert_eq!(
            probe(&[lower_slab], [0.5, 149.75, 0.5], 0., 149., 0., -64),
            0.5
        );
        assert_eq!(probe(&[full], [0.5, 149.5, 0.5], 0., 149., 0., -64), 0.5);
        let bottom = CollisionBox {
            min: [0., 148., 0.],
            max: [1., 149., 1.],
        };
        assert_eq!(
            probe(&[bottom], [0.5, 149.75, 0.5], 0., 149., 0., -64),
            1.25
        );
    }

    #[test]
    fn linked_centres_follow_release_pitch_and_heading() {
        let straight = Pose::new(0.);
        assert_eq!(
            straight.centres(EntityView::default(), 11., false, 0.),
            [
                [0., 1.5, -3.5],
                [0., 1.25, -6.75],
                [0., 1.25, -9.25],
                [0., 1.25, -11.75],
                [0., 1.25, -13.75]
            ]
        );
        let mut raised = Pose::new(0.);
        let mut view = EntityView::default();
        for f in 1..=20 {
            view.body_yaw = whip_yaw(0., view.body_yaw, true, f);
            raised.step(
                view,
                TailStep {
                    age: f as i32,
                    swimming: false,
                    swim_blend: 0.,
                    sitting: false,
                    whip: Some((0., f)),
                },
            );
        }
        let tail = raised.centres(view, 11., false, 0.);
        assert!(tail[4][1] > 2. && tail[4][0].abs() > 4.);
        assert!(tail[4][2] > 10.);
    }
}

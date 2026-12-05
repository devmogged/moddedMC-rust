//! Transient package projection of the 6.0.10 chain conveyor renderer.
//! The kinetic data owns the item; displays never contain transferable items.
use super::{ChainPackage, Offset, decode, package_position};
mod spans;
use crate::{
    display_model::ModelDisplay,
    kinetics::Kinetics,
    logistics_package,
    processing_recipes::item_id,
    steam_engine::{compose, rotate_vector, spin},
};
use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};
use std::collections::{HashMap, HashSet};

const PREFIX: &str = "create:moddedmc/parts/logistics/";

fn style(id: &str) -> Option<(&str, &str, f32)> {
    if !logistics_package::is_package(id) {
        return None;
    }
    let name = id.strip_prefix("create:")?;
    let (rigging, hook) = match name {
        "cardboard_package_12x12" => ("12x12", 23.),
        "cardboard_package_10x12" => ("10x12", 22.),
        "cardboard_package_10x8" => ("10x8", 18.),
        _ => ("12x10", 21.),
    };
    Some((name, rigging, hook / 16.))
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn norm(v: [f64; 3]) -> f64 {
    v.iter().map(|n| n * n).sum::<f64>().sqrt()
}

fn angle_lerp(from: f32, to: f32) -> f32 {
    from + ((to - from + 180.).rem_euclid(360.) - 180.) * 0.25
}

#[derive(Default)]
struct Physics {
    pos: Option<[f64; 3]>,
    motion: [f64; 3],
    yaw: f32,
}

impl Physics {
    // ChainConveyorBlockEntity.tickBoxVisuals. Preserve the spring and yaw
    // across transfers between conveyors, like the released client NetID.
    fn tick(&mut self, anchor: [f64; 3], yaw: f32) -> [f64; 3] {
        let target = add(anchor, [0., -9. / 16., 0.]);
        let pos = if let Some(mut pos) = self.pos {
            let diff = sub(pos, anchor);
            let distance = norm(diff);
            if distance > 1.5 {
                pos = add(anchor, diff.map(|v| v * 1.5 / distance));
            }
            self.motion = add(self.motion, [0., -0.25, 0.]).map(|v| v * 0.75);
            self.motion = add(self.motion, sub(anchor, pos).map(|v| v * 0.25));
            add(pos, self.motion)
        } else {
            target
        };
        self.pos = Some(pos);
        self.yaw = angle_lerp(self.yaw, yaw);
        target
    }

    fn transform(&self, target: [f64; 3], hook: f32, flipped: bool) -> ItemDisplay {
        let yaw = spin(1, self.yaw.to_radians());
        let diff = sub(add(target, [0., 0.5, 0.]), self.pos.unwrap_or(target));
        let [x, y, z] = rotate_vector(spin(1, -self.yaw.to_radians()), diff.map(|v| v as f32));
        let clamp = |v: f32| (v.to_degrees() * 0.5).clamp(-25., 25.).to_radians();
        let swing = compose(
            compose(yaw, spin(2, clamp((-x).atan2(y)))),
            spin(0, clamp(z.atan2(y))),
        );
        let rotation = if flipped {
            compose(swing, spin(1, std::f32::consts::PI))
        } else {
            swing
        };
        let offset = rotate_vector(rotation, [0., -hook + 7. / 16., 0.]);
        ItemDisplay {
            position: add(add(target, [0., 10. / 16., 0.]), offset.map(f64::from)),
            rotation,
            scale: 1.,
            context: 0,
            interpolation: 1,
        }
    }
}

#[derive(Default)]
struct PackageVisual {
    body: ModelDisplay,
    rigging: ModelDisplay,
    physics: Physics,
    seen: bool,
}

fn shaft_angle(pos: Pos, tick: u64, rpm: f32) -> f32 {
    // KineticBlockEntityRenderer.getAngleForBe: render time * RPM * 3/10
    // plus the transverse checkerboard offset, around the positive Y axis.
    let stagger = if (pos.x & 1) == (pos.z & 1) { 22.5 } else { 0. };
    ((tick as f64 * f64::from(rpm) * 0.3 + stagger).rem_euclid(360.) as f32).to_radians()
}

#[derive(Default)]
struct ConveyorVisual {
    wheel: ModelDisplay,
    shaft: ModelDisplay,
    previous_speed: Option<f32>,
    seen: bool,
}

impl ConveyorVisual {
    fn tick(&mut self, world: World<'_>, pos: Pos, tick: u64, rpm: f32) {
        self.seen = true;
        let pose = ItemDisplay {
            position: [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            rotation: [0., 0., 0., 1.],
            scale: 1.,
            context: 0,
            interpolation: 0,
        };
        let refresh = tick
            .wrapping_add(pos.x as u64)
            .wrapping_add(pos.z as u64)
            .is_multiple_of(20);
        let changed = self.previous_speed != Some(rpm);
        if self.previous_speed.is_none() || refresh {
            self.wheel
                .show_exterior(world, "create:moddedmc/parts/logistics/chain/wheel", &pose);
        }
        self.previous_speed = Some(rpm);
        if changed || refresh || rpm != 0. {
            self.shaft.show_exterior(
                world,
                "create:moddedmc/parts/logistics/chain/shaft",
                &ItemDisplay {
                    rotation: spin(1, shaft_angle(pos, tick.saturating_add(1), rpm)),
                    interpolation: 1,
                    ..pose
                },
            );
        }
    }

    fn clear(&mut self, world: World<'_>) {
        self.wheel.clear(world);
        self.shaft.clear(world);
    }
}

impl PackageVisual {
    fn tick(
        &mut self,
        world: World<'_>,
        package: &ChainPackage,
        anchor: [f64; 3],
        yaw: f32,
        reversed: bool,
    ) {
        let Some((name, rigging, hook)) = item_id(&package.item).and_then(style) else {
            return;
        };
        self.seen = true;
        let target = self.physics.tick(anchor, yaw);
        self.body.show(
            world,
            &format!("{PREFIX}package/{name}"),
            &self.physics.transform(target, hook, false),
        );
        self.rigging.show(
            world,
            &format!("{PREFIX}rigging/{rigging}"),
            &self.physics.transform(target, hook, reversed),
        );
    }

    fn clear(&mut self, world: World<'_>) {
        self.body.clear(world);
        self.rigging.clear(world);
    }
}

#[derive(Default)]
pub(crate) struct PackageVisuals {
    packages: HashMap<u64, PackageVisual>,
    owners: HashSet<Pos>,
    next_id: u64,
    spans: spans::Spans,
    conveyors: HashMap<Pos, ConveyorVisual>,
}

impl PackageVisuals {
    pub(super) fn owners(&self) -> impl Iterator<Item = Pos> + '_ {
        self.owners.iter().copied()
    }

    fn project(
        &mut self,
        world: World<'_>,
        pos: Pos,
        step: Option<Offset>,
        reversed: bool,
        package: &mut ChainPackage,
    ) {
        if !package.position.is_finite() {
            return;
        }
        self.owners.insert(pos);
        if package.visual_id == 0 {
            self.next_id += 1;
            package.visual_id = self.next_id;
        }
        let (anchor, yaw) = package_position(pos, package.position, step, reversed);
        self.packages
            .entry(package.visual_id)
            .or_default()
            .tick(world, package, anchor, yaw, reversed);
    }

    pub(super) fn tick(&mut self, world: World<'_>, kinetics: &mut Kinetics, positions: &[Pos]) {
        self.spans.tick(world, kinetics, positions);
        self.owners.clear();
        let tick = moddedmc_api::tick_count();
        for &pos in positions {
            let Some(be) = kinetics.get_mut(pos) else {
                continue;
            };
            let rpm = be.get_speed();
            let Some(conveyor) = be.conveyor.as_mut() else {
                continue;
            };
            self.conveyors
                .entry(pos)
                .or_default()
                .tick(world, pos, tick, rpm);
            let reversed = conveyor.reversed;
            for package in &mut conveyor.data.looping_packages {
                self.project(world, pos, None, reversed, package);
            }
            for group in &mut conveyor.data.travelling_packages {
                let Some(step) = decode(&group.target) else {
                    continue;
                };
                for package in &mut group.packages {
                    self.project(world, pos, Some(step), reversed, package);
                }
            }
        }
        self.conveyors.retain(|_, visual| {
            if std::mem::take(&mut visual.seen) {
                true
            } else {
                visual.clear(world);
                false
            }
        });
        self.packages.retain(|_, visual| {
            if std::mem::take(&mut visual.seen) {
                true
            } else {
                visual.clear(world);
                false
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaft_phase_matches_release_speed_and_transverse_parity() {
        let even = Pos { x: -2, y: 3, z: 0 };
        let odd = Pos { x: -1, ..even };
        let degrees = |pos, tick, rpm| shaft_angle(pos, tick, rpm).to_degrees();
        assert!((degrees(even, 0, 64.) - 22.5).abs() < 0.001);
        assert!((degrees(odd, 10, 64.) - 192.).abs() < 0.001);
        assert!((degrees(odd, 10, -64.) - 168.).abs() < 0.001);
        assert!((degrees(even, 200, 0.) - 22.5).abs() < 0.001);
    }

    #[test]
    fn released_hook_heights_and_reversed_rigging_share_pivot() {
        assert_eq!(
            style("create:cardboard_package_12x12"),
            Some(("cardboard_package_12x12", "12x12", 23. / 16.))
        );
        assert_eq!(
            style("create:rare_creeper_package"),
            Some(("rare_creeper_package", "12x10", 21. / 16.))
        );
        assert!(style("minecraft:paper").is_none());
        let mut physics = Physics::default();
        let anchor = [3., 4., 5.];
        let target = physics.tick(anchor, 0.);
        assert_eq!(target, [3., 4. - 9. / 16., 5.]);
        let body = physics.transform(target, 23. / 16., false);
        let rig = physics.transform(target, 23. / 16., true);
        assert_eq!(body.position, [3., 4. + 0.5 - 23. / 16., 5.]);
        assert_eq!(rig.position, body.position);
        assert_ne!(rig.rotation, body.rotation);
    }

    #[test]
    fn motion_is_bounded_and_yaw_crosses_wrap() {
        let mut physics = Physics::default();
        physics.tick([0., 0., 0.], 0.);
        for _ in 0..50 {
            physics.tick([50., 2., 3.], 0.);
        }
        assert!(norm(sub(physics.pos.unwrap(), [50., 2., 3.])) < 1.);
        assert!((angle_lerp(350., 10.) - 355.).abs() < 1e-5);
    }
}

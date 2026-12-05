//! Project the two directed strands of each released conveyor connection.
//! A pair of crossed chain-textured planes per segment keeps the width fixed
//! on slopes and long spans. The stock display path cannot scroll UVs.
use super::super::{Offset, package_position, stats};
use super::{add, norm, sub};
use crate::{
    display_model::ModelDisplay,
    kinetics::Kinetics,
    steam_engine::{compose, spin},
};
use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};
use std::collections::HashMap;

const GUARD: &str = "create:moddedmc/parts/logistics/chain/guard";
const SEGMENT: f64 = 2.;

fn geometry(pos: Pos, step: Offset, reverse: bool) -> ([f64; 3], [f64; 3], f64, f32, [f32; 4]) {
    let start = package_position(pos, 0., Some(step), reverse).0;
    let end = package_position(pos, stats(step, reverse).length, Some(step), reverse).0;
    let delta = sub(end, start);
    let length = norm(delta);
    let yaw = delta[0].atan2(delta[2]) as f32;
    let pitch = delta[1].atan2(delta[0].hypot(delta[2])) as f32;
    let rotation = compose(
        compose(spin(1, yaw), spin(0, std::f32::consts::FRAC_PI_2 - pitch)),
        spin(1, std::f32::consts::FRAC_PI_4),
    );
    (start, delta.map(|v| v / length), length, yaw, rotation)
}

fn segments(length: f64) -> impl Iterator<Item = (f64, u8, f32)> {
    (0..(length / SEGMENT).ceil() as usize).map(move |i| {
        let start = i as f64 * SEGMENT;
        let len = (length - start).min(SEGMENT);
        let units = (len * 16.).round().clamp(1., 32.) as u8;
        // Small residual correction, keeping endpoints exact. Models have
        // lengths in sixteenths, so the width remains essentially constant.
        (
            start + len / 2.,
            units,
            (len * 16. / f64::from(units)) as f32,
        )
    })
}

#[derive(Default)]
struct Strand {
    guard: ModelDisplay,
    chain: Vec<ModelDisplay>,
    reversed: Option<bool>,
    seen: bool,
}

impl Strand {
    fn update(&mut self, world: World<'_>, pos: Pos, step: Offset, reverse: bool, refresh: bool) {
        self.seen = true;
        if self.reversed == Some(reverse) && !refresh {
            return;
        }
        self.reversed = Some(reverse);
        let (start, direction, length, yaw, rotation) = geometry(pos, step, reverse);
        self.guard.show_exterior(
            world,
            GUARD,
            &ItemDisplay {
                position: [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
                rotation: spin(1, yaw),
                scale: 1.,
                context: 0,
                interpolation: 0,
            },
        );
        let count = (length / SEGMENT).ceil() as usize;
        for mut old in self.chain.drain(count.min(self.chain.len())..) {
            old.clear(world);
        }
        self.chain.resize_with(count, ModelDisplay::default);
        for (display, (center, units, scale)) in self.chain.iter_mut().zip(segments(length)) {
            display.show(
                world,
                &format!("create:moddedmc/parts/logistics/chain/span_{units}"),
                &ItemDisplay {
                    position: add(start, direction.map(|v| v * center)),
                    rotation,
                    scale,
                    context: 0,
                    interpolation: 0,
                },
            );
        }
    }

    fn clear(&mut self, world: World<'_>) {
        self.guard.clear(world);
        for segment in &mut self.chain {
            segment.clear(world);
        }
    }
}

#[derive(Default)]
pub(super) struct Spans {
    strands: HashMap<(Pos, Offset), Strand>,
}

impl Spans {
    pub(super) fn tick(&mut self, world: World<'_>, kinetics: &Kinetics, positions: &[Pos]) {
        let time = moddedmc_api::tick_count();
        for &pos in positions {
            let Some(conveyor) = kinetics.get(pos).and_then(|be| be.conveyor.as_ref()) else {
                continue;
            };
            let refresh = time
                .wrapping_add(pos.x as u64)
                .wrapping_add(pos.z as u64)
                .is_multiple_of(20);
            for step in conveyor.connections() {
                self.strands.entry((pos, step)).or_default().update(
                    world,
                    pos,
                    step,
                    conveyor.reversed,
                    refresh,
                );
            }
        }
        self.strands.retain(|_, strand| {
            if std::mem::take(&mut strand.seen) {
                true
            } else {
                strand.clear(world);
                false
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_strands_and_slopes_follow_the_package_anchors() {
        let pos = Pos { x: 0, y: 0, z: 0 };
        for step in [[6, 0, 0], [8, 3, -4], [30, 0, 0]] {
            let (start, axis, len, _, rotation) = geometry(pos, step, false);
            let end = add(start, axis.map(|v| v * len));
            let expected = package_position(pos, stats(step, false).length, Some(step), false).0;
            assert!(norm(sub(end, expected)) < 1e-6);
            let reversed = geometry(pos, step, true).0;
            assert!(norm(sub(start, reversed)) > 0.5);
            let rotated = crate::steam_engine::rotate_vector(rotation, [0., 1., 0.]);
            assert!(norm(sub(axis, rotated.map(f64::from))) < 1e-5);
            let mut last = 0.;
            for (center, units, scale) in segments(len) {
                let half = f64::from(units) * f64::from(scale) / 32.;
                assert!((center - half - last).abs() < 1e-6);
                last = center + half;
            }
            assert!((last - len).abs() < 1e-6);
        }
    }
}

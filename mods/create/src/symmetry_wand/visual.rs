//! Released white dust/end-rod path cues for real accepted mirror placements.
//! The cosmetic sequence never advances the authoritative world's random source.
use std::sync::atomic::{AtomicU64, Ordering};

use moddedmc_api::{
    Pos,
    content::World,
    effects::{self, ParticleOption},
    entities::Entity,
};

// The release widens the float literal 0.8f to double.
const DENSITY: f64 = 0.800_000_011_920_929;
const MAX_EFFECT_DISTANCE: f64 = 100.0;
static VISUAL_SEQUENCE: AtomicU64 = AtomicU64::new(0x7265_666c_6563_7400);

fn visual_sample() -> f64 {
    let mut value = VISUAL_SEQUENCE.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^= value >> 31;
    (value >> 11) as f64 / 9_007_199_254_740_992.0
}

#[derive(Clone, Copy, Debug)]
struct Trace {
    start: [f64; 3],
    step: [f64; 3],
    steps: usize,
}

impl Trace {
    fn new(origin: Pos, target: Pos) -> Option<Self> {
        let start = [origin.x, origin.y, origin.z].map(|value| f64::from(value) + 0.5);
        let end = [target.x, target.y, target.z].map(|value| f64::from(value) + 0.5);
        let diff: [f64; 3] = std::array::from_fn(|i| end[i] - start[i]);
        let length = diff.iter().map(|v| v * v).sum::<f64>().sqrt();
        if length > MAX_EFFECT_DISTANCE {
            // Keep an unusually large configured mirror from emitting an
            // unbounded particle series. This is visual only, not placement admission.
            return None;
        }
        let step = if length == 0.0 {
            [0.0; 3]
        } else {
            diff.map(|v| v / length * DENSITY)
        };
        let steps = if length == 0.0 {
            0
        } else {
            (length / step.iter().map(|v| v * v).sum::<f64>().sqrt()) as usize
        };
        Some(Self { start, step, steps })
    }

    fn at(self, i: usize) -> [f64; 3] {
        std::array::from_fn(|axis| self.start[axis] + self.step[axis] * i as f64)
    }

    fn dust(self) -> impl Iterator<Item = [f64; 3]> {
        (3..self.steps.saturating_sub(1)).map(move |i| self.at(i))
    }

    fn ends(self) -> [[f64; 3]; 2] {
        [self.at(2), self.at(self.steps)]
    }
}

pub(super) fn placement(world: World<'_>, actor: Entity<'_>, origin: Pos, targets: &[Pos]) {
    let viewer = actor.id();
    if actor.as_player().is_none() || viewer == 0 || targets.len() > 8 {
        return;
    }
    let Some(view) = actor.view() else {
        return;
    };
    let mirror = [origin.x, origin.y, origin.z].map(f64::from);
    if view.position.iter().zip(mirror).map(|(a, b)| (a - b).powi(2)).sum::<f64>()
        > MAX_EFFECT_DISTANCE * MAX_EFFECT_DISTANCE
    {
        return;
    }
    let Ok(api) = effects::require() else { return };
    if api.require_particle_options().is_err() {
        return;
    }
    // The placing player is always a released recipient. Existing native
    // directional packets do not expose the actual tracking-player set; never
    // guess other viewers or broadcast unrelated placement positions.
    for target in targets {
        let Some(trace) = Trace::new(origin, *target) else {
            continue;
        };
        for pos in trace.dust() {
            api.particles_with_options(
                world,
                "minecraft:dust",
                pos,
                [0.0, visual_sample() * -40.0, 0.0],
                1.0,
                0,
                ParticleOption::Dust { rgb: [255; 3], scale: 1.0 },
                Some(viewer),
            );
        }
        for pos in trace.ends() {
            api.particles_with_options(
                world,
                "minecraft:end_rod",
                pos,
                [0.0, visual_sample() / 32.0, 0.0],
                1.0,
                0,
                ParticleOption::None,
                Some(viewer),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_density_keeps_two_end_rods_and_excludes_the_first_and_last_dust_cells() -> Result<(), &'static str> {
        let origin = Pos { x: 0, y: 150, z: 0 };
        let target = Pos { x: 5, y: 150, z: 0 };
        let trace = Trace::new(origin, target).ok_or("five-block visual trace")?;
        assert_eq!(trace.steps, 6);
        assert_eq!(trace.dust().collect::<Vec<_>>(), vec![trace.at(3), trace.at(4)]);
        assert_eq!(trace.ends(), [trace.at(2), trace.at(6)]);
        let zero = Trace::new(origin, origin).ok_or("zero-length visual trace")?;
        assert_eq!(zero.dust().count(), 0);
        assert_eq!(zero.ends(), [[0.5, 150.5, 0.5]; 2]);
        assert!(Trace::new(origin, Pos { x: 101, ..origin }).is_none());
        Ok(())
    }
}

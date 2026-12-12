//! Zeta ClusterShape.Provider, including the blend across the angle seam.
use std::f64::consts::PI;

use moddedmc_api::{Pos, worldgen_sampling::Simplex};

use super::{Cluster, JavaRandom};

pub(super) struct Shape<'a> {
    noise: &'a Simplex,
    center: Pos,
    pub radius: [i32; 3],
}

fn radii(center: Pos, size: [i32; 2], variation: [i32; 2]) -> [i32; 3] {
    let seed = 31 * (31 * (31 + i64::from(center.x)) + i64::from(center.y)) + i64::from(center.z);
    let mut random = JavaRandom::new(seed);
    [0, 1, 0].map(|axis| size[axis] + random.next_int(variation[axis]))
}

impl<'a> Shape<'a> {
    pub fn around(cluster: &'a Cluster, center: Pos) -> Self {
        Self {
            noise: &cluster.noise,
            center,
            radius: radii(center, cluster.size, cluster.variation),
        }
    }

    pub fn contains(&self, pos: Pos) -> bool {
        let [rx, ry, rz] = self.radius;
        let dx = f64::from(pos.x - self.center.x) / f64::from(rx);
        let dy = f64::from(pos.y - self.center.y) / f64::from(ry);
        let dz = f64::from(pos.z - self.center.z) / f64::from(rz);
        let distance_sq = dx * dx + dy * dy + dz * dz;
        if distance_sq > 1. {
            return false;
        }
        let distance = distance_sq.sqrt();
        let phi = dz.atan2(dx);
        let theta = if distance == 0. {
            0.
        } else {
            (dy / distance).acos()
        };
        let x = f64::from(self.center.x);
        let y = theta + f64::from(self.center.z);
        let mut noise = self.noise.sample(phi + x, y, false);
        const CUTOFF: f64 = PI * 3. / 4.;
        if phi > CUTOFF {
            let edge = self.noise.sample(-PI + x, y, false);
            noise += (phi - CUTOFF) / (PI - CUTOFF) * (edge - noise);
        }
        noise + 0.5 > distance
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        stone_clusters::{config, source_pos, styles},
        world_generation::chunk_seeds,
    };
    use moddedmc_api::worldgen_features::Source;

    #[test]
    fn zeta_source_and_palette_match_java_across_negative_chunks() {
        // java.util.Random with Zeta's per-chunk salt and per-position radius seed.
        let src = Source {
            world_seed: 12345,
            seed: 0,
            chunk_x: -4,
            chunk_z: -7,
            bottom_y: -64,
            top_y: 320,
            tag: 0,
        };
        let seed = chunk_seeds(src.world_seed as i64, config::hash("corundum"));
        let mut rng = JavaRandom::new(seed(src.chunk_x, src.chunk_z));
        let pos = Pos {
            x: -51,
            y: 54,
            z: -97,
        };
        assert_eq!(source_pos(&mut rng, src, 400, 0, 64), Some(pos));
        assert_eq!(radii(pos, [36, 14], [8, 6]), [42, 16, 43]);
        assert_eq!(styles::colors(pos), [8, 5]);
        assert_eq!(
            styles::colors(Pos {
                x: 46,
                y: 34,
                z: -22
            }),
            [5, 6]
        );
    }
}

//! Quark UndergroundStyle evaluates the floor before the ceiling and walls.
use std::{cell::Cell, sync::OnceLock};

use moddedmc_api::{
    Pos,
    worldgen_features::{Placement, Region},
    worldgen_sampling::TerrainState,
};

use super::{Blocks, Host, JavaRandom, Kind};
use crate::{
    CONTENT,
    corundum::{COLORS, FACES},
};

// The engine dispatches one target's accepted sources synchronously in X/Z
// order. Zeta carries the target's Random across all of them. A new feature,
// new target or restart of the ordered sweep starts a new stream.
pub(super) struct Stream {
    target: u64,
    source: (i32, i32),
    pub random: JavaRandom,
}

thread_local! {
    static LAST: Cell<Option<Stream>> = const { Cell::new(None) };
}

impl Stream {
    pub fn for_target(placement: Placement, seed: i64) -> Self {
        let target = placement.target_seed;
        let source = (placement.source.chunk_x, placement.source.chunk_z);
        let random = LAST
            .take()
            .filter(|last| last.target == target && last.source < source)
            .map_or_else(|| JavaRandom::new(seed), |last| last.random);
        Self {
            target,
            source,
            random,
        }
    }

    pub fn finish(self) {
        LAST.set(Some(self));
    }
}

pub(super) struct Crystals {
    chance: f64,
    cluster: f64,
    sides: f64,
    double: f64,
}

impl Crystals {
    pub fn new(config: &serde_json::Value) -> Self {
        let chance = |key: &str, default| config[key].as_f64().unwrap_or(default).clamp(0., 1.);
        Self {
            chance: chance("crystalChance", 0.16),
            cluster: chance("crystalClusterChance", 0.2),
            sides: chance("crystalClusterOnSidesChance", 0.6),
            double: chance("doubleCrystalChance", 0.2),
        }
    }
}

pub(super) fn colors(src: Pos) -> [usize; 2] {
    // BlockPos inherits Vec3i.hashCode(). The high nibble chooses from the
    // eight colors not already assigned to the floor.
    let hash = src
        .y
        .wrapping_add(src.z.wrapping_mul(31))
        .wrapping_mul(31)
        .wrapping_add(src.x);
    let mut random = JavaRandom::new(i64::from(hash));
    let ceiling = random.next_int(8) as usize;
    let floor = random.next_int(9) as usize;
    [floor, ceiling + usize::from(ceiling >= floor)]
}

struct Palette {
    block: u32,
    clusters: [[Option<u32>; 2]; 6],
}

impl Palette {
    fn get(color: usize) -> Option<&'static Self> {
        static PALETTES: [OnceLock<Option<Palette>>; 9] = [const { OnceLock::new() }; 9];
        PALETTES[color]
            .get_or_init(|| {
                let content = CONTENT.get()?;
                let name = COLORS[color].0;
                let block = content.state(&format!("quark:{name}_corundum"))?;
                let clusters = FACES.map(|(face, ..)| {
                    [false, true].map(|wet| {
                        content.state(&format!(
                            "quark:{name}_corundum_cluster[facing={face},waterlogged={wet}]"
                        ))
                    })
                });
                Some(Self { block, clusters })
            })
            .as_ref()
    }
}

pub(super) struct Style<'a> {
    host: &'a Host,
    kind: &'a Kind,
    blocks: &'a Blocks,
    colors: [usize; 2],
    random: &'a mut JavaRandom,
}

impl<'a> Style<'a> {
    pub fn new(
        host: &'a Host,
        kind: &'a Kind,
        blocks: &'a Blocks,
        center: Pos,
        random: &'a mut JavaRandom,
    ) -> Self {
        Self {
            host,
            kind,
            blocks,
            colors: colors(center),
            random,
        }
    }

    fn state(&self, region: &Region<'_>, pos: Pos) -> Option<(u32, TerrainState)> {
        let id = region.read(pos)?;
        Some((id, self.host.sampling.terrain_state(id)?))
    }

    pub fn fill(&mut self, region: &mut Region<'_>, pos: Pos, old: u32, state: TerrainState) {
        let exposed = |dy| {
            state.solid_render
                && self
                    .state(region, pos.offset(0, dy, 0))
                    .is_some_and(|(_, s)| s.replaceable)
        };
        let floor = exposed(1);
        let ceiling = !floor && exposed(-1);
        if matches!(self.kind, Kind::Permafrost) {
            if !floor && !ceiling {
                static ICE: OnceLock<Option<u32>> = OnceLock::new();
                if let Some(ice) = ICE.get_or_init(|| CONTENT.get()?.state("minecraft:packed_ice"))
                {
                    region.replace(pos, old, *ice);
                }
            } else if region.replace(pos, old, self.blocks.output)
                && floor
                && self.random.next_double() < 0.015
            {
                for i in 1..=3 + self.random.next_int(3) {
                    let up = pos.offset(0, i, 0);
                    let Some((air, s)) = self.state(region, up) else {
                        break;
                    };
                    if !s.air || !region.replace(up, air, self.blocks.output) {
                        break;
                    }
                }
            }
            return;
        }
        if !floor && !ceiling {
            if state.solid_render
                && FACES[2..].iter().any(|(_, _, _, [x, _, z])| {
                    self.state(region, pos.offset(*x, 0, *z))
                        .is_some_and(|(_, s)| s.replaceable)
                })
            {
                region.replace(pos, old, self.blocks.output);
            }
            return;
        }
        if self.random.next_double() >= self.host.crystals.chance {
            return;
        }
        let dy = if floor { 1 } else { -1 };
        let crystal = pos.offset(0, dy, 0);
        if !FACES[2..].iter().any(|(_, _, _, [x, _, z])| {
            self.state(region, crystal.offset(*x, 0, *z))
                .is_some_and(|(_, s)| s.can_occlude)
        }) {
            return;
        }
        let Some(palette) = Palette::get(self.colors[usize::from(ceiling)]) else {
            return;
        };
        self.crystal(
            region,
            crystal,
            usize::from(floor),
            palette,
            self.host.crystals.cluster,
        );
        if self.random.next_double() < self.host.crystals.double {
            let second = crystal.offset(0, dy, 0);
            if self.state(region, second).is_some_and(|(_, s)| s.air) {
                self.crystal(region, second, usize::from(floor), palette, 0.);
            }
        }
    }

    fn crystal(
        &mut self,
        region: &mut Region<'_>,
        pos: Pos,
        face: usize,
        palette: &Palette,
        chance: f64,
    ) {
        let Some((old, state)) = self.state(region, pos) else {
            return;
        };
        if self.random.next_double() < chance {
            if let Some(id) = palette.clusters[face][usize::from(state.water_source)] {
                region.replace(pos, old, id);
            }
        } else if region.replace(pos, old, palette.block) {
            for (dir, (_, _, _, [dx, dy, dz])) in FACES.into_iter().enumerate() {
                let side = pos.offset(dx, dy, dz);
                if let Some((air, s)) = self.state(region, side)
                    && s.air
                    && self.random.next_double() < self.host.crystals.sides
                    && let Some(id) = palette.clusters[dir][0]
                {
                    region.replace(side, air, id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::worldgen_features::Source;

    #[test]
    fn overlapping_sources_advance_the_stream_but_a_new_pass_restarts_it() {
        let mut p = Placement {
            source: Source {
                world_seed: 12345,
                seed: 0,
                tag: 1,
                chunk_x: -1,
                chunk_z: 2,
                bottom_y: -64,
                top_y: 320,
            },
            anchor: Pos::default(),
            target_seed: 1234,
            chunk_x: 0,
            chunk_z: 0,
        };
        let mut first = Stream::for_target(p, 42);
        assert_eq!(first.random.next_int(100), 30);
        first.finish();
        p.source.chunk_z += 1;
        let mut next = Stream::for_target(p, 42);
        assert_eq!(next.random.next_int(100), 63);
        next.finish();
        p.source.chunk_z -= 1;
        let mut replay = Stream::for_target(p, 42);
        assert_eq!(replay.random.next_int(100), 30);
        replay.finish();
        p.source.chunk_z += 1;
        p.target_seed += 1;
        assert_eq!(Stream::for_target(p, 42).random.next_int(100), 30);
    }
}

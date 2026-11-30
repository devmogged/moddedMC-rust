//! The released rim and drain models on straight fluid pipes.

use std::collections::HashMap;

use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};

use crate::{DIRECTIONS, display_model::ModelDisplay};

use super::network_graph::BlockFace;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fitting {
    Rim,
    Drain,
}

#[derive(Default)]
pub(crate) struct Active(HashMap<BlockFace, (Fitting, ModelDisplay)>);

impl Active {
    pub(super) fn set(&mut self, world: World<'_>, pos: Pos, side: u8, next: Option<Fitting>) {
        let face = BlockFace { pos, side };
        let Some(next) = next else {
            if let Some((_, mut display)) = self.0.remove(&face) {
                display.clear(world);
            }
            return;
        };
        let (previous, display) = self
            .0
            .entry(face)
            .or_insert_with(|| (next, ModelDisplay::default()));
        if *previous == next && display.entity_id().is_some() {
            return;
        }
        let part = match next {
            Fitting::Rim => "rim",
            Fitting::Drain => "drain",
        };
        let side = DIRECTIONS[usize::from(side)];
        let model = format!("create:moddedmc/parts/fluid_pipe/{part}/{side}");
        display.show(
            world,
            &model,
            &ItemDisplay {
                position: [pos.x, pos.y, pos.z].map(|value| f64::from(value) + 0.5),
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
                context: 0,
                interpolation: 0,
            },
        );
        *previous = next;
    }

    pub(super) fn clear(&mut self, world: World<'_>, pos: Pos) {
        for side in 0..6 {
            self.set(world, pos, side, None);
        }
    }
}

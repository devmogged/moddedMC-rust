//! The released rim and drain models for fluid pipes.

use std::collections::HashMap;

use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};

use crate::{DIRECTIONS, contraption::StructureTransform, display_model::ModelDisplay};

use super::network_graph::BlockFace;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fitting {
    Rim,
    Drain,
    DrainWithConnector,
}

impl Fitting {
    fn model(self, side: u8) -> String {
        let part = match self {
            Self::Rim => "rim",
            Self::Drain => "drain",
            Self::DrainWithConnector => "drain_with_connector",
        };
        let side = DIRECTIONS[usize::from(side)];
        format!("create:moddedmc/parts/fluid_pipe/{part}/{side}")
    }
}

fn pose(position: [i32; 3], interpolation: i32) -> ItemDisplay {
    ItemDisplay {
        position: position.map(|value| f64::from(value) + 0.5),
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: 1.0,
        context: 0,
        interpolation,
    }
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
        display.show(world, &next.model(side), &pose([pos.x, pos.y, pos.z], 0));
        *previous = next;
    }

    pub(super) fn clear(&mut self, world: World<'_>, pos: Pos) {
        for side in 0..6 {
            self.set(world, pos, side, None);
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Mounted {
    local: [i32; 3],
    model: String,
    display: ModelDisplay,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MountedPipes {
    pub(crate) visual_states: HashMap<usize, u32>,
    pub(crate) parts: Vec<Mounted>,
}

impl Mounted {
    pub(super) fn new(local: [i32; 3], side: u8, fitting: Fitting) -> Self {
        Self {
            local,
            model: fitting.model(side),
            display: ModelDisplay::default(),
        }
    }

    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        transform: StructureTransform,
        translation: [f32; 3],
        interpolation: i32,
    ) {
        let shown = transform.item_display(pose(self.local, interpolation), translation);
        self.display.show(world, &self.model, &shown);
    }

    pub(crate) fn clear(mut self, world: World<'_>) {
        self.display.clear(world);
    }
}

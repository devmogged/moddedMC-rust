//! Per-slot projection of Create 6.0.10 FactoryPanelModel and its value-box filter.
use super::{
    Compound, GaugeState, RequestFeedback, SLOTS, boolean, connection_visual::PanelConnections,
    filter, integer, string,
};
use crate::{
    DISPLAYS, STACKS,
    belt_inventory::{self, TransportedItemStack},
    display_model::ModelDisplay,
    filtering::{self, compound},
    steam_engine::{compose, rotate_vector, spin},
};
use fastnbt::Value;
use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

const PREFIX: &str = "create:moddedmc/parts/logistics/factory/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    face: u8,
    facing: u8,
    restocker: bool,
    active: bool,
    red: bool,
}

impl Look {
    fn body(self) -> &'static str {
        match (self.restocker, self.active) {
            (false, false) => "panel",
            (false, true) => "panel_with_bulb",
            (true, false) => "panel_restocker",
            (true, true) => "panel_restocker_with_bulb",
        }
    }
}

fn slot_offset(slot: usize) -> [f32; 3] {
    [
        if slot.is_multiple_of(2) { 0.5 } else { 0. },
        0.,
        if slot < 2 { 0.5 } else { 0. },
    ]
}

fn poses(pos: Pos, state: GaugeState, slot: usize, block_item: bool) -> (ItemDisplay, ItemDisplay) {
    // FactoryPanelModel: translate in the unrotated block's local frame,
    // then rotate about its center by Y(180), X(xRot+90), Y(yRot).
    let (x, y) = state.angles();
    let x = f32::from(x).to_radians();
    let y = f32::from(y).to_radians();
    let rotation = compose(
        spin(1, y),
        compose(spin(0, x), spin(1, std::f32::consts::PI)),
    );
    let center = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
    let offset = slot_offset(slot);
    let shifted = rotate_vector(rotation, offset);
    let model = ItemDisplay {
        position: std::array::from_fn(|i| center[i] + f64::from(shifted[i])),
        // ItemDisplayRenderer.submitInner adds Y(180) after this rotation.
        // Cancel that flip for the asymmetric released block model.
        rotation: compose(rotation, spin(1, std::f32::consts::PI)),
        scale: 1.,
        context: 0,
        interpolation: 0,
    };
    // FactoryPanelSlotPositioning uses the center of the inset panel face.
    let sample_offset = rotate_vector(
        rotation,
        [offset[0] - 0.25, 1.5 / 16. - 0.5, offset[2] - 0.25],
    );
    let sample_rotation = compose(
        spin(1, y + std::f32::consts::PI),
        spin(0, std::f32::consts::FRAC_PI_2 - x),
    );
    let scale = 0.5 * (if block_item { 1. } else { 0.5 } + 1. / 64.);
    let z = rotate_vector(
        sample_rotation,
        [0., 0., if block_item { 0. } else { -0.15 * scale }],
    );
    let sample = ItemDisplay {
        position: std::array::from_fn(|i| center[i] + f64::from(sample_offset[i] + z[i])),
        rotation: sample_rotation,
        scale,
        context: 8,
        interpolation: 0,
    };
    (model, sample)
}

#[derive(Default)]
struct PanelVisual {
    body: ModelDisplay,
    bulb: ModelDisplay,
    connections: PanelConnections,
    sample: Option<Value>,
    filter: Option<TransportedItemStack>,
    last: Option<Look>,
    filter_block: bool,
}

impl PanelVisual {
    fn clear(&mut self, world: World<'_>) {
        self.body.clear(world);
        self.bulb.clear(world);
        self.connections.clear(world);
        if let Some(item) = self.filter.take() {
            belt_inventory::remove_display(world, &item);
        }
        self.sample = None;
        self.last = None;
    }

    fn update(
        &mut self,
        world: World<'_>,
        pos: Pos,
        state: GaugeState,
        slot: usize,
        panel: &Compound,
        (restocker, refresh, feedback): (bool, bool, &RequestFeedback),
    ) {
        let active = integer(panel, "FilterAmount", 0) > 0;
        let missing_address = active
            && (restocker
                || matches!(panel.get("TargetedBy"), Some(fastnbt::Value::List(c)) if !c.is_empty()))
            && string(panel, "RecipeAddress").trim().is_empty();
        let look = Look {
            face: state.face,
            facing: state.facing,
            restocker,
            active,
            red: boolean(panel, "RedstonePowered") || missing_address,
        };
        self.connections.update(
            world,
            pos,
            state,
            slot,
            panel,
            (restocker, refresh, feedback),
        );
        let sample = filter(panel);
        let sample_changed = sample != self.sample.as_ref();
        if sample_changed {
            self.filter_block = sample
                .and_then(|item| fastnbt::to_bytes(item).ok())
                .and_then(|bytes| STACKS.get()?.info(&bytes))
                .is_some_and(|info| info.block);
            if let Some(item) = self.filter.take() {
                belt_inventory::remove_display(world, &item);
            }
            self.sample = sample.cloned();
            self.filter = sample.cloned().map(|mut item| {
                // Only the transient display receives the lighting marker;
                // the actual filter and exact-item matching stay unchanged.
                filtering::mark_exterior_display(&mut item);
                TransportedItemStack::new(item)
            });
        }
        let changed = self.last != Some(look);
        if !changed
            && !sample_changed
            && !refresh
            && self.body.entity_id().is_some()
            && (!active || self.bulb.entity_id().is_some())
        {
            return;
        }
        let (body_pose, filter_pose) = poses(pos, state, slot, self.filter_block);
        if changed || refresh || self.body.entity_id().is_none() {
            self.body
                .show_exterior(world, &format!("{PREFIX}{}", look.body()), &body_pose);
        }
        if active {
            if changed || refresh || self.bulb.entity_id().is_none() {
                let name = if look.red { "bulb_red" } else { "bulb_light" };
                self.bulb
                    .show_exterior(world, &format!("{PREFIX}{name}"), &body_pose);
            }
        } else {
            self.bulb.clear(world);
        }
        // The display API has no per-display light override; the released
        // additive bulb glow remains a client rendering check.
        if let (Some(&displays), Some(item)) = (DISPLAYS.get(), &mut self.filter) {
            belt_inventory::render_stack(world, displays, item, filter_pose);
        }
        self.last = Some(look);
    }
}

type Visuals = HashMap<(usize, Pos), [PanelVisual; 4]>;
static VISIBLE: LazyLock<Mutex<Visuals>> = LazyLock::new(Mutex::default);

pub(super) fn clear(world: World<'_>, pos: Pos) {
    if let Some(mut slots) = VISIBLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), pos))
    {
        for slot in &mut slots {
            slot.clear(world);
        }
    }
}

pub(super) fn update(
    world: World<'_>,
    pos: Pos,
    state: GaugeState,
    fields: &Compound,
    time: i64,
    feedback: &[RequestFeedback; 4],
) {
    let mut visible = VISIBLE.lock().unwrap_or_else(PoisonError::into_inner);
    let slots = visible.entry((world.id(), pos)).or_default();
    let restocker = boolean(fields, "Restocker");
    for (index, slot) in slots.iter_mut().enumerate() {
        if let Some(panel) = fields.get(SLOTS[index]).and_then(compound) {
            slot.update(
                world,
                pos,
                state,
                index,
                panel,
                (restocker, time.rem_euclid(20) == 0, &feedback[index]),
            );
        } else {
            slot.clear(world);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_filter_centers_select_their_slot_on_all_mountings() {
        let pos = Pos {
            x: 10,
            y: 20,
            z: 30,
        };
        for state in GaugeState::variants() {
            for slot in 0..4 {
                let (body, sample) = poses(pos, state, slot, true);
                let local =
                    std::array::from_fn(|i| (sample.position[i] - [10., 20., 30.][i]) as f32);
                assert_eq!(state.slot(local), slot);
                let normal = rotate_vector(sample.rotation, [0., 0., -1.]);
                let outward = crate::kinetics::FACES[state.outward() as usize];
                let dot: f32 = normal.iter().zip(outward).map(|(a, b)| a * b as f32).sum();
                assert!((dot - 1.).abs() < 0.00001);
                // The real client's extra Y(180) must put the recessed
                // model center exactly at the filter's release slot center.
                let center = rotate_vector(
                    compose(body.rotation, spin(1, std::f32::consts::PI)),
                    [-0.25, 1.5 / 16. - 0.5, -0.25],
                );
                for (axis, offset) in center.into_iter().enumerate() {
                    assert!(
                        (body.position[axis] + f64::from(offset) - sample.position[axis]).abs()
                            < 0.00001
                    );
                }
            }
        }
    }
}

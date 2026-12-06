//! Create 6.0.10's sliding and folding door panel transforms.

use std::collections::{HashMap, HashSet};

use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    stacks::ItemDisplay,
};

use crate::{StateIds, contraption::PaletteEntry, display_model::ModelDisplay, sliding_door};

const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
const NORMALS: [[f64; 2]; 4] = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
const MODEL_YAWS: [f64; 4] = [90.0, 0.0, 270.0, 180.0];
const FULL_TRAVEL: u8 = 20;
const TRAVEL_PER_TICK: u8 = 3;

#[derive(Clone, Copy, Debug)]
pub(crate) struct DoorPose {
    path: &'static str,
    folds: bool,
    direction: usize,
    right: bool,
    addon_windowed: Option<bool>,
}

impl DoorPose {
    pub(crate) fn new(path: &'static str, folds: bool, direction: usize, right: bool) -> Self {
        Self {
            path,
            folds,
            direction,
            right,
            addon_windowed: None,
        }
    }

    pub(crate) fn with_addon_model(mut self, windowed: Option<bool>) -> Self {
        self.addon_windowed = windowed;
        self
    }

    pub(crate) fn from_entry(entry: &PaletteEntry) -> Option<Self> {
        let (path, folds, addon) = sliding_door::visual_model(&entry.name)?;
        let facing = entry.properties.get("facing")?;
        Some(Self {
            path,
            folds,
            direction: FACINGS.iter().position(|key| key == facing)?,
            right: entry.properties.get("hinge")? == "right",
            addon_windowed: addon.then(|| {
                entry
                    .properties
                    .get("windowed")
                    .is_some_and(|value| value == "true")
            }),
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DoorVisual {
    progress: u8,
    panels: [ModelDisplay; 2],
}

impl DoorVisual {
    pub(crate) fn new(open: bool) -> Self {
        Self {
            progress: if open { FULL_TRAVEL } else { 0 },
            panels: Default::default(),
        }
    }

    pub(crate) fn needs_tick(&self, open: bool) -> bool {
        self.progress != if open { FULL_TRAVEL } else { 0 }
    }

    pub(crate) fn advance(&mut self, open: bool) {
        self.progress = if open {
            (self.progress + TRAVEL_PER_TICK).min(FULL_TRAVEL)
        } else {
            self.progress.saturating_sub(TRAVEL_PER_TICK)
        };
    }

    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        pose: DoorPose,
        pos: Pos,
        transform: impl Fn(ItemDisplay) -> ItemDisplay,
    ) {
        for (index, model) in self.panels.iter_mut().enumerate() {
            let (part, mut shown) = panel_pose(pose, index == 0, self.progress);
            shown.position[0] += f64::from(pos.x);
            shown.position[1] += f64::from(pos.y);
            shown.position[2] += f64::from(pos.z);
            let id = match pose.addon_windowed {
                None => format!("create:moddedmc/parts/doors/{}/{part}", pose.path),
                Some(false) => format!("{}{part}", pose.path),
                Some(true) => format!("{}{part}_windowed", pose.path),
            };
            model.show(world, &id, &transform(shown));
        }
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        for model in &mut self.panels {
            model.clear(world);
        }
    }
}

fn rotate(yaw: f64, [x, z]: [f64; 2]) -> [f64; 2] {
    let (sin, cos) = yaw.to_radians().sin_cos();
    [x * cos + z * sin, z * cos - x * sin]
}

fn panel_pose(door: DoorPose, first: bool, progress: u8) -> (&'static str, ItemDisplay) {
    let travel = f64::from(progress) / f64::from(FULL_TRAVEL);
    let squared = travel * travel;
    let normal = NORMALS[door.direction];
    let [dx, dz] = normal.map(|component| component * (travel * 10.0).min(1.0) / 32.0);
    let yaw = MODEL_YAWS[door.direction];
    let (part, position, yaw) = if door.folds {
        let sign = if door.right { -1.0 } else { 1.0 };
        let hinge = 91.0 * sign * squared;
        let fold = if first { 0.0 } else { -181.0 * sign * squared };
        // Apply SlidingDoorRenderer's pivot offsets to the baked model's center.
        let mut center = [0.5, if door.right { 0.0 } else { 0.5 }];
        if !first {
            center = rotate(fold, center);
            center[1] += sign / 2.0;
        }
        center = rotate(hinge, center);
        if door.right {
            center[1] += 1.0;
        }
        let [x, z] = rotate(yaw, [center[0] - 0.5, center[1] - 0.5]);
        (
            if first ^ door.right {
                "fold_left"
            } else {
                "fold_right"
            },
            [0.5 + x + dx, 0.5 - 1.0 / 512.0, 0.5 + z + dz],
            yaw + hinge + fold,
        )
    } else {
        let side = NORMALS[(door.direction + if door.right { 1 } else { 3 }) % 4];
        let [x, z] = side.map(|component| component * squared * 13.0 / 16.0);
        (
            if first { "block_bottom" } else { "block_top" },
            [
                0.5 + x + dx,
                if first { 0.5 } else { 1.5 - 1.0 / 512.0 },
                0.5 + z + dz,
            ],
            yaw,
        )
    };
    // The vanilla item display turns the centered item model by half a turn.
    let (sin, cos) = (((yaw - 180.0) as f32).to_radians() * 0.5).sin_cos();
    (
        part,
        ItemDisplay {
            position,
            rotation: [0.0, sin, 0.0, cos],
            scale: 1.0,
            context: 0,
            interpolation: 1,
        },
    )
}

#[derive(Clone, Copy)]
pub(crate) struct StationaryState {
    pub(crate) pose: DoorPose,
    pub(crate) open: bool,
    pub(crate) special_model: bool,
}

#[derive(Default)]
pub(crate) struct StationaryDoors {
    doors: HashMap<Pos, (StationaryState, DoorVisual)>,
    moving: HashSet<Pos>,
    game_time: Option<i64>,
}

impl StationaryDoors {
    pub(crate) fn event(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        event: &ContentEvent,
        addon: bool,
    ) {
        if event.reason == content::NEIGHBOR_CHANGED {
            return;
        }
        let door = |state| {
            states
                .sliding_doors
                .get(&state)
                .filter(|door| door.pose.addon_windowed.is_some() == addon)
        };
        let before = door(event.previous);
        let after = door(event.state);
        let pos = event.position;
        if let Some(door) = after.filter(|door| door.special_model) {
            let (state, visual) = self.doors.entry(pos).or_insert_with(|| {
                (
                    *door,
                    DoorVisual::new(before.map_or(door.open, |old| old.open)),
                )
            });
            *state = *door;
            visual.show(world, state.pose, pos, |shown| shown);
            if visual.needs_tick(door.open) {
                self.moving.insert(pos);
            }
        } else if let Some((_, mut visual)) = self.doors.remove(&pos) {
            self.moving.remove(&pos);
            visual.clear(world);
        }
    }

    pub(crate) fn tick(&mut self, world: World<'_>, time: u64) {
        let time = world.game_time().unwrap_or(time as i64);
        if self.game_time.replace(time) == Some(time) {
            return;
        }
        self.moving.retain(|pos| {
            let Some((state, visual)) = self.doors.get_mut(pos) else {
                return false;
            };
            visual.advance(state.open);
            visual.show(world, state.pose, *pos, |shown| shown);
            visual.needs_tick(state.open)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_panels_keep_the_shared_hinge_for_either_hand() {
        fn hinge(shown: ItemDisplay, z: f64) -> [f64; 2] {
            let [_, sin, _, cos] = shown.rotation.map(f64::from);
            // Include the client item renderer's half turn.
            let x = 0.5;
            let z = 0.5 - z;
            let s = 2.0 * sin * cos;
            let c = 1.0 - 2.0 * sin * sin;
            [
                shown.position[0] + x * c + z * s,
                shown.position[2] + z * c - x * s,
            ]
        }

        for right in [false, true] {
            let door = DoorPose::new("andesite_door", true, 0, right);
            let (first_edge, second_edge) = if right { (0.0, 0.5) } else { (0.5, 0.0) };
            for progress in [0, 3, 12, 20] {
                let first = hinge(panel_pose(door, true, progress).1, first_edge);
                let second = hinge(panel_pose(door, false, progress).1, second_edge);
                assert!((first[0] - second[0]).abs() < 1.0e-6);
                assert!((first[1] - second[1]).abs() < 1.0e-6);
            }
        }
    }

    #[test]
    fn released_models_start_against_the_closed_door_frame() {
        let frames = [
            (0, [0.25, 0.90625], [0.5, 0.90625]),
            (1, [0.09375, 0.25], [0.09375, 0.5]),
            (2, [0.75, 0.09375], [0.5, 0.09375]),
            (3, [0.90625, 0.75], [0.90625, 0.5]),
        ];
        for (direction, folded_center, sliding_center) in frames {
            for (folds, local_z, expected) in
                [(true, 0.25, folded_center), (false, 0.5, sliding_center)]
            {
                let door = DoorPose::new("andesite_door", folds, direction, false);
                let shown = panel_pose(door, true, 0).1;
                let [_, sin, _, cos] = shown.rotation.map(f64::from);
                let x = 0.5 - 0.09375;
                let z = 0.5 - local_z;
                let s = 2.0 * sin * cos;
                let c = 1.0 - 2.0 * sin * sin;
                let actual = [
                    shown.position[0] + x * c + z * s,
                    shown.position[2] + z * c - x * s,
                ];
                assert!((actual[0] - expected[0]).abs() < 1.0e-6);
                assert!((actual[1] - expected[1]).abs() < 1.0e-6);
            }
        }
    }

    #[test]
    fn sliding_panel_offsets_follow_the_hinge_and_facing() {
        let door = DoorPose {
            path: "brass_door",
            folds: false,
            direction: 0,
            right: false,
            addon_windowed: None,
        };
        assert_eq!(panel_pose(door, true, 0).1.position, [0.5, 0.5, 0.5]);
        assert_eq!(
            panel_pose(door, true, 20).1.position,
            [-0.3125, 0.5, 0.46875]
        );
        let right = DoorPose {
            right: true,
            ..door
        };
        assert_eq!(
            panel_pose(right, true, 20).1.position,
            [1.3125, 0.5, 0.46875]
        );
    }
}

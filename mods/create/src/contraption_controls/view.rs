use fastnbt::Value;
use moddedmc_api::{Pos, content::World, stacks::ItemDisplay};

use crate::{
    belt_inventory::TransportedItemStack, directed_detector::orientation,
    display_model::ModelDisplay, filtering, kinetics::FACES,
};

use super::{Control, FACES as CONTROL_FACES};

const BUTTON: &str = "create:moddedmc/parts/contraption_controls/button";
const ENABLED: &str = "create:moddedmc/parts/contraption_controls/indicator_0";
const DISABLED: &str = "create:moddedmc/parts/contraption_controls/indicator_4";

#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    button: ModelDisplay,
    indicator: ModelDisplay,
    filter: Option<TransportedItemStack>,
    pressed_at: Option<i64>,
}

impl View {
    pub(crate) fn press(&mut self, world: World<'_>) {
        self.pressed_at = world.game_time();
    }

    pub(super) fn animating(&self) -> bool {
        self.pressed_at.is_some()
    }

    pub(crate) fn show(
        &mut self,
        world: World<'_>,
        control: Control,
        (disabled, filter): (bool, Option<&Value>),
        shown: ItemDisplay,
        transform: impl Fn(ItemDisplay) -> ItemDisplay,
    ) {
        let turns = CONTROL_FACES
            .into_iter()
            .find_map(|(face, turns)| (face == control.facing).then_some(turns))
            .unwrap_or_default();
        let yaw = i16::from(turns) * 90;
        let shown = ItemDisplay {
            rotation: orientation(0, yaw),
            ..shown
        };
        self.indicator.show(
            world,
            if disabled { DISABLED } else { ENABLED },
            &transform(shown),
        );
        let depth = self
            .pressed_at
            .zip(world.game_time())
            .map_or(0.0, |(at, now)| {
                let elapsed = now.saturating_sub(at);
                if elapsed >= 24 {
                    self.pressed_at = None;
                    0.0
                } else {
                    -0.875_f64.powi(elapsed as i32) / 24.0
                }
            });
        let axis = FACES[usize::from(control.facing)].map(f64::from);
        let [x, y, z] = shown.position;
        self.button.show(
            world,
            BUTTON,
            &transform(ItemDisplay {
                position: [
                    x - axis[0] * depth * 0.325,
                    y + depth,
                    z - axis[2] * depth * 0.325,
                ],
                ..shown
            }),
        );
        let center = control.filter_center().map(|coord| f64::from(coord) - 0.5);
        filtering::render(
            world,
            filter,
            &mut self.filter,
            transform(ItemDisplay {
                position: [x + center[0], y + center[1] + depth, z + center[2]],
                rotation: orientation(67, yaw),
                scale: 0.36,
                ..shown
            }),
        );
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        self.button.clear(world);
        self.indicator.clear(world);
        if let Some(filter) = self.filter.take() {
            crate::belt_inventory::remove_display(world, &filter);
        }
    }
}

#[derive(Default)]
pub(crate) struct Stationary {
    parts: std::collections::HashMap<Pos, (Control, super::Data, View)>,
}

impl Stationary {
    pub(crate) fn show_at(
        &mut self,
        world: World<'_>,
        pos: Pos,
        control: Control,
        data: super::Data,
        pressed: bool,
    ) {
        let (mount, saved, view) = self
            .parts
            .entry(pos)
            .or_insert_with(|| (control, super::Data::default(), View::default()));
        *mount = control;
        *saved = data;
        if pressed {
            view.press(world);
        }
        Self::draw(world, pos, control, saved, view);
    }

    fn draw(world: World<'_>, pos: Pos, control: Control, data: &super::Data, view: &mut View) {
        view.show(
            world,
            control,
            (data.disabled, data.filter.as_ref()),
            ItemDisplay {
                position: [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5),
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
                context: 0,
                interpolation: 1,
            },
            |shown| shown,
        );
    }

    pub(crate) fn tick(&mut self, world: World<'_>) {
        for (&pos, (control, data, view)) in &mut self.parts {
            if view.animating() {
                Self::draw(world, pos, *control, data, view);
            }
        }
    }

    pub(crate) fn clear_at(&mut self, world: World<'_>, pos: Pos) {
        if let Some((_, _, mut view)) = self.parts.remove(&pos) {
            view.clear(world);
        }
    }
}

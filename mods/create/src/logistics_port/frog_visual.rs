//! Transient Frogport render projection of Create 6.0.10's released renderer.
//! Inventory ownership and animation time remain in the authoritative port.
use super::{FROG, Port, raw_snapshot, state};
use crate::{
    CONTENT, EFFECTS,
    belt_tunnel::read,
    display_model::ModelDisplay,
    logistics_chain,
    processing_recipes::item_id,
    steam_engine::{compose, rotate_vector, spin},
};
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    effects::{ParticleOption, SOUND_BLOCKS},
    stacks::ItemDisplay,
};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

mod manual;
use manual::ManualOpen;

const PREFIX: &str = "create:moddedmc/parts/logistics/";
const HINGE: [f32; 3] = [0., 2. / 16., 3. / 16.];

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5)
}

fn translated(origin: [f64; 3], delta: [f32; 3]) -> [f64; 3] {
    std::array::from_fn(|i| origin[i] + f64::from(delta[i]))
}

fn transform(position: [f64; 3], rotation: [f32; 4], scale: f32) -> ItemDisplay {
    // ItemDisplayRenderer applies a 180-degree Y rotation to the item model.
    // Cancel it here so the released block-model orientation is preserved.
    // Its centered JSON origin is also offset by (+0.5,-0.5,+0.5); move the
    // display entity by the inverse offset so `position` remains the model center.
    let rotation = compose(rotation, spin(1, std::f32::consts::PI));
    let offset = rotate_vector(rotation, [-0.5, 0.5, -0.5]);
    ItemDisplay {
        position: translated(position, offset),
        rotation,
        scale,
        context: 0,
        interpolation: 1,
    }
}

fn hinged_transform(origin: [f64; 3], yaw: [f32; 4], pitch: f32) -> ItemDisplay {
    let rot = spin(0, pitch.to_radians());
    let rotation = compose(yaw, rot);
    // The released head model's hinge is offset from its JSON origin. Keep that
    // point fixed while the head pitches around it.
    let fixed_hinge = rotate_vector(yaw, HINGE);
    let rotated_hinge = rotate_vector(rotation, HINGE);
    let delta = std::array::from_fn(|i| fixed_hinge[i] - rotated_hinge[i]);
    transform(translated(origin, delta), rotation, 1.)
}

fn head_transform(origin: [f64; 3], yaw: [f32; 4], pitch: f32) -> ItemDisplay {
    hinged_transform(origin, yaw, pitch)
}

fn tongue_transform(origin: [f64; 3], yaw: [f32; 4], pitch: f32, scale: f32) -> ItemDisplay {
    let rotation = compose(yaw, spin(0, pitch.to_radians()));
    // Unlike the released head, the generated length variants are recentered
    // at [8, 8, 8]: their model origin is the tongue root. Place that origin at
    // the released hinge, then let the uniform display scale grow the tongue
    // away from the fixed root.
    let root = translated(origin, rotate_vector(yaw, HINGE));
    transform(root, rotation, scale)
}

#[derive(Debug, Default)]
struct Pose {
    head: f32,
    tongue_pitch: f32,
    tongue_length: f32,
    box_scale: f32,
    box_distance: f32,
}

fn pose(diff: [f32; 3], progress: Option<f32>, depositing: bool, anticipation: f32) -> Pose {
    let length = diff.iter().map(|v| v * v).sum::<f32>().sqrt().max(1.);
    let horizontal = diff[0].hypot(diff[2]);
    let pitch = diff[1].atan2(horizontal + 3. / 16.).to_degrees();
    let head = (pitch * 2.).clamp(60., 100.);
    let mut out = Pose {
        tongue_pitch: pitch,
        ..Pose::default()
    };
    if let Some(p) = progress {
        if depositing {
            let modifier = (1. - ((p - 0.25) * 4. - 1.).powi(4)).max(0.);
            out.box_distance = (length * ((p - 0.25) * 3.).min(1.)).max(length * modifier);
            out.tongue_length = length * (1. - ((p * 1.25 - 0.25) * 4. - 1.).powi(4)).max(0.);
            out.head = head * (1. - ((p * 1.25) * 2. - 1.).powi(4)).max(0.);
            out.box_scale = 0.25 + p * 0.75;
        } else {
            out.tongue_length = length * (1. - p * 1.25).max(0.).powi(5);
            out.head = head * (1. - (((p * 1.5).powi(2) - 0.5) * 2.).clamp(0., 1.));
            out.box_scale = (1. - p * 1.25).max(0.5);
            out.box_distance = out.tongue_length;
        }
    } else if anticipation > 0. {
        out.head = head * (1. - ((anticipation * 1.25) * 2. - 1.).powi(4)).max(0.);
    }
    out
}

fn tongue_variant(length: f32) -> Option<u32> {
    let n = (length * 8.).round().clamp(0., 48.) as u32;
    (n != 0).then_some(n)
}

fn rigging(style: &str) -> &str {
    if style.ends_with("12x12") {
        "12x12"
    } else if style.ends_with("10x12") {
        "10x12"
    } else if style.ends_with("10x8") {
        "10x8"
    } else {
        "12x10"
    }
}

#[derive(Default)]
struct Frog {
    body: ModelDisplay,
    head: ModelDisplay,
    head_pose: Option<ItemDisplay>,
    tongue: ModelDisplay,
    package: ModelDisplay,
    rigging: ModelDisplay,
    incarnation: Option<u64>,
    busy: bool,
    previous_ticks: u8,
    anticipation: u8,
    force_poll: bool,
    style: Option<String>,
    manual: ManualOpen,
}

impl Frog {
    fn clear(&mut self, world: World<'_>) {
        self.body.clear(world);
        self.head.clear(world);
        self.head_pose = None;
        self.tongue.clear(world);
        self.package.clear(world);
        self.rigging.clear(world);
    }

    fn tick(&mut self, world: World<'_>, pos: Pos, time: u64) -> bool {
        if !self.force_poll
            && self.incarnation.is_some()
            && !self.busy
            && self.anticipation == 0
            && !self.manual.active()
            && !(time.wrapping_add(pos.x as u64).wrapping_add(pos.z as u64)).is_multiple_of(5)
        {
            return true;
        }
        self.force_poll = false;
        let Some((before, port)) = raw_snapshot(world, pos) else {
            return false;
        };
        if self.incarnation != Some(before.incarnation) {
            self.clear(world);
            self.incarnation = Some(before.incarnation);
            self.busy = false;
            self.previous_ticks = 0;
            self.style = None;
        }
        self.manual.bind(before.incarnation);
        let origin = center(pos);
        let target = port
            .target
            .as_ref()
            .filter(|target| target.kind == "create:chain_conveyor")
            .and_then(|target| logistics_chain::visual_target_position(world, pos, target));
        let mut diff = target.map_or([0.; 3], |v| {
            std::array::from_fn(|i| (v[i] - origin[i]) as f32)
        });
        let yaw = if target.is_some() {
            diff[0].atan2(diff[2]) + std::f32::consts::PI
        } else {
            port.placed_yaw.to_radians()
        };
        let yaw = spin(1, if yaw.is_finite() { yaw } else { 0. });
        let busy = port.busy();
        let progress = busy.then_some(1. - f32::from(port.animation_ticks.min(10)) / 10.);
        if !busy || !port.deposit {
            diff[1] -= 0.75;
        }
        let started = busy && (!self.busy || port.animation_ticks > self.previous_ticks);
        if started {
            self.anticipation = 0;
            self.style = None;
            start_effects(world, pos, &port, target);
        }
        if let Some(item) = port.animated_package.as_ref() {
            self.style = item_id(item)
                .and_then(|id| id.strip_prefix("create:"))
                .map(str::to_owned);
        }
        if port.deposit
            && busy
            && self.previous_ticks > 8
            && port.animation_ticks <= 8
            && let (Some(target), Some(effects)) = (target, EFFECTS.get())
        {
            effects.play_sound(
                world,
                target,
                "minecraft:block.chain.step",
                SOUND_BLOCKS,
                0.25,
                1.2,
            );
        }
        if !busy {
            self.style = None;
        }
        let anticipation = f32::from(self.anticipation) / 10.;
        let mut shape = pose(diff, progress, port.deposit, anticipation);
        if self.manual.tick(moddedmc_api::tick_count())
            && let Some(effects) = EFFECTS.get()
        {
            effects.play_sound(
                world,
                origin,
                "create:frogport_close",
                SOUND_BLOCKS,
                1.,
                1.375,
            );
        }
        shape.head = shape.head.max(self.manual.progress * 60.);
        shape.tongue_length = shape.tongue_length.max(self.manual.progress * 0.25);
        if target.is_none() && !busy {
            shape.tongue_pitch = 0.;
        }
        self.body.show_exterior(
            world,
            "create:moddedmc/parts/logistics/frogport/body",
            &transform(origin, yaw, 1.),
        );
        let head_model = if port.goggles {
            "create:moddedmc/parts/logistics/frogport/head_goggles"
        } else {
            "create:moddedmc/parts/logistics/frogport/head"
        };
        let head = head_transform(origin, yaw, shape.head);
        if self.head_pose.is_some_and(|previous| previous != head) {
            // The ordinary display update interpolates position, not rotation.
            // Only restart the transform clock when this hinged pose changes.
            self.head
                .show_exterior_interpolated(world, head_model, &head, 1);
        } else {
            self.head.show_exterior(world, head_model, &head);
        }
        self.head_pose = Some(head);
        if let Some(n) = tongue_variant(shape.tongue_length) {
            // Stock display ABI has uniform scale only. These 1/8-block
            // length models preserve the released width, thickness and hinge.
            self.tongue.show_exterior(
                world,
                &format!("{PREFIX}frogport/tongue_{n}"),
                &tongue_transform(origin, yaw, shape.tongue_pitch, 6.),
            );
        } else {
            self.tongue.clear(world);
        }
        if let Some(style) = self.style.as_ref().filter(|_| {
            busy && shape.box_scale >= 0.45 && (!port.deposit || progress.is_some_and(|p| p <= 0.7))
        }) {
            let length = diff.iter().map(|v| v * v).sum::<f32>().sqrt();
            let mut offset = if length > 0.0001 {
                diff.map(|v| v / length * shape.box_distance)
            } else {
                [0.; 3]
            };
            offset[1] += 3. / 16. - if port.deposit { 0.75 } else { 0. };
            let display = transform(
                translated(origin, offset),
                [0., 0., 0., 1.],
                shape.box_scale,
            );
            self.package
                .show(world, &format!("{PREFIX}package/{style}"), &display);
            if port.deposit {
                self.rigging.show(
                    world,
                    &format!("{PREFIX}rigging/{}", rigging(style)),
                    &display,
                );
            } else {
                self.rigging.clear(world);
            }
        } else {
            self.package.clear(world);
            self.rigging.clear(world);
        }
        self.busy = busy;
        self.previous_ticks = port.animation_ticks;
        self.anticipation = match self.anticipation {
            0 | 10.. => 0,
            n => n + 1,
        };
        true
    }
}

fn start_effects(world: World<'_>, pos: Pos, port: &Port, target: Option<[f64; 3]>) {
    let Some(effects) = EFFECTS.get() else {
        return;
    };
    effects.play_sound(
        world,
        center(pos),
        "create:frogport_open",
        SOUND_BLOCKS,
        0.5,
        1.,
    );
    effects.play_sound(
        world,
        center(pos),
        if port.deposit {
            "create:frogport_deposit"
        } else {
            "create:frogport_catch"
        },
        SOUND_BLOCKS,
        1.,
        1.,
    );
    if !port.deposit
        && let (Some(target), Some(rope)) =
            (target, CONTENT.get().and_then(|c| c.state("create:rope")))
    {
        effects.particles_with_options(
            world,
            "minecraft:block",
            target,
            [0., 0.125, 0.],
            0.,
            5,
            ParticleOption::Block(rope),
            None,
        );
    }
}

type Frogs = HashMap<usize, HashMap<Pos, Frog>>;
static FROGS: Mutex<Option<Frogs>> = Mutex::new(None);

pub(super) fn manual_opened(world: World<'_>, pos: Pos, incarnation: u64, viewer: &str) {
    let mut frogs = FROGS.lock().unwrap_or_else(PoisonError::into_inner);
    let frog = frogs
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .entry(pos)
        .or_default();
    frog.manual
        .opened(incarnation, viewer, moddedmc_api::tick_count());
    frog.force_poll = true;
}

pub(super) fn manual_view(world: World<'_>, pos: Pos, incarnation: u64, viewer: &str) {
    let mut frogs = FROGS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(frog) = frogs
        .as_mut()
        .and_then(|worlds| worlds.get_mut(&world.id()))
        .and_then(|frogs| frogs.get_mut(&pos))
    {
        frog.manual
            .observe(incarnation, viewer, moddedmc_api::tick_count());
    }
}

pub(super) fn notify(world: World<'_>, pos: Pos) {
    FROGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .entry(pos)
        .or_default()
        .force_poll = true;
}

pub(super) fn anticipate(world: World<'_>, pos: Pos) {
    let mut frogs = FROGS.lock().unwrap_or_else(PoisonError::into_inner);
    let frog = frogs
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .entry(pos)
        .or_default();
    if frog.anticipation == 0 {
        frog.anticipation = 1;
    }
    frog.force_poll = true;
}

pub(super) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    let mut frogs = FROGS.lock().unwrap_or_else(PoisonError::into_inner);
    let frogs = frogs
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default();
    for event in events {
        if state(event.state).is_none() && state(event.previous).is_none() {
            continue;
        }
        if event.reason != content::UNLOADED
            && state(read(world, event.position)).is_some_and(|s| s.block == FROG)
        {
            frogs.entry(event.position).or_default().force_poll = true;
        } else if let Some(mut frog) = frogs.remove(&event.position) {
            frog.clear(world);
        }
    }
    frogs.retain(|&pos, frog| {
        if state(read(world, pos)).is_some_and(|s| s.block == FROG) && frog.tick(world, pos, time) {
            true
        } else {
            frog.clear(world);
            false
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered_center(display: ItemDisplay) -> [f64; 3] {
        translated(
            display.position,
            rotate_vector(display.rotation, [0.5, -0.5, 0.5]),
        )
    }

    fn rendered_rotation(display: ItemDisplay) -> [f32; 4] {
        compose(display.rotation, spin(1, std::f32::consts::PI))
    }

    fn rendered_hinge(display: ItemDisplay, scale: f32) -> [f64; 3] {
        translated(
            rendered_center(display),
            rotate_vector(rendered_rotation(display), HINGE.map(|v| v * scale)),
        )
    }

    fn assert_vec3_close(actual: [f64; 3], expected: [f64; 3]) {
        assert!(
            actual
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-5),
            "actual {actual:?} did not match expected {expected:?}"
        );
    }

    fn assert_rotation_close(actual: [f32; 4], expected: [f32; 4]) {
        for axis in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]] {
            let actual = rotate_vector(actual, axis);
            let expected = rotate_vector(expected, axis);
            assert!(
                actual
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 1e-5),
                "actual rotation basis {actual:?} did not match expected {expected:?}"
            );
        }
    }

    #[test]
    fn item_display_cancels_renderer_rotation_and_centers_model_for_all_yaws() {
        let origin = [3., 4., 5.];
        for angle in [0., 90., 180., 270.] {
            let yaw = spin(1, angle * std::f32::consts::PI / 180.);
            let display = transform(origin, yaw, 1.);
            assert_vec3_close(rendered_center(display), origin);
            let actual_forward = rotate_vector(rendered_rotation(display), [0., 0., -1.]);
            let expected_forward = rotate_vector(yaw, [0., 0., -1.]);
            assert!(
                actual_forward
                    .iter()
                    .zip(expected_forward)
                    .all(|(a, b)| (a - b).abs() < 1e-5),
                "yaw {angle}: actual {actual_forward:?}, expected {expected_forward:?}"
            );
        }
    }

    #[test]
    fn released_head_hinge_and_recentered_tongue_root_stay_fixed() {
        let origin = [3., 4., 5.];
        for angle in [0., 90., 180., 270.] {
            let yaw = spin(1, angle * std::f32::consts::PI / 180.);
            let fixed = translated(origin, rotate_vector(yaw, HINGE));
            for pitch in [0_f32, 35., 80.] {
                let expected_rotation = compose(yaw, spin(0, pitch.to_radians()));
                let head = head_transform(origin, yaw, pitch);
                assert_vec3_close(rendered_hinge(head, 1.), fixed);
                assert_rotation_close(rendered_rotation(head), expected_rotation);
                let tongue = tongue_transform(origin, yaw, pitch, 6.);
                assert_vec3_close(rendered_center(tongue), fixed);
                assert_rotation_close(rendered_rotation(tongue), expected_rotation);
                assert_eq!(tongue.scale, 6.);
            }
        }
        assert_eq!(tongue_variant(0.), None);
        assert_eq!(tongue_variant(0.25), Some(2));
        assert_eq!(tongue_variant(6.), Some(48));
        assert_eq!(tongue_variant(7.), Some(48));
    }
    #[test]
    fn release_curves_extend_and_retract() {
        let diff = [0., 1., -2.];
        let catch = pose(diff, Some(0.), false, 0.);
        assert!((catch.tongue_length - 5f32.sqrt()).abs() < 1e-5);
        assert_eq!(pose(diff, Some(1.), false, 0.).tongue_length, 0.);
        assert_eq!(pose(diff, Some(0.), true, 0.).tongue_length, 0.);
        assert!(pose(diff, Some(0.4), true, 0.).tongue_length > 2.);
        assert_eq!(pose(diff, Some(1.), true, 0.).head, 0.);
        assert!(pose(diff, None, false, 0.4).head > 50.);
    }
}

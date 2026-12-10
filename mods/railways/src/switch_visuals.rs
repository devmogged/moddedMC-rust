//! Released switch flag, handle and track indicator presentation.
use std::{
    collections::HashMap,
    f64::consts::{FRAC_PI_2, PI, TAU},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::BlockDisplay,
    content::{self, Content, ContentEvent, World},
    services::create_switch_views::{self, SwitchViews, View},
    stacks::{self, Displays, ItemDisplay, ItemInterpolation, ItemTransforms},
};

const ANDESITE: &str = "railways:track_switch_andesite";
const BRASS: &str = "railways:track_switch_brass";
const FLAG: &str = "railways:moddedmc/parts/switch/andesite_flag";
const HANDLE: &str = "railways:moddedmc/parts/switch/andesite_handle";
const BRASS_FLAG: &str = "railways:moddedmc/parts/switch/brass_flag";

static VIEWS: OnceLock<SwitchViews> = OnceLock::new();
static TRANSFORMS: OnceLock<ItemTransforms> = OnceLock::new();
static INTERPOLATION: OnceLock<ItemInterpolation> = OnceLock::new();
static WORLDS: LazyLock<Mutex<HashMap<usize, Loaded>>> = LazyLock::new(Mutex::default);

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = VIEWS.set(create_switch_views::require()?);
    let _ = TRANSFORMS.set(stacks::require_item_transforms()?);
    let _ = INTERPOLATION.set(stacks::require_item_interpolation()?);
    Ok(())
}

#[derive(Default)]
struct Loaded {
    revision: Option<u64>,
    views: HashMap<Pos, View>,
    switches: HashMap<Pos, Switch>,
}

#[derive(Default)]
struct Switch {
    angle: f64,
    flag: Part,
    handle: Part,
    overlay: Part,
}

#[derive(Clone, Copy, PartialEq)]
struct Pose {
    position: [f64; 3],
    rotation: [f32; 4],
}

#[derive(Default)]
struct Part {
    entity: Option<i32>,
    model: String,
    pose: Option<Pose>,
}

impl Part {
    fn remove(&mut self, world: World<'_>, displays: Displays) {
        if let Some(entity) = self.entity.take() {
            displays.remove(world, entity);
        }
        self.pose = None;
        self.model.clear();
    }

    fn show(&mut self, world: World<'_>, displays: Displays, model: &str, pose: Pose) {
        if self.entity.is_some() && self.pose == Some(pose) && self.model == model {
            return;
        }
        // Sample world light above the opaque carrier, while drawing at the
        // source model's original center. Translation stays constant on updates.
        let mut anchor = pose.position;
        anchor[1] += 1.0;
        let transform = ItemDisplay {
            position: anchor,
            rotation: pose.rotation,
            scale: 1.0,
            context: 0,
            interpolation: 1,
        };
        if self.model == model
            && self.entity.is_some_and(|id| {
                INTERPOLATION
                    .get()
                    .is_some_and(|api| api.update(world, id, &transform, 1))
            })
        {
            self.pose = Some(pose);
            return;
        }
        self.remove(world, displays);
        let stack = fastnbt::nbt!({
            "id": "minecraft:paper", "count": 1i32,
            "components": {"minecraft:item_model": model}
        });
        self.entity = fastnbt::to_bytes(&stack).ok().and_then(|bytes| {
            TRANSFORMS.get()?.spawn(
                world,
                &bytes,
                &BlockDisplay {
                    position: anchor,
                    translation: [0.0, -1.0, 0.0],
                    rotation: pose.rotation,
                    scale: [1.0; 3],
                    transform_interpolation: 1,
                    position_interpolation: 1,
                    brightness: -1,
                },
                0,
            )
        });
        if self.entity.is_some() {
            self.pose = Some(pose);
            self.model = model.into();
        }
    }
}

fn switch_facing(selector: &str) -> Option<(bool, f64)> {
    let (id, props) = selector.strip_suffix(']')?.split_once('[')?;
    if !matches!(id, ANDESITE | BRASS) {
        return None;
    }
    // AngleHelper.horizontalAngle uses the released horizontal facing angle.
    let yaw = match super::hardware::property(props, "facing")? {
        "south" => 0.0,
        "west" => FRAC_PI_2,
        "north" => PI,
        "east" => -FRAC_PI_2,
        _ => return None,
    };
    Some((id == BRASS, yaw))
}

fn overlay_name(mask: u8, selected: u8) -> &'static str {
    match (mask, selected) {
        (7, 1) => "3way_left",
        (7, 2) => "3way_right",
        (7, _) => "3way_straight",
        (3, 0) => "left_straight",
        (3, _) => "left_turn",
        (5, 0) => "right_straight",
        (5, _) => "right_turn",
        (6, 1) => "2way_left",
        (6, _) => "2way_right",
        _ => "none",
    }
}

fn target_angle(brass: bool, selected: u8, exits: u8) -> f64 {
    if brass {
        match (selected, exits) {
            (1, _) | (0, 5) => -0.4,
            (2, _) | (0, 3) => 0.4,
            _ => 0.0,
        }
    } else {
        match selected {
            1 => FRAC_PI_2,
            2 => -FRAC_PI_2,
            _ => 0.0,
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5)
}

fn yaw_rotation(yaw: f64) -> [f32; 4] {
    let (sin, cos) = (yaw * 0.5).sin_cos();
    [0.0, sin as f32, 0.0, cos as f32]
}

fn brass_pose(pos: Pos, yaw: f64, angle: f64) -> Pose {
    // Released renderer: rotate about Y by pi/2, chase around NORTH,
    // and shift the pivot to 8.5/16 with its 2/16 downward offset.
    let yaw = yaw + FRAC_PI_2;
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sz, cz) = (-angle * 0.5).sin_cos();
    let rotation = [sy * sz, sy * cz, cy * sz, cy * cz].map(|n| n as f32);
    let mut position = center(pos);
    let dx = angle.sin() * 0.5 / 16.0;
    position[0] += dx * yaw.cos();
    position[1] += (1.0 + angle.cos()) * 0.5 / 16.0 - 2.0 / 16.0;
    position[2] -= dx * yaw.sin();
    Pose { position, rotation }
}

fn casing_offset(shape: &str, alternate: bool) -> [f64; 3] {
    match shape {
        // The native level casing fixture moves its whole rail model up to
        // the slab surface; keep its overlay on the same visible rail.
        "xo" | "zo" | "te" | "tw" | "tn" | "ts" | "cr_o" => {
            [0.0, if alternate { 3.0 / 16.0 } else { 0.5 }, 0.0]
        }
        // Released CRBlockPartials.TrackCasingSpec overlay shifts.
        "pd" | "nd" => [0.0, if alternate { 1.0 / 16.0 } else { 6.0 / 16.0 }, 0.0],
        "an" => [0.0, 3.0 / 16.0, 3.0 / 16.0],
        "as" => [0.0, 3.0 / 16.0, -3.0 / 16.0],
        "ae" => [-3.0 / 16.0, 3.0 / 16.0, 0.0],
        "aw" => [3.0 / 16.0, 3.0 / 16.0, 0.0],
        _ => [0.0; 3],
    }
}

fn overlay_pose(world: World<'_>, content: Content, view: &View) -> Option<(String, Pose)> {
    if !view.valid {
        return None;
    }
    let selector = content.describe_state(super::hardware::state_at(world, view.target)?)?;
    let (id, props) = selector.strip_suffix(']')?.split_once('[')?;
    let shape = super::hardware::property(props, "shape")?;
    let direction = if view.forward { 1.0 } else { -1.0 };
    let [x, y, z] = view.axis.map(|n| f64::from(n) * direction);
    let yaw = x.atan2(z);
    let pitch = -y.atan2(x.hypot(z));
    let (sy, cy) = (yaw * 0.5).sin_cos();
    let (sx, cx) = (pitch * 0.5).sin_cos();
    let mut position = center(view.target);
    if y != 0.0 {
        let (sin, cos) = pitch.sin_cos();
        let local_y = 7.0 / 16.0;
        let local_z = direction * 2.5 / 16.0;
        let horizontal = local_y * sin + local_z * cos;
        position[0] += horizontal * yaw.sin();
        position[1] += local_y * cos - local_z * sin;
        position[2] += horizontal * yaw.cos();
    }
    if id.ends_with("monorail") {
        position[1] += 14.0 / 16.0;
    } else if let Some(data) = world
        .entity(view.target)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(&bytes).ok())
        && matches!(data.get("RailwaysCasing"), Some(fastnbt::Value::String(_)))
    {
        let alternate = matches!(
            data.get("RailwaysAlternateCasing"),
            Some(fastnbt::Value::Byte(1))
        );
        for (axis, offset) in position.iter_mut().zip(casing_offset(shape, alternate)) {
            *axis += offset;
        }
    }
    if view.overlap {
        // CustomTrackOverlayRendering translates +1 along the rotated local X.
        position[0] += yaw.cos();
        position[2] -= yaw.sin();
    }
    let phantom = if id == "railways:track_phantom" {
        "phantom_"
    } else {
        ""
    };
    let model = format!(
        "railways:moddedmc/parts/switch/{phantom}{}",
        overlay_name(view.exits, view.selected)
    );
    Some((
        model,
        Pose {
            position,
            rotation: [cy * sx, sy * cx, -sy * sx, cy * cx].map(|n| n as f32),
        },
    ))
}

impl Switch {
    fn remove(&mut self, world: World<'_>, displays: Displays) {
        self.flag.remove(world, displays);
        self.handle.remove(world, displays);
        self.overlay.remove(world, displays);
    }

    fn show(
        &mut self,
        world: World<'_>,
        content: Content,
        displays: Displays,
        pos: Pos,
        style: (bool, f64),
        view: Option<&View>,
    ) {
        let (brass, yaw) = style;
        let (selected, exits) = view.map_or((0, 0), |view| (view.selected, view.exits));
        let target = target_angle(brass, selected, exits);
        let delta = (target - self.angle + PI).rem_euclid(TAU) - PI;
        self.angle = if delta.abs() < 0.001 {
            target
        } else {
            self.angle + delta * 0.3
        };
        if brass {
            self.flag.show(
                world,
                displays,
                BRASS_FLAG,
                brass_pose(pos, yaw, self.angle),
            );
            self.handle.remove(world, displays);
        } else {
            self.flag.show(
                world,
                displays,
                FLAG,
                Pose {
                    position: center(pos),
                    rotation: yaw_rotation(yaw + self.angle),
                },
            );
            self.handle.show(
                world,
                displays,
                HANDLE,
                Pose {
                    position: center(pos),
                    rotation: yaw_rotation(yaw - FRAC_PI_2),
                },
            );
        }
        if let Some((model, pose)) = view.and_then(|view| overlay_pose(world, content, view)) {
            self.overlay.show(world, displays, &model, pose);
        } else {
            self.overlay.remove(world, displays);
        }
    }
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let (Some(&views), Ok(content), Ok(displays)) =
        (VIEWS.get(), content::require(), stacks::require_displays())
    else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    if events.is_empty() && !worlds.contains_key(&world.id()) {
        return;
    }
    let loaded = worlds.entry(world.id()).or_default();
    for event in events {
        if !matches!(
            event.reason,
            content::LOADED
                | content::UNLOADED
                | content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        if event.reason != content::UNLOADED
            && content
                .describe_state(event.state)
                .as_deref()
                .and_then(switch_facing)
                .is_some()
        {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                loaded.switches.entry(event.position)
            {
                entry.insert(Switch::default());
                loaded.revision = None;
            }
        } else if let Some(mut switch) = loaded.switches.remove(&event.position) {
            switch.remove(world, displays);
        }
    }
    if loaded.switches.is_empty() {
        worlds.remove(&world.id());
        return;
    }
    let revision = views.revision();
    if loaded.revision != Some(revision)
        && let Some(snapshot) = views.snapshot(world)
    {
        loaded.views = snapshot
            .into_iter()
            .map(|view| (view.position, view))
            .collect();
        loaded.revision = Some(revision);
    }
    loaded.switches.retain(|&pos, switch| {
        let Some((brass, yaw)) = super::hardware::state_at(world, pos)
            .and_then(|state| content.describe_state(state))
            .as_deref()
            .and_then(switch_facing)
        else {
            switch.remove(world, displays);
            return false;
        };
        switch.show(
            world,
            content,
            displays,
            pos,
            (brass, yaw),
            loaded.views.get(&pos),
        );
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_overlay_masks_and_flag_targets() {
        assert_eq!(overlay_name(7, 1), "3way_left");
        assert_eq!(overlay_name(7, 2), "3way_right");
        assert_eq!(overlay_name(7, 0), "3way_straight");
        assert_eq!(overlay_name(3, 0), "left_straight");
        assert_eq!(overlay_name(3, 1), "left_turn");
        assert_eq!(overlay_name(5, 0), "right_straight");
        assert_eq!(overlay_name(5, 2), "right_turn");
        assert_eq!(overlay_name(6, 1), "2way_left");
        assert_eq!(overlay_name(6, 2), "2way_right");
        assert_eq!(overlay_name(1, 0), "none");
        assert_eq!(target_angle(false, 1, 3), FRAC_PI_2);
        assert_eq!(target_angle(true, 0, 3), 0.4);
        assert_eq!(target_angle(true, 0, 5), -0.4);
        assert_eq!(target_angle(true, 1, 7), -0.4);
        assert_eq!(target_angle(true, 2, 7), 0.4);
    }

    #[test]
    fn casing_overlay_offsets_follow_track_shape() {
        assert_eq!(casing_offset("xo", false), [0.0, 0.5, 0.0]);
        assert_eq!(casing_offset("zo", true), [0.0, 3.0 / 16.0, 0.0]);
        assert_eq!(casing_offset("pd", true), [0.0, 1.0 / 16.0, 0.0]);
        assert_eq!(casing_offset("an", false), [0.0, 3.0 / 16.0, 3.0 / 16.0]);
        assert_eq!(casing_offset("as", true), [0.0, 3.0 / 16.0, -3.0 / 16.0]);
        assert_eq!(casing_offset("ae", false), [-3.0 / 16.0, 3.0 / 16.0, 0.0]);
        assert_eq!(casing_offset("aw", true), [3.0 / 16.0, 3.0 / 16.0, 0.0]);
    }
}

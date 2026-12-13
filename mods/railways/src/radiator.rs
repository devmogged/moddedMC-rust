//! The radiator's rotor chases 32 RPM when stationary and reacts to body speed.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError,
    content::{self, Content, ContentEvent, World},
    services::create_contraption::{self, RotorPose},
    stacks::{self, Displays, ItemDisplay},
};

use super::hardware::{property, state_at};

pub(super) const ID: &str = "railways:smokestack_diesel";
const MODEL: &str = "railways:moddedmc/parts/radiator/fan";
const CASING: &str = "railways:moddedmc/parts/radiator/casing";
const IDLE_RPM: f32 = 32.0;

#[derive(Default)]
struct Fan {
    entity: Option<i32>,
    rpm: Option<f32>,
    angle: f32,
    ticks: u8,
    settled: bool,
}

static FANS: Mutex<Option<HashMap<usize, HashMap<Pos, Fan>>>> = Mutex::new(None);
static HAS_FANS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static STATES: OnceLock<HashMap<u32, RotorPose>> = OnceLock::new();

fn state_pose(content: Content, state: u32) -> Option<RotorPose> {
    let map = STATES.get_or_init(|| {
        let mut out = HashMap::new();
        for facing in ["up", "down", "north", "south", "west", "east"] {
            for enabled in ["true", "false"] {
                for powered in ["true", "false"] {
                    for wet in ["true", "false"] {
                        let selector = format!(
                            "{ID}[facing={facing},enabled={enabled},powered={powered},waterlogged={wet}]"
                        );
                        if let Some(id) = content.state(&selector)
                            && let Some(p) = pose(&selector, IDLE_RPM)
                        {
                            out.insert(id, p);
                        }
                    }
                }
            }
        }
        out
    });
    map.get(&state).copied()
}

pub(super) fn register() -> Result<(), RegistrationError> {
    let hooks = create_contraption::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    hooks
        .declare_cased_rotor(ID, MODEL, CASING, mounted_pose)
        .then_some(())
        .ok_or(RegistrationError::InvalidDefinition)
}

fn mounted_pose(state: u32, speed: f64) -> Option<RotorPose> {
    let selector = content::require().ok()?.describe_state(state)?;
    let rpm = 112.0 / (1.0 + 2.0_f64.powf(10.0 - 16.0 * speed)) + 48.0;
    pose(&selector, rpm as f32)
}

fn pose(selector: &str, rpm: f32) -> Option<RotorPose> {
    let (id, properties) = selector.strip_suffix(']')?.split_once('[')?;
    if id != ID {
        return None;
    }
    let quarter = std::f32::consts::FRAC_1_SQRT_2;
    let rotation = match property(properties, "facing")? {
        "up" => [0.0, 0.0, 0.0, 1.0],
        "down" => [1.0, 0.0, 0.0, 0.0],
        "north" => [-quarter, 0.0, 0.0, quarter],
        "south" => [quarter, 0.0, 0.0, quarter],
        "west" => [0.0, 0.0, quarter, quarter],
        "east" => [0.0, 0.0, -quarter, quarter],
        _ => return None,
    };
    let rpm = if property(properties, "enabled") == Some("true") {
        rpm
    } else {
        0.0
    };
    Some(RotorPose { rotation, rpm })
}

fn remove(fan: &mut Fan, world: World<'_>, displays: Displays) {
    if let Some(entity) = fan.entity.take() {
        displays.remove(world, entity);
    }
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_FANS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Ok(content), Ok(displays)) = (content::require(), stacks::require_displays()) else {
        return;
    };
    let mut worlds = FANS.lock().unwrap_or_else(PoisonError::into_inner);
    let all = worlds.get_or_insert_with(HashMap::new);
    let fans = all.entry(world.id()).or_default();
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
        if event.reason != content::UNLOADED && state_pose(content, event.state).is_some() {
            let fan = fans.entry(event.position).or_default();
            fan.settled = false;
        } else if let Some(mut fan) = fans.remove(&event.position) {
            remove(&mut fan, world, displays);
        }
    }
    if fans.is_empty() {
        HAS_FANS.store(
            all.values().any(|f| !f.is_empty()),
            std::sync::atomic::Ordering::Relaxed,
        );
        return;
    }
    fans.retain(|&position, fan| {
        let Some(target) = state_at(world, position).and_then(|state| state_pose(content, state))
        else {
            remove(fan, world, displays);
            return false;
        };
        fan.show(world, displays, position, target);
        true
    });
    HAS_FANS.store(
        all.values().any(|f| !f.is_empty()),
        std::sync::atomic::Ordering::Relaxed,
    );
}

impl Fan {
    fn show(&mut self, world: World<'_>, displays: Displays, position: Pos, target: RotorPose) {
        let rpm = self.rpm.get_or_insert(target.rpm);
        *rpm += (target.rpm - *rpm) * 0.05;
        if (*rpm - target.rpm).abs() < 0.01 {
            *rpm = target.rpm;
        }
        let stationary = *rpm == 0.0 && target.rpm == 0.0;
        if stationary && self.settled && self.entity.is_some() {
            return;
        }
        self.angle = (self.angle + *rpm * 0.3).rem_euclid(360.0);
        self.ticks = self.ticks.wrapping_add(1);
        if self.entity.is_some() && !stationary && !self.ticks.is_multiple_of(4) {
            return;
        }
        self.settled = stationary;
        let (sin, cos) = (self.angle.to_radians() * 0.5).sin_cos();
        let [x, y, z, w] = target.rotation;
        let pose = ItemDisplay {
            position: [position.x, position.y, position.z].map(|axis| f64::from(axis) + 0.5),
            rotation: [
                x * cos - z * sin,
                y * cos + w * sin,
                z * cos + x * sin,
                w * cos - y * sin,
            ],
            scale: 1.0,
            context: 0,
            interpolation: if stationary { 1 } else { 4 },
        };
        if self
            .entity
            .is_some_and(|entity| displays.update(world, entity, &pose))
        {
            return;
        }
        let stack = fastnbt::nbt!({ "id": "minecraft:paper", "count": 1i32, "components": {"minecraft:item_model": MODEL} });
        self.entity = fastnbt::to_bytes(&stack)
            .ok()
            .and_then(|stack| displays.spawn_item(world, &stack, &pose));
    }
}

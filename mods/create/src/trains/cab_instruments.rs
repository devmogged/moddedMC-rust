//! Cab inputs and instrument data for the live controlling seat, never a passenger seat.
use std::fmt::Write;

use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    player_actions::{self, ACTION_PRESSED},
};

use super::{build_limits, carriage::Train, fuel};

const UP: &str = "create:train_throttle_up";
const DOWN: &str = "create:train_throttle_down";
// TrainHUD.onScroll uses the widened Java float value, not a rounded percentage.
const STEP: f64 = (1.0_f32 / 18.0) as f64;

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let actions = player_actions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in [UP, DOWN] {
        actions.add(
            registry,
            id,
            id,
            "moddedmc:mount_control",
            ACTION_PRESSED,
            scroll,
        )?;
    }
    Ok(())
}

fn scroll(world: World<'_>, rider: Entity<'_>, id: &str, phase: u8) {
    if phase == ACTION_PRESSED
        && matches!(id, UP | DOWN)
        && rider.vehicle().is_some()
        && rider.flags() & moddedmc_api::abi::ENTITY_ALIVE != 0
        && matches!(super::driving::game_mode(rider), Some(0..=2))
    {
        crate::with_world(world, |kinetics| {
            kinetics.train_runtime.scroll_cab(rider, id == UP);
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Dials {
    speed: i32,
    throttle: f32,
    heading: f32,
}

pub(super) struct Instruments {
    uuid: String,
    last: Option<Dials>,
    pending: Option<f64>,
}

impl Instruments {
    pub(super) fn new(uuid: [u8; 16]) -> Self {
        let mut text = String::with_capacity(32);
        for byte in uuid {
            let _ = write!(text, "{byte:02x}");
        }
        Self {
            uuid: text,
            last: None,
            pending: None,
        }
    }

    pub(super) fn detent(&mut self, current: f64, up: bool) {
        let start = self.pending.unwrap_or(current);
        if start.is_finite() {
            self.pending = Some((start + if up { STEP } else { -STEP }).clamp(STEP, 1.0));
        }
    }

    pub(super) fn apply(&mut self, train: &mut Train) -> bool {
        self.pending.take().is_some_and(|next| {
            let changed = train.throttle != next;
            train.throttle = next;
            changed
        })
    }

    pub(super) fn show(
        &mut self,
        world: World<'_>,
        mount: i32,
        train: &Train,
        speed: f64,
        heading: f32,
    ) {
        let cap = fuel::speed_limit(train, false) * build_limits::manual_speed_modifier();
        let ratio = if cap > 0.0 { speed.abs() / cap } else { 0.0 };
        let dials = Dials {
            // The released gauge tracks eighteen segments, eased at render time.
            speed: ((ratio + f64::from(0.05_f32)).clamp(0.0, 1.0) * 18.0) as i32,
            throttle: train.throttle.clamp(0.0, 1.0) as f32,
            heading,
        };
        if self.last == Some(dials) {
            return;
        }
        if let Some(displays) = crate::DISPLAYS.get()
            && let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": "minecraft:stone", "count": 1i32,
                "components": {"minecraft:custom_data": {
                    "moddedmc:control_mount": mount,
                    "moddedmc:control_uuid": self.uuid.as_str(),
                    "moddedmc:mount_scroll_mode": "always",
                    "moddedmc:mount_scroll_up": UP,
                    "moddedmc:mount_scroll_down": DOWN,
                    "create:cab_speed": dials.speed,
                    "create:cab_throttle": dials.throttle,
                    "create:cab_heading": dials.heading
                }}
            }))
            && displays.set_item(world, mount, &stack)
        {
            self.last = Some(dials);
        }
    }
}

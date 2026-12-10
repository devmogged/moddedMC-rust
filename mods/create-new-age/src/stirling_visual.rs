//! Transient stock-client projection of the release's miniature flywheel.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    stacks::{self, Displays, ItemDisplay},
};
use std::sync::{LazyLock, OnceLock};

static DISPLAYS: OnceLock<Displays> = OnceLock::new();
const MODEL: &str = "create_new_age:moddedmc/parts/stirling/flywheel";
static STACK: LazyLock<Vec<u8>> = LazyLock::new(|| {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {
            "minecraft:item_model": MODEL,
            // The miniature wheel occupies the opaque machine carrier.
            // Its visible surfaces receive the surrounding world light.
            "minecraft:custom_data": {"moddedmc:display_light_exterior": 1i8}
        }
    }))
    .expect("fixed flywheel display stack")
});

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

#[derive(Default)]
pub(crate) struct Flywheel {
    id: Option<i32>,
    speed: f32,
    angle: f32,
}

impl Flywheel {
    pub(crate) fn clear(&mut self, world: World<'_>) {
        if let Some((id, displays)) = self.id.take().zip(DISPLAYS.get()) {
            displays.remove(world, id);
        }
        *self = Self::default();
    }

    fn advance(&mut self, rpm: f32) -> bool {
        // Released client chases actual kinetic speed exponentially at 1/64
        // and integrates visualSpeed * 3 / 10 degrees each tick.
        let target = if rpm.is_finite() { rpm } else { 0.0 };
        self.speed += (target - self.speed) / 64.0;
        if (self.speed - target).abs() < 0.001 {
            self.speed = target;
        }
        self.angle = (self.angle + self.speed * 0.3).rem_euclid(360.0);
        self.speed != 0.0
    }

    fn rotation(&self, axis: u8) -> [f32; 4] {
        let (s, c) = (self.angle.to_radians() * 0.5).sin_cos();
        let mut v = [0.0; 3];
        v[usize::from(axis)] = s;
        let [x, y, z] = v;
        let [a, b, d, w] = crate::machines::orientation(axis);
        // World-axis spin multiplied by the model's +Y-to-axis quaternion.
        [
            c * a + x * w + y * d - z * b,
            c * b - x * d + y * w + z * a,
            c * d + x * b - y * a + z * w,
            c * w - x * a - y * b - z * d,
        ]
    }

    pub(crate) fn tick(&mut self, world: World<'_>, pos: Pos, axis: u8, rpm: f32, time: u64) {
        let Some(displays) = DISPLAYS.get() else {
            return;
        };
        let moving = self.advance(rpm);
        let transform = ItemDisplay {
            position: [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            rotation: self.rotation(axis),
            scale: 0.2,
            context: 0,
            interpolation: 0,
        };
        // The current display ABI cannot interpolate rotation. Send moving
        // transforms each tick, and only revalidate a stationary wheel at 1 Hz.
        if self.id.is_none_or(|id| {
            (moving || time.is_multiple_of(20)) && !displays.update(world, id, &transform)
        }) {
            self.id = displays.spawn_item(world, &STACK, &transform);
        }
    }
}

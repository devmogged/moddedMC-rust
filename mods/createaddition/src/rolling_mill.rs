//! Rolling Mill processing constants and speed math.

pub const MISSING_RECIPE_RETRY: i32 = 100;
pub const OUTPUT_SLOTS: usize = crate::release_layouts::ROLLING_OUTPUT_SLOTS;

pub struct RollingMill;

impl RollingMill {
    /// Java `Mth.clamp((int)Math.abs(getSpeed()/16f),1,512)`.
    pub fn processing_speed(rpm: f32) -> i32 {
        ((rpm.abs() / 16.0) as i32).clamp(1, 512)
    }
}

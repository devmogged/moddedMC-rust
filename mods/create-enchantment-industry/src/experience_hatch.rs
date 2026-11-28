//! Fabric 2.5.4 ExperienceHatchBehaviour's transfer limits.
//! Amounts at this boundary are raw Fabric units, not millibuckets.

use crate::experience::ExperienceError;

const RAW_PER_MB: i64 = 81;
const POINTS_PER_SCROLL: i64 = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HatchLimit {
    pub scroll: u32,
    /// Millibuckets per experience point; zero for an unsupported fluid.
    pub unit: u32,
}

impl HatchLimit {
    pub const fn experience(scroll: u32) -> Self {
        Self { scroll, unit: 1 }
    }

    pub fn drain_raw(self) -> Result<i64, ExperienceError> {
        if self.unit == 0 {
            return Ok(0);
        }
        if self.scroll == 0 {
            return Ok(i64::MAX);
        }
        i64::from(self.scroll)
            .checked_mul(POINTS_PER_SCROLL)
            .and_then(|v| v.checked_mul(i64::from(self.unit)))
            .and_then(|v| v.checked_mul(RAW_PER_MB))
            .ok_or(ExperienceError::Overflow)
    }

    pub fn fill_raw(self, experience: u32) -> Result<i64, ExperienceError> {
        if experience == 0 || self.unit == 0 {
            return Ok(0);
        }
        // The released Fabric method omits the unit multiplier in unlimited mode.
        let mb = if self.scroll == 0 {
            i64::from(experience)
        } else {
            let xp = i64::from(experience).min(i64::from(self.scroll) * POINTS_PER_SCROLL);
            xp.checked_mul(i64::from(self.unit))
                .ok_or(ExperienceError::Overflow)?
        };
        mb.checked_mul(RAW_PER_MB).ok_or(ExperienceError::Overflow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_filter_is_experience_and_zero_scroll_is_unlimited() {
        assert_eq!(HatchLimit::experience(0).drain_raw(), Ok(i64::MAX));
        assert_eq!(HatchLimit::experience(0).fill_raw(73), Ok(73 * 81));
        assert_eq!(HatchLimit::experience(2).fill_raw(73), Ok(20 * 81));
        assert_eq!(HatchLimit::experience(2).fill_raw(7), Ok(7 * 81));
        assert_eq!(HatchLimit::experience(2).drain_raw(), Ok(20 * 81));
    }

    #[test]
    fn data_map_fluid_preserves_released_unlimited_fill_quirk() {
        let limit = HatchLimit { scroll: 2, unit: 3 };
        assert_eq!(limit.fill_raw(73), Ok(60 * 81));
        assert_eq!(limit.drain_raw(), Ok(60 * 81));
        let unlimited = HatchLimit { scroll: 0, unit: 3 };
        assert_eq!(unlimited.fill_raw(73), Ok(73 * 81));
        assert_eq!(unlimited.drain_raw(), Ok(i64::MAX));
    }

    #[test]
    fn unsupported_fluid_and_zero_xp_never_request_a_transfer() {
        let unknown = HatchLimit { scroll: 0, unit: 0 };
        assert_eq!(unknown.fill_raw(73), Ok(0));
        assert_eq!(unknown.drain_raw(), Ok(0));
        assert_eq!(HatchLimit::experience(2).fill_raw(0), Ok(0));
    }
}

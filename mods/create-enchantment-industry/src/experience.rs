//! Exact 2.5.4 Fabric ExperienceHelper arithmetic.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExperienceError {
    Overflow,
}

/// `ExperienceHelper.getExperienceForNextLevel`: 2L+7, 5L-38 or 9L-158.
pub fn get_experience_for_next_level(level: i32) -> i32 {
    if level >= 30 {
        level.wrapping_mul(9).wrapping_sub(158)
    } else if level >= 15 {
        level.wrapping_mul(5).wrapping_sub(38)
    } else {
        level.wrapping_mul(2).wrapping_add(7)
    }
}

/// `ExperienceHelper.getExperienceForTotalLevel` in the released Fabric 2.5.4 binary.
pub fn get_experience_for_total_level(level: i32) -> i32 {
    if level == 0 {
        0
    } else if level >= 31 {
        level
            .wrapping_mul(9)
            .wrapping_mul(level)
            .wrapping_sub(level.wrapping_mul(325))
            / 2
            + 2220
    } else if level >= 16 {
        level
            .wrapping_mul(5)
            .wrapping_mul(level)
            .wrapping_sub(level.wrapping_mul(81))
            / 2
            + 360
    } else {
        level
            .wrapping_mul(level)
            .wrapping_add(level.wrapping_mul(6))
    }
}

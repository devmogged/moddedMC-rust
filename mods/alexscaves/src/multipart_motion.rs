//! Native connected-body geometry used by the released Gossamer and Hullbreaker.

use moddedmc_api::abi::MultipartRegion;

pub(crate) struct Trail<T> {
    history: [T; 128],
    cursor: usize,
}

impl<T: Copy> Trail<T> {
    pub(crate) fn new(initial: T) -> Self {
        Self {
            history: [initial; 128],
            cursor: 127,
        }
    }

    pub(crate) fn push(&mut self, value: T) {
        self.cursor = (self.cursor + 1) & 127;
        self.history[self.cursor] = value;
    }

    pub(crate) fn delayed(&self, ticks: usize) -> T {
        self.history[self.cursor.wrapping_sub(ticks) & 127]
    }
}

pub(crate) fn region([x, y, z]: [f64; 3], width: f64, height: f64) -> MultipartRegion {
    let radius = width / 2.0;
    let half_height = height / 2.0;
    MultipartRegion {
        min: [x - radius, y - half_height, z - radius],
        max: [x + radius, y + half_height, z + radius],
        damage_multiplier: 1.0,
    }
}

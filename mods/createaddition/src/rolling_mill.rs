//! Pure Rolling Mill processing state from Create Crafts & Additions
//! `neoforge-1.21.1-1.7.2`: RollingMillBlockEntity.java.
//! Kinetic RPM, recipe lookups and belt/item IO require host integration.

use serde::{Deserialize, Serialize};

pub const ROLLING_DURATION: i32 = 120;
pub const MISSING_RECIPE_RETRY: i32 = 100;
pub const OUTPUT_SLOTS: usize = 9;
pub const OUTPUT_SLOT_LIMIT: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollingRecipe {
    pub input_tag: &'static str,
    pub output: &'static str,
    pub output_count: u32,
}

pub const COPPER_ROD: RollingRecipe = RollingRecipe {
    input_tag: "c:ingots/copper",
    output: "createaddition:copper_rod",
    output_count: 2,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutputSlot {
    pub item: Option<&'static str>,
    pub count: u32,
}

impl OutputSlot {
    pub fn is_full(self) -> bool {
        self.count == OUTPUT_SLOT_LIMIT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollingMill {
    pub timer: i32,
    pub input_count: u32,
    pub output: [OutputSlot; OUTPUT_SLOTS],
    /// `lastRecipe` is a Java in-memory cache. The original only saves
    /// `Timer` and both inventory NBT compounds, never the cached recipe.
    pub cached_recipe: Option<usize>,
}

impl Default for RollingMill {
    fn default() -> Self {
        Self {
            timer: 0,
            input_count: 0,
            output: [OutputSlot::default(); OUTPUT_SLOTS],
            cached_recipe: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickResult {
    pub timer_started: bool,
    pub no_recipe: bool,
    pub processed: bool,
    pub inserted: u32,
    /// `ItemHandlerHelper.insertItemStacked` returns remainder which the
    /// source code ignores. Keep this visible for future oracle testing.
    pub remainder: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollingTimerSave {
    #[serde(rename = "Timer", default)]
    pub timer: i32,
}

impl RollingMill {
    /// Java `Mth.clamp((int)Math.abs(getSpeed()/16f),1,512)`.
    pub fn processing_speed(rpm: f32) -> i32 {
        ((rpm.abs() / 16.0) as i32).clamp(1, 512)
    }

    pub fn save(self) -> RollingTimerSave {
        RollingTimerSave { timer: self.timer }
    }

    pub fn restore_timer(&mut self, saved: RollingTimerSave) {
        self.timer = saved.timer;
        self.cached_recipe = None;
    }

    /// Model the original nine-slot `ItemHandlerHelper.insertItemStacked`.
    /// Matching existing stacks are filled first, then free slots.
    fn insert_output(&mut self, item: &'static str, mut remaining: u32) -> u32 {
        let original = remaining;
        for slot in &mut self.output {
            if slot.item == Some(item) && slot.count < OUTPUT_SLOT_LIMIT {
                let accepted = (OUTPUT_SLOT_LIMIT - slot.count).min(remaining);
                slot.count += accepted;
                remaining -= accepted;
            }
        }
        for slot in &mut self.output {
            if slot.item.is_none() && remaining > 0 {
                let accepted = remaining.min(OUTPUT_SLOT_LIMIT);
                slot.item = Some(item);
                slot.count = accepted;
                remaining -= accepted;
            }
        }
        original - remaining
    }

    /// One server tick. `matched_recipe` is the recipe chosen by the host's
    /// current `createaddition:rolling` recipe manager for the current input.
    /// A None value faithfully represents a mismatch; the cache is only valid
    /// when it still matches the input. No source recipe is guessed.
    pub fn tick(
        &mut self,
        rpm: f32,
        matched_recipe: Option<usize>,
        recipes: &[RollingRecipe],
        processing_duration: i32,
    ) -> TickResult {
        let mut result = TickResult::default();
        if rpm == 0.0 || self.output.iter().any(|slot| slot.is_full()) {
            return result;
        }

        if self.timer > 0 {
            self.timer -= Self::processing_speed(rpm);
            if self.timer <= 0
                && self.input_count > 0
                && let Some(recipe) = matched_recipe.and_then(|index| recipes.get(index))
            {
                // process() checks the recipe again at completion.
                self.input_count -= 1;
                let accepted = self.insert_output(recipe.output, recipe.output_count);
                result.processed = true;
                result.inserted = accepted;
                result.remainder = recipe.output_count - accepted;
                self.cached_recipe = matched_recipe;
            }
            return result;
        }

        if self.input_count == 0 {
            return result;
        }

        if matched_recipe
            .and_then(|index| recipes.get(index))
            .is_some()
        {
            self.cached_recipe = matched_recipe;
            self.timer = processing_duration;
        } else {
            self.cached_recipe = None;
            self.timer = MISSING_RECIPE_RETRY;
            result.no_recipe = true;
        }
        result.timer_started = true;
        result
    }
}

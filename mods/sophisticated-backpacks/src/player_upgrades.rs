//! Source-backed read-only planning for the player upgrades. Mutation must be
//! performed by the durable transfer coordinator, never by these selectors.
use moddedmc_api::stacks::{FoodInfo, PotionEffect, ToolInfo};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HungerLevel {
    Any,
    #[default]
    Half,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Feeding {
    pub level: HungerLevel,
    pub immediate_when_hurt: bool,
}

impl Default for Feeding {
    fn default() -> Self {
        Self {
            level: HungerLevel::Half,
            immediate_when_hurt: true,
        }
    }
}

impl Feeding {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The release tests missing food points, not saturation or the always-edible flag.
    /// Ominous bottle is excluded from the ordinary threshold but the hurt override
    /// is evaluated separately, exactly as FeedingUpgradeWrapper does.
    pub fn admits(
        self,
        id: &str,
        food: FoodInfo,
        hunger: u8,
        health: f32,
        max_health: f32,
    ) -> bool {
        let missing = i32::from(20u8.saturating_sub(hunger));
        if missing == 0 || food.nutrition < 1 || !health.is_finite() || !max_health.is_finite() {
            return false;
        }
        let threshold = match self.level {
            HungerLevel::Any => 0,
            HungerLevel::Half => food.nutrition / 2,
            HungerLevel::Full => food.nutrition,
        };
        (id != "minecraft:ominous_bottle" && missing >= threshold)
            || (self.immediate_when_hurt && health < max_health - 0.1)
    }
}

pub const fn feeding_cooldown(consumed: bool, food_after: u8) -> u64 {
    if consumed && food_after < 20 { 10 } else { 100 }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Condition {
    #[default]
    Never,
    Always,
    UnderWater,
    OnFire,
    Falling,
    Mining,
    Sprinting,
    Hurt,
    NegativeEffect,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LivingState {
    pub health: f32,
    pub max_health: f32,
    pub underwater: bool,
    pub on_fire: bool,
    pub fall_distance: f32,
    pub mining: bool,
    pub sprinting: bool,
    pub negative_effect: bool,
}

impl Condition {
    pub fn for_effect(id: &str) -> Self {
        match id {
            "minecraft:water_breathing" => Self::UnderWater,
            "minecraft:instant_health" | "minecraft:regeneration" => Self::Hurt,
            "minecraft:fire_resistance" => Self::OnFire,
            "minecraft:speed" => Self::Sprinting,
            "minecraft:haste" => Self::Mining,
            "minecraft:slow_falling" => Self::Falling,
            _ => Self::Always,
        }
    }

    pub const fn default_value(self) -> f32 {
        if matches!(self, Self::Hurt) {
            0.75
        } else {
            -1.0
        }
    }

    pub fn matches(self, state: LivingState, value: f32) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::UnderWater => state.underwater,
            Self::OnFire => state.on_fire,
            Self::Falling => state.fall_distance > 2.0,
            Self::Mining => state.mining,
            Self::Sprinting => state.sprinting,
            Self::Hurt => {
                state.health > 0.0
                    && state.health < state.max_health
                    && state.health / state.max_health < value
            }
            Self::NegativeEffect => state.negative_effect,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PotionMatch {
    pub all: bool,
    pub duration: bool,
    pub amplifier: bool,
}

impl Default for PotionMatch {
    fn default() -> Self {
        Self {
            all: true,
            duration: true,
            amplifier: true,
        }
    }
}

impl PotionMatch {
    /// Exact mode uses native same-item/same-components (count ignored).
    /// The release's non-all mode checks the first filter effect only.
    pub fn matches(
        self,
        candidate: &[PotionEffect],
        filter: &[PotionEffect],
        same_components: bool,
    ) -> bool {
        if self.all && self.duration && self.amplifier {
            return same_components;
        }
        if candidate.is_empty() || filter.is_empty() {
            return false;
        }
        let contains = |wanted: &PotionEffect| {
            candidate.iter().any(|effect| {
                effect.id == wanted.id
                    && (!self.duration || effect.duration == wanted.duration)
                    && (!self.amplifier || effect.amplifier == wanted.amplifier)
            })
        };
        if self.all {
            filter.iter().all(contains)
        } else {
            contains(&filter[0])
        }
    }

    /// All mode refreshes if any effect is missing; non-all mode requires
    /// every offered effect to be absent (or weaker when amplifier matching).
    pub fn should_apply(self, offered: &[PotionEffect], active: &[PotionEffect]) -> bool {
        let present = |wanted: &PotionEffect| {
            active.iter().any(|effect| {
                effect.id == wanted.id && (!self.amplifier || effect.amplifier >= wanted.amplifier)
            })
        };
        !offered.is_empty()
            && if self.all {
                !offered.iter().all(present)
            } else {
                !offered.iter().any(present)
            }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ToolCandidate {
    pub slot: usize,
    pub tool: ToolInfo,
    /// Native computed destroy progress for the fake player's context.
    pub progress: f32,
    pub filter_matches: bool,
}

pub fn best_tool(
    main_speed: f32,
    candidates: impl IntoIterator<Item = ToolCandidate>,
) -> Option<usize> {
    let mut speed = main_speed;
    let mut slot = None;
    for candidate in candidates {
        if !candidate.filter_matches
            || (candidate.tool.requires_correct_tool && !candidate.tool.correct_for_drops)
        {
            continue;
        }
        if candidate.progress >= 1.0 {
            return Some(candidate.slot);
        }
        if candidate.tool.speed > 1.5 && candidate.tool.speed > speed {
            speed = candidate.tool.speed;
            slot = Some(candidate.slot);
        }
    }
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    fn food(nutrition: i32) -> FoodInfo {
        FoodInfo {
            nutrition,
            saturation: 0.0,
            always_edible: false,
        }
    }

    fn effect(id: &str, duration: i32, amplifier: u8) -> PotionEffect {
        PotionEffect {
            id: id.into(),
            duration,
            amplifier,
        }
    }

    #[test]
    fn released_feeding_thresholds_and_cooldown() {
        let default = Feeding::default();
        assert!(!default.admits("minecraft:bread", food(5), 19, 20., 20.));
        assert!(default.admits("minecraft:bread", food(5), 18, 20., 20.));
        assert!(default.admits("minecraft:bread", food(5), 19, 18., 20.));
        assert!(!default.admits("minecraft:bread", food(5), 20, 18., 20.));
        assert!(!default.admits("minecraft:ominous_bottle", food(5), 1, 20., 20.));
        assert!(!default.admits("minecraft:bread", food(0), 1, 18., 20.));
        let full = Feeding {
            level: HungerLevel::Full,
            immediate_when_hurt: false,
        };
        assert!(!full.admits("minecraft:bread", food(5), 16, 10., 20.));
        assert!(full.admits("minecraft:bread", food(5), 15, 20., 20.));
        assert_eq!(feeding_cooldown(true, 19), 10);
        assert_eq!(feeding_cooldown(false, 19), 100);
        assert_eq!(feeding_cooldown(true, 20), 100);
    }

    #[test]
    fn alchemy_conditions_are_strict_and_default_by_first_effect() {
        assert_eq!(
            Condition::for_effect("minecraft:regeneration"),
            Condition::Hurt
        );
        let mut state = LivingState {
            health: 15.,
            max_health: 20.,
            fall_distance: 2.,
            ..Default::default()
        };
        assert!(!Condition::Hurt.matches(state, Condition::Hurt.default_value()));
        state.health = 14.9;
        assert!(Condition::Hurt.matches(state, 0.75));
        assert!(!Condition::Falling.matches(state, -1.));
        state.fall_distance = 2.01;
        assert!(Condition::Falling.matches(state, -1.));
    }

    #[test]
    fn potion_matching_observes_order_amplifier_and_duration() {
        let filter = [effect("speed", 100, 1), effect("haste", 50, 0)];
        let speed = [effect("speed", 120, 1)];
        let haste = [effect("haste", 50, 0)];
        let partial = PotionMatch {
            all: false,
            duration: false,
            amplifier: true,
        };
        assert!(partial.matches(&speed, &filter, false));
        assert!(!partial.matches(&haste, &filter, false));
        assert!(!PotionMatch::default().matches(&speed, &filter, false));
        assert!(PotionMatch::default().should_apply(&filter, &speed));
        assert!(!partial.should_apply(&filter, &speed));
        assert!(partial.should_apply(&filter, &[effect("speed", 120, 0)]));
        assert!(!partial.should_apply(&filter, &[effect("speed", 1, 2)]));
        assert!(!partial.should_apply(&[], &[]));
    }

    #[test]
    fn tool_selection_is_strict_and_instant_break_wins() {
        let candidate = |slot, speed, correct_for_drops, progress, filter_matches| ToolCandidate {
            slot,
            tool: ToolInfo {
                speed,
                correct_for_drops,
                requires_correct_tool: true,
            },
            progress,
            filter_matches,
        };
        let items = [
            candidate(0, 20., false, 0., true),
            candidate(1, 8., true, 0., true),
            candidate(2, 8., true, 0., true),
            candidate(3, 30., true, 0., false),
        ];
        assert_eq!(best_tool(4., items), Some(1));
        assert_eq!(best_tool(8., items), None);
        assert_eq!(
            best_tool(
                4.,
                items.into_iter().chain([candidate(4, 2., true, 1., true)])
            ),
            Some(4)
        );
    }
}

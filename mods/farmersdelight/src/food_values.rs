//! Source-verified 1.21.1 Farmer's Delight FoodValues reference data.
//! Not a 26.3 food registration layer: native default components are needed.

use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Clone, Debug, Deserialize)]
pub struct Effect {
    pub id: String,
    pub duration_ticks: u32,
    pub amplifier: u32,
    pub chance: f32,
    pub chance_literal: String,
    pub lambda: String,
    pub ambient: Option<bool>,
    pub show_particles: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FoodProfile {
    pub name: String,
    pub source: String,
    pub nutrition: Option<i32>,
    pub saturation: Option<f32>,
    pub saturation_modifier: Option<f32>,
    pub saturation_literal: Option<String>,
    pub fast: Option<bool>,
    pub consume_seconds: Option<f32>,
    pub always_edible: Option<bool>,
    pub using_converts_to: Option<String>,
    #[serde(default)]
    pub effects: Vec<Effect>,
    pub constructor_java: Option<String>,
    pub item_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FoodManifest {
    pub upstream_commit: String,
    pub upstream_game_version: String,
    pub upstream_mod_version: String,
    pub reference_only: bool,
    pub profiles: Vec<FoodProfile>,
    pub vanilla_soup_overrides: Vec<FoodProfile>,
}

static MANIFEST: OnceLock<FoodManifest> = OnceLock::new();

/// The exact 1.21.1 source profiles, parsed once, never on an item-use hot path.
pub fn reference() -> &'static FoodManifest {
    MANIFEST.get_or_init(|| {
        serde_json::from_str(include_str!("../food_values.json"))
            .expect("source food_values.json must be well-formed")
    })
}

pub fn profile(name: &str) -> Option<&'static FoodProfile> {
    reference().profiles.iter().find(|value| value.name == name)
}

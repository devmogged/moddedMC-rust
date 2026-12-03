//! Saved dragon appearance, spawn-egg variants and Creative appearance tools.

use moddedmc_api::{
    entities::Entity,
    interaction::{UseMob, UseResult},
};
use serde::{Deserialize, Serialize};

use crate::{MOBS, ai::random, visuals};

pub const GENDER_WAND: &str = "saintsdragons:creative_dragon_gender_wand";
pub const VARIANT_BRUSH: &str = "saintsdragons:creative_dragon_variant_brush";
const DATA: &str = "saintsdragons:appearance";

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Appearance {
    female: bool,
    variant: u8,
}

fn variants(species: &str) -> Option<&'static [&'static str]> {
    Some(match species {
        "cindervane" => &["default", "albino", "piebald"],
        "ignivorus" => &["default", "crimson"],
        "raevyx" => &["default", "night_gold"],
        "varasuchus" => &["default", "void_kissed"],
        "volitans" => &["default", "bloodshot"],
        "atroxiia" | "nulljaw" | "stegonaut" => &["default"],
        _ => return None,
    })
}

fn spawn_variant(
    species: &str,
    in_end: bool,
    spawn_egg: bool,
    roll: impl FnOnce(u64) -> u64,
) -> u8 {
    if species == "varasuchus" && in_end && spawn_egg {
        return 1;
    }
    let id = crate::dragon_variants::choose(
        &crate::dragon_variants::DEFAULTS,
        species,
        0,
        |_| false,
        roll,
    );
    id.strip_prefix("saintsdragons:")
        .and_then(|name| {
            variants(species)?
                .iter()
                .position(|candidate| *candidate == name)
        })
        .unwrap_or_default() as u8
}

pub fn spawned_from_egg(mob: Entity<'_>, species: &str, in_end: bool) {
    initialize(mob, species, in_end, true);
}

fn initialize(mob: Entity<'_>, species: &str, in_end: bool, spawn_egg: bool) {
    if variants(species).is_none() {
        return;
    }
    let appearance = Appearance {
        female: random(2) == 1,
        variant: spawn_variant(species, in_end, spawn_egg, random),
    };
    if appearance.save(mob) {
        visuals::invalidate_appearance(mob.id());
    }
}

/// `DragonEntity.finalizeSpawn` for an adult that joined without an appearance: a natural or
/// chunk generation spawn.
pub fn ensure(mob: Entity<'_>, species: &str, in_end: bool) {
    if mob.data(DATA).is_none() {
        initialize(mob, species, in_end, false);
    }
}

#[derive(Deserialize)]
struct TemplateAppearance<'a> {
    id: &'a str,
    #[serde(rename = "IsFemale", default)]
    female: bool,
    #[serde(rename = "TextureVariantId", default)]
    variant: Option<&'a str>,
    #[serde(rename = "Pos")]
    position: [f64; 3],
}

pub fn spawned_from_template(mob: Entity<'_>, nbt: &[u8]) {
    let Ok(data) = fastnbt::from_bytes::<TemplateAppearance<'_>>(nbt) else {
        return;
    };
    crate::roost::set_home(mob, data.position);
    let Some(variants) = data.id.strip_prefix("saintsdragons:").and_then(variants) else {
        return;
    };
    let variant = data
        .variant
        .and_then(|id| id.strip_prefix("saintsdragons:"))
        .and_then(|name| variants.iter().position(|candidate| *candidate == name))
        .unwrap_or_default() as u8;
    Appearance {
        female: data.female,
        variant,
    }
    .save(mob);
}

impl Appearance {
    pub fn gender(mob: Entity<'_>) -> Option<bool> {
        let appearance: Self = fastnbt::from_bytes(&mob.data(DATA)?).ok()?;
        Some(appearance.female)
    }

    pub fn load(mob: Entity<'_>) -> Self {
        mob.data(DATA)
            .and_then(|nbt| fastnbt::from_bytes(&nbt).ok())
            .unwrap_or_default()
    }

    fn save(self, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|nbt| mob.set_data(DATA, &nbt))
    }

    pub fn is_female(mob: Entity<'_>) -> bool {
        Self::load(mob).female
    }

    pub fn set_female(female: bool, mob: Entity<'_>) {
        let appearance = Self {
            female,
            ..Self::default()
        };
        appearance.save(mob);
    }

    pub(crate) fn force_female(mob: Entity<'_>) {
        let mut appearance = Self::load(mob);
        appearance.female = true;
        if appearance.save(mob) {
            visuals::invalidate_appearance(mob.id());
        }
    }

    pub fn mature_with_variant(mob: Entity<'_>, variant: u8) -> bool {
        let mut appearance = Self::load(mob);
        appearance.variant = variant;
        let saved = appearance.save(mob);
        if saved {
            visuals::invalidate_appearance(mob.id());
        }
        saved
    }

    pub fn texture(self, species: &str) -> Option<String> {
        // DragonGeoModel selects juvenile textures by gender alone.
        if let Some(adult) = species.strip_prefix("baby_") {
            variants(adult)?;
            return self.female.then(|| "default_female".to_owned());
        }
        let variant = variants(species)?.get(usize::from(self.variant)).copied()?;
        match (variant, self.female) {
            ("default", false) => None,
            (name, false) => Some(name.to_owned()),
            (name, true) => Some(format!("{name}_female")),
        }
    }
}

pub fn use_tool(click: &UseMob<'_>, item: &str) -> UseResult {
    let (Some(mobs), Some(player), Some(mob)) = (MOBS.get(), click.player, click.mob) else {
        return UseResult::Pass;
    };
    let Some(kind) = mobs.kind(mob) else {
        return UseResult::Pass;
    };
    let Some(variants) = kind.strip_prefix("saintsdragons:").and_then(variants) else {
        return UseResult::Pass;
    };
    if !click.creative {
        mobs.message(player, "This tool requires Creative mode.", true);
        return UseResult::Fail;
    }

    let mut appearance = Appearance::load(mob);
    let message = if item == GENDER_WAND {
        appearance.female = !appearance.female;
        if appearance.female {
            "Dragon gender set to female."
        } else {
            "Dragon gender set to male."
        }
        .to_owned()
    } else {
        let next = variants
            .get(usize::from(appearance.variant))
            .map_or(0, |_| {
                (usize::from(appearance.variant) + 1) % variants.len()
            });
        appearance.variant = next as u8;
        format!(
            "Dragon variant set to {}.",
            variants[next].replace('_', " ")
        )
    };
    if !appearance.save(mob) {
        return UseResult::Fail;
    }
    visuals::invalidate_appearance(mob.id());
    mobs.message(player, &message, true);
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::{Appearance, spawn_variant};

    #[test]
    fn bundled_variant_definitions_parse() {
        let sources = [
            (
                "atroxiia",
                include_str!("../resources/data/saintsdragons/dragon_variants/atroxiia.json"),
            ),
            (
                "cindervane",
                include_str!("../resources/data/saintsdragons/dragon_variants/cindervane.json"),
            ),
            (
                "ignivorus",
                include_str!("../resources/data/saintsdragons/dragon_variants/ignivorus.json"),
            ),
            (
                "nulljaw",
                include_str!("../resources/data/saintsdragons/dragon_variants/nulljaw.json"),
            ),
            (
                "raevyx",
                include_str!("../resources/data/saintsdragons/dragon_variants/raevyx.json"),
            ),
            (
                "stegonaut",
                include_str!("../resources/data/saintsdragons/dragon_variants/stegonaut.json"),
            ),
            (
                "varasuchus",
                include_str!("../resources/data/saintsdragons/dragon_variants/varasuchus.json"),
            ),
            (
                "volitans",
                include_str!("../resources/data/saintsdragons/dragon_variants/volitans.json"),
            ),
        ];
        for (species, source) in sources {
            let root: serde_json::Value = serde_json::from_str(source).unwrap();
            let entries = root["variants"].as_array().unwrap();
            let names = super::variants(species).unwrap();
            assert_eq!(entries.len(), names.len());
            for (entry, name) in entries.iter().zip(names) {
                assert_eq!(entry["name"].as_str(), Some(*name));
                assert_eq!(
                    entry["id"].as_str(),
                    Some(format!("saintsdragons:{name}").as_str())
                );
                assert!(entry["weight"].as_u64().is_some());
            }
        }
    }

    #[test]
    fn juveniles_keep_their_gender_texture_regardless_of_adult_variant() {
        let female = Appearance {
            female: true,
            variant: 2,
        };
        assert_eq!(
            female.texture("baby_cindervane").as_deref(),
            Some("default_female")
        );
        assert_eq!(
            female.texture("cindervane").as_deref(),
            Some("piebald_female")
        );
        assert_eq!(Appearance::default().texture("baby_cindervane"), None);
        assert_eq!(female.texture("baby_mossback"), None);
    }

    #[test]
    fn spawn_egg_variants_follow_the_released_weights() {
        for (species, rare_threshold) in [
            ("cindervane", 85),
            ("volitans", 85),
            ("raevyx", 90),
            ("ignivorus", 95),
        ] {
            assert_eq!(
                spawn_variant(species, false, true, |_| rare_threshold - 1),
                0
            );
            assert_eq!(spawn_variant(species, false, true, |_| rare_threshold), 1);
            assert_eq!(spawn_variant(species, false, true, |_| 99), 1);
        }
        assert_eq!(spawn_variant("varasuchus", false, true, |_| 99), 0);
        assert_eq!(spawn_variant("varasuchus", true, true, |_| 0), 1);
        assert_eq!(spawn_variant("stegonaut", true, true, |_| 99), 0);
    }

    #[test]
    fn natural_varasuchus_in_end_is_not_void_kissed() {
        assert_eq!(spawn_variant("varasuchus", true, false, |_| 99), 0);
        assert_eq!(spawn_variant("varasuchus", true, true, |_| 99), 1);
    }
}

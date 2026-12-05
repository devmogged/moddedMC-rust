//! Saved dragon appearance, spawn-egg variants and Creative appearance tools.

use moddedmc_api::{
    content::World,
    entities::Entity,
    interaction::{UseMob, UseResult},
};
use serde::{Deserialize, Serialize};

use crate::{MOBS, ai::random, visuals};

pub const GENDER_WAND: &str = "saintsdragons:creative_dragon_gender_wand";
pub const VARIANT_BRUSH: &str = "saintsdragons:creative_dragon_variant_brush";
const DATA: &str = "saintsdragons:appearance";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Appearance {
    female: bool,
    variant: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_variant: Option<String>,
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
    choose: impl FnOnce() -> String,
) -> String {
    if species == "varasuchus" && in_end && spawn_egg {
        return "saintsdragons:void_kissed".to_owned();
    }
    choose()
}

pub fn spawned_from_egg(world: World<'_>, mob: Entity<'_>, species: &str) {
    initialize(world, mob, species, true);
}

fn initialize(world: World<'_>, mob: Entity<'_>, species: &str, spawn_egg: bool) {
    if variants(species).is_none() {
        return;
    }
    let mut appearance = Appearance {
        female: random(2) == 1,
        ..Appearance::default()
    };
    let id = spawn_variant(
        species,
        world.dimension_id() == Some("minecraft:the_end"),
        spawn_egg,
        || {
            let Some(view) = mob.view() else {
                return "saintsdragons:default".to_owned();
            };
            crate::dragon_variants::spawn(species, world, crate::flight::cell(view.position))
        },
    );
    appearance.set_variant_id(species, &id);
    if appearance.save(mob) {
        visuals::invalidate_appearance(mob.id());
    }
}

/// `DragonEntity.finalizeSpawn` for an adult that joined without an appearance: a natural or
/// chunk generation spawn.
pub fn ensure(world: World<'_>, mob: Entity<'_>, species: &str) {
    if mob.data(DATA).is_none() {
        initialize(world, mob, species, false);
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
    let Some(species) = data
        .id
        .strip_prefix("saintsdragons:")
        .filter(|name| variants(name).is_some())
    else {
        return;
    };
    let mut appearance = Appearance {
        female: data.female,
        ..Appearance::default()
    };
    if let Some(id) = data.variant {
        appearance.set_variant_id(species, id);
    }
    appearance.save(mob);
}

impl Appearance {
    fn set_variant_id(&mut self, species: &str, id: &str) {
        let legacy = id.strip_prefix("saintsdragons:").and_then(|name| {
            variants(species)?
                .iter()
                .position(|candidate| *candidate == name)
        });
        self.variant = legacy.unwrap_or_default() as u8;
        self.custom_variant = legacy.is_none().then(|| id.to_owned());
    }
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

    /// Juvenile models hide the adult variant, but the Codex and creative tools
    /// use the saved variant throughout growth (DragonEntity's pending variant).
    pub(crate) fn initialize_baby(
        world: World<'_>,
        mob: Entity<'_>,
        species: &str,
        female: bool,
        variant_override: Option<&str>,
    ) -> bool {
        let id = variant_override.map_or_else(
            || {
                mob.view().map_or_else(
                    || "saintsdragons:default".to_owned(),
                    |view| {
                        crate::dragon_variants::spawn(
                            species,
                            world,
                            crate::flight::cell(view.position),
                        )
                    },
                )
            },
            str::to_owned,
        );
        Self::baby_appearance(species, female, &id).save(mob)
    }

    fn baby_appearance(species: &str, female: bool, id: &str) -> Self {
        let mut appearance = Self {
            female,
            ..Self::default()
        };
        appearance.set_variant_id(species, id);
        appearance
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
        appearance.custom_variant = None;
        let saved = appearance.save(mob);
        if saved {
            visuals::invalidate_appearance(mob.id());
        }
        saved
    }

    pub fn texture(&self, species: &str) -> Option<String> {
        // DragonGeoModel selects juvenile textures by gender alone.
        if let Some(adult) = species.strip_prefix("baby_") {
            variants(adult)?;
            return self.female.then(|| "default_female".to_owned());
        }
        let variant = if let Some(id) = self.custom_variant.as_deref() {
            id.strip_prefix("saintsdragons:").unwrap_or(id)
        } else {
            variants(species)?.get(usize::from(self.variant)).copied()?
        };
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
    let Some(species) = kind
        .strip_prefix("saintsdragons:")
        .filter(|name| variants(name).is_some())
    else {
        return UseResult::Pass;
    };
    if !click.creative {
        mobs.message(player, "This tool requires Creative mode.", true);
        return UseResult::Fail;
    }
    if mobs.health(mob).is_none_or(|(health, _)| health <= 0.0) {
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
        let current = appearance.custom_variant.clone().unwrap_or_else(|| {
            let legacy = variants(species)
                .and_then(|entries| entries.get(usize::from(appearance.variant)))
                .copied()
                .unwrap_or("default");
            format!("saintsdragons:{legacy}")
        });
        let Some(next) = crate::dragon_variants::next_variant(species, &current) else {
            return UseResult::Fail;
        };
        appearance.set_variant_id(species, &next);
        format!(
            "Dragon variant set to {}.",
            next.strip_prefix("saintsdragons:")
                .unwrap_or(&next)
                .replace('_', " ")
        )
    };
    if !appearance.save(mob) {
        return UseResult::Fail;
    }
    visuals::invalidate_appearance(mob.id());
    mobs.message(player, &message, true);
    UseResult::Success
}

pub(crate) fn change_gender(mob: Entity<'_>, female: bool) -> bool {
    let mut appearance = Appearance::load(mob);
    appearance.female = female;
    let saved = appearance.save(mob);
    if saved {
        visuals::invalidate_appearance(mob.id());
    }
    saved
}

pub(crate) fn change_variant(mob: Entity<'_>, species: &str, id: &str) -> bool {
    let mut appearance = Appearance::load(mob);
    appearance.set_variant_id(species, id);
    let saved = appearance.save(mob);
    if saved {
        visuals::invalidate_appearance(mob.id());
    }
    saved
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
            ..Appearance::default()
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
    fn juvenile_pending_variant_is_saved_and_revealed_at_maturity() {
        let appearance = Appearance::baby_appearance("raevyx", true, "saintsdragons:night_gold");
        let loaded: Appearance =
            fastnbt::from_bytes(&fastnbt::to_bytes(&appearance).unwrap()).unwrap();
        assert_eq!(
            loaded.texture("baby_raevyx").as_deref(),
            Some("default_female")
        );
        assert_eq!(
            loaded.texture("raevyx").as_deref(),
            Some("night_gold_female")
        );
        let custom = Appearance::baby_appearance("raevyx", false, "custom:glacier");
        assert_eq!(custom.texture("baby_raevyx"), None);
        assert_eq!(custom.texture("raevyx").as_deref(), Some("custom:glacier"));
    }

    #[test]
    fn spawn_egg_variants_follow_the_released_weights() {
        for (species, rare_threshold) in [
            ("cindervane", 85),
            ("volitans", 85),
            ("raevyx", 90),
            ("ignivorus", 95),
        ] {
            let roll = |ticket| {
                let id = spawn_variant(species, false, true, || {
                    crate::dragon_variants::choose(
                        &crate::dragon_variants::DEFAULTS,
                        species,
                        0,
                        |_| false,
                        |_| ticket,
                    )
                    .to_owned()
                });
                let mut appearance = Appearance::default();
                appearance.set_variant_id(species, &id);
                appearance.variant
            };
            assert_eq!(roll(rare_threshold - 1), 0);
            assert_eq!(roll(rare_threshold), 1);
            assert_eq!(roll(99), 1);
        }
    }

    #[test]
    fn natural_varasuchus_in_end_is_not_void_kissed() {
        assert_eq!(
            spawn_variant("varasuchus", true, false, || "saintsdragons:default"
                .to_owned()),
            "saintsdragons:default"
        );
        assert_eq!(
            spawn_variant("varasuchus", true, true, || panic!(
                "End egg bypasses registry"
            )),
            "saintsdragons:void_kissed"
        );
    }

    #[test]
    fn custom_variant_id_survives_nbt_and_legacy_saves_still_load() {
        let mut appearance = Appearance::default();
        appearance.set_variant_id("cindervane", "custom:glacier");
        let loaded: Appearance =
            fastnbt::from_bytes(&fastnbt::to_bytes(&appearance).unwrap()).unwrap();
        assert_eq!(loaded.custom_variant.as_deref(), Some("custom:glacier"));
        assert_eq!(
            loaded.texture("cindervane").as_deref(),
            Some("custom:glacier")
        );
        let legacy =
            fastnbt::to_bytes(&serde_json::json!({"female": false, "variant": 2})).unwrap();
        let loaded: Appearance = fastnbt::from_bytes(&legacy).unwrap();
        assert_eq!(loaded.texture("cindervane").as_deref(), Some("piebald"));
    }
}

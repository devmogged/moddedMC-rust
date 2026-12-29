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
const RESIDENT: &str = "saintsdragons:roost_resident";
const DATA: &str = "saintsdragons:appearance";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Appearance {
    pub(crate) female: bool,
    // Runtime cache only. Regrowth has its own persisted timers.
    #[serde(skip)]
    pub(crate) grown: Option<(bool, bool)>,
    variant: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_variant: Option<String>,
}

fn variants(species: &str) -> Option<&'static [&'static str]> {
    Some(match species {
        "sylvestria" => &["default"],
        "cindervane" => &["default", "albino", "piebald"],
        "ignivorus" => &["default", "crimson", "zero", "ivory"],
        "raevyx" => &["default", "night_gold"],
        "varasuchus" => &["default", "void_kissed"],
        "volitans" => &["default", "bloodshot"],
        "atroxiia" | "hakuguma" | "nulljaw" | "stegonaut" => &["default"],
        _ => return None,
    })
}

/// Varasuchus.chooseSpawnTextureVariantId only overrides spawn eggs in the End.
pub(crate) fn varasuchus_spawned(
    world: World<'_>,
    mob: Entity<'_>,
    reason: u32,
    mut random: moddedmc_api::equipment::SpawnRandom<'_>,
) {
    if reason != moddedmc_api::abi::vanilla_spawn_reason::SPAWN_ITEM_USE
        || world.dimension_id() != Some("minecraft:the_end")
    {
        return;
    }
    // Entity-added hooks can already have initialized the dragon's gender.
    let mut appearance = Appearance {
        female: Appearance::gender(mob).unwrap_or_else(|| random.below(2) == Some(1)),
        ..Appearance::default()
    };
    appearance.set_variant_id("varasuchus", "saintsdragons:void_kissed");
    if appearance.save(mob) {
        visuals::invalidate_appearance(mob.id());
    }
}

/// Initialize an adult that joined without a saved appearance.
pub fn ensure(world: World<'_>, mob: Entity<'_>, species: &str) {
    if mob.data(DATA).is_some() || variants(species).is_none() {
        return;
    }
    let mut appearance = Appearance {
        female: random(2) == 1,
        ..Appearance::default()
    };
    if let Some(view) = mob.view() {
        let pos = crate::flight::cell(view.position);
        let structure_variant =
            if matches!(species, "ignivorus" | "varasuchus") && mob.data(RESIDENT).is_some() {
                if !crate::spawners::roost_habitat(world, pos, species == "varasuchus") {
                    mob.discard();
                    return;
                }
                mob.set_data(RESIDENT, &[]);
                mob.change(&crate::spawners::spawn_rotation(random(1 << 24)));
                crate::dragon_variants::roost_variant(species, world, pos)
            } else {
                None
            };
        if let Some(id) = structure_variant {
            // Java authorizes Ivory only when a matching structure roll selected it.
            appearance.assign_variant(species, &id);
        } else {
            let id = crate::dragon_variants::spawn(species, world, pos);
            appearance.set_variant_id(species, &id);
        }
    }
    if appearance.save(mob) {
        visuals::invalidate_appearance(mob.id());
    }
}

#[derive(Deserialize)]
struct TemplateAppearance<'a> {
    id: &'a str,
    #[serde(rename = "IsFemale", default)]
    female: bool,
    #[serde(rename = "TextureVariantId", default)]
    variant: Option<&'a str>,
    #[serde(rename = "RoostResident", default)]
    resident: bool,
    #[serde(rename = "Pos")]
    position: [f64; 3],
}

pub fn spawned_from_template(mob: Entity<'_>, nbt: &[u8]) {
    let Ok(data) = fastnbt::from_bytes::<TemplateAppearance<'_>>(nbt) else {
        return;
    };
    crate::roost::set_home(mob, data.position);
    // The structure hook runs before the anchor chunk is readable. Only the
    // converted pool entries defer their habitat and appearance to AI start.
    if data.resident {
        mob.set_data(RESIDENT, nbt);
        return;
    }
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
        let id = if crate::dragon_variants::protected(species, id) {
            "saintsdragons:default"
        } else {
            id
        };
        self.assign_variant(species, id);
    }

    fn assign_variant(&mut self, species: &str, id: &str) {
        let legacy = id.strip_prefix("saintsdragons:").and_then(|name| {
            variants(species)?
                .iter()
                .position(|candidate| *candidate == name)
        });
        self.variant = legacy.unwrap_or_default() as u8;
        self.custom_variant = legacy.is_none().then(|| id.to_owned());
    }

    pub(crate) fn variant_id(&self, species: &str) -> String {
        self.custom_variant.clone().unwrap_or_else(|| {
            let legacy = variants(species)
                .and_then(|entries| entries.get(usize::from(self.variant)))
                .copied()
                .unwrap_or("default");
            format!("saintsdragons:{legacy}")
        })
    }

    pub(crate) fn can_breed(mob: Entity<'_>, species: &str) -> bool {
        let appearance = match mob.data(DATA) {
            Some(bytes) => {
                let Ok(saved) = fastnbt::from_bytes::<Self>(&bytes) else {
                    return false;
                };
                saved
            }
            None => Self::default(),
        };
        crate::dragon_variants::breedable(species, &appearance.variant_id(species))
    }

    pub fn gender(mob: Entity<'_>) -> Option<bool> {
        let appearance: Self = fastnbt::from_bytes(&mob.data(DATA)?).ok()?;
        Some(appearance.female)
    }

    pub fn load(mob: Entity<'_>) -> Self {
        let kind = MOBS.get().and_then(|m| m.kind(mob));
        if kind == Some(crate::barbed_pagif::KIND) {
            return Self {
                custom_variant: Some(crate::barbed_pagif::texture(mob).to_owned()),
                ..Self::default()
            };
        }
        let mut appearance: Self = mob
            .data(DATA)
            .and_then(|nbt| fastnbt::from_bytes(&nbt).ok())
            .unwrap_or_default();
        if kind == Some(crate::taming::sylvestria::KIND) {
            appearance.grown = crate::taming::sylvestria::grown(mob);
        }
        appearance
    }

    fn save(self, mob: Entity<'_>) -> bool {
        let Ok(nbt) = fastnbt::to_bytes(&self) else {
            return false;
        };
        if MOBS.get().and_then(|mobs| mobs.kind(mob)) == Some("saintsdragons:sylvestria") {
            let scale = crate::eggs::sylvestria_scale(self.female, crate::eggs::is_juvenile(mob));
            let Some(health) = crate::MOB_HEALTH.get() else {
                return false;
            };
            if !health.set_attribute(mob, "minecraft:scale", scale) {
                return false;
            }
        }
        mob.set_data(DATA, &nbt)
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
            // HakugumaModel.getBabyTexture always returns the same baby skin.
            if adult == "hakuguma" {
                return None;
            }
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

#[cfg(test)]
mod breeding_tests {
    use super::*;

    #[test]
    fn zero_survives_nbt_and_juvenile_textures_hide_adult_skin() {
        let appearance = Appearance::baby_appearance("ignivorus", true, "saintsdragons:zero");
        let saved = fastnbt::to_bytes(&appearance).unwrap();
        let restored: Appearance = fastnbt::from_bytes(&saved).unwrap();
        assert_eq!(restored.variant_id("ignivorus"), "saintsdragons:zero");
        assert_eq!(
            restored.texture("baby_ignivorus").as_deref(),
            Some("default_female")
        );
        assert_eq!(
            restored.texture("ignivorus").as_deref(),
            Some("zero_female")
        );
    }

    #[test]
    fn new_unauthorized_ivory_assignment_falls_back_to_default() {
        let appearance = Appearance::baby_appearance("ignivorus", false, "saintsdragons:ivory");
        assert_eq!(appearance.variant_id("ignivorus"), "saintsdragons:default");
        let existing = Appearance {
            variant: 3,
            ..Appearance::default()
        };
        assert_eq!(existing.variant_id("ignivorus"), "saintsdragons:ivory");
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
        let current = appearance.variant_id(species);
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
mod hakuguma_tests {
    use super::*;
    #[test]
    fn saved_adult_variants_stay_hidden_on_both_babies() {
        for female in [false, true] {
            for (id, key) in [
                (
                    "default",
                    if female { Some("default_female") } else { None },
                ),
                (
                    "hakuguma_kintsugi",
                    Some(if female {
                        "hakuguma_kintsugi_female"
                    } else {
                        "hakuguma_kintsugi"
                    }),
                ),
            ] {
                let a =
                    Appearance::baby_appearance("hakuguma", female, &format!("saintsdragons:{id}"));
                let a: Appearance = fastnbt::from_bytes(&fastnbt::to_bytes(&a).unwrap()).unwrap();
                assert_eq!(a.texture("baby_hakuguma"), None);
                assert_eq!(a.texture("hakuguma").as_deref(), key);
            }
        }
        let a = Appearance::baby_appearance("atroxiia", true, "saintsdragons:default");
        assert_eq!(
            a.texture("baby_atroxiia").as_deref(),
            Some("default_female")
        );
    }
}

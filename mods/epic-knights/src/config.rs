//! Server-side general options, loaded before item defaults are registered.
use crate::catalog::{Armor, Shield, Weapon};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::OnceLock;

const DEFAULT_FILE: &str = concat!(
    "equipMonsters=true\n",
    "equipMonstersOnlyIfHard=true\n",
    "equipChance=0.5\n",
    "overrideEquipment=false\n",
    "enableSurcoatRecipeForAllArmor=true\n",
    "disableAttackReach=false\n",
    "disableLanceCollision=false\n",
    "disableArmorPiercing=false\n",
    "disableLaceration=false\n",
    "disableTwoHanded=false\n",
    "disableWeaponBlocking=false\n",
    "disableRandomizedParrying=false\n",
    "disableShieldOverflow=false\n",
    "disableSilverDamage=false\n",
    "disableHalberdDismount=false\n",
);

#[derive(Clone, Copy)]
pub struct General {
    pub equip_monsters: bool,
    pub hard_only: bool,
    pub equip_chance: f32,
    pub override_equipment: bool,
    pub all_surcoats: bool,
    pub disable_reach: bool,
    pub disable_lance: bool,
    pub disable_piercing: bool,
    pub disable_laceration: bool,
    pub disable_two_handed: bool,
    pub disable_blocking: bool,
    pub disable_randomized_parrying: bool,
    pub disable_shield_overflow: bool,
    pub disable_silver_damage: bool,
    pub disable_halberd_dismount: bool,
}

const DEFAULT: General = General {
    equip_monsters: true,
    hard_only: true,
    equip_chance: 0.5,
    override_equipment: false,
    all_surcoats: true,
    disable_reach: false,
    disable_lance: false,
    disable_piercing: false,
    disable_laceration: false,
    disable_two_handed: false,
    disable_blocking: false,
    disable_randomized_parrying: false,
    disable_shield_overflow: false,
    disable_silver_damage: false,
    disable_halberd_dismount: false,
};
static GENERAL: OnceLock<General> = OnceLock::new();
static PROFILES: OnceLock<Profiles> = OnceLock::new();

const PROFILE_FILE: &str = "# Restart to apply. Keys use catalog IDs, shared across material tiers.\n# pike.baseAttackDamage=3\n# ranseur.canBlock=true\n# ranseur.weight=4\n# ranseur.maxBlockDamage=6\n# stylet.armorPiercing=15\n# pavese.weight=10\n# pavese.maxBlockDamage=8\n# knight_chestplate.chestplateDefense=8\n# longbow.durability=420\n# pike.enabled=false\n# iron_pike.enabled=true\n# chainmail.enabled=false\n# heavy_crossbow.enabled=false\n";

#[derive(Default)]
struct Profiles(HashMap<String, HashMap<String, String>>);

impl Profiles {
    fn parse(text: &str) -> Self {
        let mut profiles = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let Some((id, field)) = key.trim().split_once('.') else {
                continue;
            };
            if !id.starts_with('#') {
                profiles
                    .0
                    .entry(id.into())
                    .or_default()
                    .insert(field.into(), value.trim().into());
            }
        }
        profiles
    }

    fn value<T: FromStr + Copy>(
        &self,
        id: &str,
        field: &str,
        default: T,
        valid: impl FnOnce(T) -> bool,
    ) -> T {
        self.0
            .get(id)
            .and_then(|fields| fields.get(field))
            .and_then(|value| value.parse::<T>().ok())
            .filter(|value| valid(*value))
            .unwrap_or(default)
    }

    fn item_enabled(&self, path: &str) -> bool {
        // The bag is required by the stack-preserving crafting finishers.
        if path == "medieval_bag" {
            return true;
        }
        self.item_value(path, "enabled", true, |_| true)
    }

    fn item_value<T: FromStr + Copy>(
        &self,
        path: &str,
        field: &str,
        default: T,
        valid: impl Fn(T) -> bool,
    ) -> T {
        let family = item_family(path);
        let default = self.value(release_family(family), field, default, &valid);
        let default = self.value(family, field, default, &valid);
        self.value(path, field, default, valid)
    }

    fn family_value<T: FromStr + Copy>(
        &self,
        id: &str,
        field: &str,
        default: T,
        valid: impl Fn(T) -> bool,
    ) -> T {
        let default = self.value(release_family(id), field, default, &valid);
        self.value(id, field, default, valid)
    }

    fn weapon(&self, mut profile: Weapon) -> Weapon {
        let id = profile.id;
        let finite = |value: f32| value.is_finite() && value >= 0.0;
        profile.base = self.family_value(id, "baseAttackDamage", profile.base, finite);
        profile.rate = self.family_value(id, "baseAttackSpeed", profile.rate, |value| {
            value.is_finite() && value > 0.0
        });
        profile.reach = self.family_value(id, "bonusAttackReach", profile.reach, finite);
        profile.size = self.family_value(id, "sizeFactor", profile.size, finite);
        profile.weight = self.family_value(id, "weight", profile.weight, finite);
        profile.armor_piercing =
            self.family_value(id, "armorPiercing", profile.armor_piercing, |value| {
                value <= 100
            });
        profile.two_handed =
            self.family_value(id, "twoHanded", profile.two_handed, |value| value <= 2);
        profile.can_block = self.family_value(id, "canBlock", profile.can_block, |_| true);
        profile.block_limit = self.family_value(id, "maxBlockDamage", profile.block_limit, finite);
        profile.flamebladed = self.family_value(id, "isFlamebladed", profile.flamebladed, |_| true);
        profile.halberd = self.family_value(id, "isHalberd", profile.halberd, |_| true);
        profile
    }

    fn shield(&self, mut profile: Shield) -> Shield {
        let id = profile.id;
        let finite = |value: f32| value.is_finite() && value >= 0.0;
        profile.base = self.family_value(id, "baseDurability", profile.base, |value| value > 0);
        profile.factor = self.family_value(id, "materialFactor", profile.factor, finite);
        profile.base_weight = self.family_value(id, "weight", profile.base_weight, finite);
        profile.base_block_damage =
            self.family_value(id, "maxBlockDamage", profile.base_block_damage, finite);
        profile
    }

    fn armor(&self, mut armor: Armor) -> Armor {
        let id = armor.id;
        let finite = |value: f32| value.is_finite() && value >= 0.0;
        let slot = match armor.slot {
            "head" => "helmet",
            "chest" => "chestplate",
            "legs" => "leggings",
            "feet" => "boots",
            _ => return armor,
        };
        armor.durability = self.item_value(
            id,
            &format!("{slot}Durability"),
            armor.durability,
            |value| value > 0,
        );
        armor.defense = self.item_value(id, &format!("{slot}Defense"), armor.defense, finite);
        armor.toughness = self.item_value(id, "toughness", armor.toughness, finite);
        armor.knockback = self.item_value(id, "knockbackResistance", armor.knockback, finite);
        armor.enchant = self.item_value(id, "enchantmentValue", armor.enchant, |value| value >= 0);
        armor
    }
}

// The Java registration helpers select a weapon/shield type before selecting
// the material, and an armor type before selecting the equipment slot.
fn item_family(path: &str) -> &str {
    use crate::catalog::{ARMOR, SHIELDS, TIERS, WEAPONS};
    if let Some((tier, kind)) = path.split_once('_')
        && TIERS.iter().any(|entry| entry.id == tier)
        && (WEAPONS.iter().any(|entry| entry.id == kind)
            || SHIELDS.iter().any(|entry| entry.id == kind))
    {
        return kind;
    }
    if !ARMOR.iter().any(|armor| armor.id == path) {
        return path;
    }
    match path {
        "coif" | "pantyhose" => "gambeson",
        "face_helmet" => "lamellar",
        "greathelm" => "crusader",
        "rustedgreathelm" => "rustedcrusader",
        "maximilian_helmet" => path,
        _ => [
            "_boots",
            "_leggings",
            "_chestplate",
            "_helmet",
            "_decoration",
        ]
        .into_iter()
        .find_map(|suffix| path.strip_suffix(suffix))
        .unwrap_or(path),
    }
}

// Java's configuration map keys differ from several registry paths.
fn release_family(family: &str) -> &str {
    match family {
        "stylet" => "stiletto",
        "shortsword" => "shortSword",
        "chivalrylance" => "giantLance",
        "bastardsword" => "bastardSword",
        "flamebladedsword" => "flameBladedSword",
        "lochaberaxe" => "lochaberAxe",
        "concavehalberd" => "concaveEdgedHalberd",
        "heavymace" => "heavyMace",
        "heavywarhammer" => "heavyWarHammer",
        "lucernhammer" => "lucerneHammer",
        "morgenstern" => "morningstar",
        "chainmorgenstern" => "flail",
        "blacksmith_hammer" => "blacksmithHammer",
        "barbedclub" => "barbedClub",
        "noble_sword" => "nobleSword",
        "rusted_bastardsword" => "rustedBastardSword",
        "rusted_heavymace" => "rustedHeavyMace",
        "messer_sword" => "messerSword",
        "heatershield" => "heaterShield",
        "ellipticalshield" => "ellipticalShield",
        "roundshield" => "roundShield",
        "pavese" => "pavise",
        "kiteshield" => "kiteShield",
        "corruptedroundshield" => "corruptedRoundShield",
        "heavy_crossbow" => "heavyCrossbow",
        "maximilian_helmet" => "maximilianHelmet",
        "ceremonialarmet" => "ceremonialArmet",
        "rustedbarbute" => "rustedBarbute",
        "rustedhalfarmor" => "rustedHalfarmor",
        "rustedchainmail" => "rustedChainmail",
        "rustedkettlehat" => "rustedKettlehat",
        "rustednorman" => "rustedNorman",
        "rustedcrusader" => "rustedCrusader",
        "xivcenturyknight" => "xivCenturyKnight",
        "wingedhussar" => "wingedHussarChestplate",
        "grand_bascinet" => "grandBascinet",
        _ => family,
    }
}

pub fn item_enabled(item: &str) -> bool {
    let Some(path) = item.strip_prefix("magistuarmory:") else {
        return true;
    };
    PROFILES
        .get()
        .is_none_or(|config| config.item_enabled(path))
}

pub fn weapon(profile: Weapon) -> Weapon {
    general().weapon(
        PROFILES
            .get()
            .map_or(profile, |config| config.weapon(profile)),
    )
}

pub fn shield(profile: Shield) -> Shield {
    PROFILES
        .get()
        .map_or(profile, |config| config.shield(profile))
}

pub fn shield_repairable(id: &str) -> bool {
    PROFILES
        .get()
        .is_none_or(|config| config.family_value(id, "repairable", true, |_| true))
}

pub fn armor(profile: Armor) -> Armor {
    PROFILES
        .get()
        .map_or(profile, |config| config.armor(profile))
}

pub fn ranged(id: &str, durability: i32, pull_ticks: i32, speed: f32) -> (i32, i32, f32) {
    let Some(config) = PROFILES.get() else {
        return (durability, pull_ticks, speed);
    };
    (
        config.family_value(id, "durability", durability, |value| value > 0),
        config.family_value(id, "pullTime", pull_ticks, |value| value > 0),
        config.family_value(id, "projectileSpeed", speed, |value| {
            value.is_finite() && value > 0.0
        }),
    )
}

pub fn general() -> General {
    GENERAL.get().copied().unwrap_or(DEFAULT)
}

impl General {
    pub(super) fn parse(text: &str) -> Self {
        let mut result = DEFAULT;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            if key == "equipChance" {
                if let Ok(chance) = value.parse::<f32>()
                    && (0.0..=1.0).contains(&chance)
                {
                    result.equip_chance = chance;
                }
                continue;
            }
            let Ok(value) = value.parse::<bool>() else {
                continue;
            };
            match key {
                "equipMonsters" => result.equip_monsters = value,
                "equipMonstersOnlyIfHard" => result.hard_only = value,
                "overrideEquipment" => result.override_equipment = value,
                "enableSurcoatRecipeForAllArmor" => result.all_surcoats = value,
                "disableAttackReach" => result.disable_reach = value,
                "disableLanceCollision" => result.disable_lance = value,
                "disableArmorPiercing" => result.disable_piercing = value,
                "disableLaceration" => result.disable_laceration = value,
                "disableTwoHanded" => result.disable_two_handed = value,
                "disableWeaponBlocking" => result.disable_blocking = value,
                "disableRandomizedParrying" => result.disable_randomized_parrying = value,
                "disableShieldOverflow" => result.disable_shield_overflow = value,
                "disableSilverDamage" => result.disable_silver_damage = value,
                "disableHalberdDismount" => result.disable_halberd_dismount = value,
                _ => {}
            }
        }
        result
    }

    pub fn weapon(self, mut profile: Weapon) -> Weapon {
        if self.disable_reach {
            profile.reach = 0.0;
        }
        if self.disable_piercing {
            profile.armor_piercing = 0;
        }
        if self.disable_laceration {
            profile.flamebladed = false;
        }
        if self.disable_two_handed {
            profile.two_handed = 0;
        }
        if self.disable_blocking {
            profile.can_block = false;
            profile.block_limit = 0.0;
        }
        if self.disable_halberd_dismount {
            profile.halberd = false;
        }
        profile
    }
}

pub fn load() {
    let path = moddedmc_api::data_dir().join("general.txt");
    let config = match std::fs::read_to_string(&path) {
        Ok(text) => General::parse(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Err(error) = std::fs::write(path, DEFAULT_FILE) {
                moddedmc_api::warn(&format!(
                    "Epic Knights: cannot create general config: {error}"
                ));
            }
            DEFAULT
        }
        Err(error) => {
            moddedmc_api::warn(&format!(
                "Epic Knights: cannot read general config: {error}"
            ));
            DEFAULT
        }
    };
    let _ = GENERAL.set(config);
    let path = moddedmc_api::data_dir().join("profiles.txt");
    let profiles = match std::fs::read_to_string(&path) {
        Ok(text) => Profiles::parse(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Err(error) = std::fs::write(path, PROFILE_FILE) {
                moddedmc_api::warn(&format!(
                    "Epic Knights: cannot create profiles config: {error}"
                ));
            }
            Profiles::default()
        }
        Err(error) => {
            moddedmc_api::warn(&format!(
                "Epic Knights: cannot read profiles config: {error}"
            ));
            Profiles::default()
        }
    };
    let _ = PROFILES.set(profiles);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_weapon_and_shield_keys_apply_to_registration_and_stats() {
        let config = Profiles::parse(concat!(
            "stiletto.enabled=false\niron_stylet.enabled=true\n",
            "giantLance.baseAttackDamage=8\npavise.weight=3\n",
            "heavyCrossbow.enabled=false\ncorruptedRoundShield.enabled=false\n",
        ));
        assert!(!config.item_enabled("wood_stylet"));
        assert!(config.item_enabled("iron_stylet"));
        assert!(!config.item_enabled("heavy_crossbow"));
        assert!(!config.item_enabled("corruptedroundshield"));
        let lance = *crate::catalog::WEAPONS
            .iter()
            .find(|w| w.id == "chivalrylance")
            .unwrap();
        let pavise = *crate::catalog::SHIELDS
            .iter()
            .find(|s| s.id == "pavese")
            .unwrap();
        assert!((config.weapon(lance).base - 8.0).abs() < f32::EPSILON);
        assert!((config.shield(pavise).base_weight - 3.0).abs() < f32::EPSILON);
    }

    #[test]
    fn armor_family_fields_and_release_aliases_apply_before_piece_overrides() {
        let config = Profiles::parse(concat!(
            "crusader.toughness=3\ncrusader.helmetDefense=6\n",
            "greathelm.helmetDefense=7\ncrusader.bootsDurability=100\n",
            "rustedCrusader.enabled=false\nmaximilianHelmet.enabled=false\n",
            "rustedgreathelm.enabled=true\nwingedHussarChestplate.chestplateDefense=9",
        ));
        let armor = |id| config.armor(*crate::catalog::ARMOR.iter().find(|a| a.id == id).unwrap());
        assert!((armor("greathelm").defense - 7.0).abs() < f32::EPSILON);
        assert!((armor("crusader_chestplate").toughness - 3.0).abs() < f32::EPSILON);
        assert_eq!(armor("crusader_boots").durability, 100);
        assert!((armor("wingedhussar_chestplate").defense - 9.0).abs() < f32::EPSILON);
        assert!(!config.item_enabled("rustedcrusader_boots"));
        assert!(config.item_enabled("rustedgreathelm"));
        assert!(!config.item_enabled("maximilian_helmet"));
        assert!(config.item_enabled("maximilian_boots"));
    }

    #[test]
    fn item_enablement_uses_release_families_and_exact_overrides() {
        let config = Profiles::parse(concat!(
            "pike.enabled=false\niron_pike.enabled=true\n",
            "pavese.enabled=false\nchainmail.enabled=false\n",
            "gambeson.enabled=false\nlamellar.enabled=false\n",
            "maximilian.enabled=false\nheavy_crossbow.enabled=false\n",
            "steel_pike.enabled=invalid\n",
        ));
        for path in [
            "wood_pike",
            "steel_pike",
            "iron_pavese",
            "chainmail_helmet",
            "chainmail_boots",
            "coif",
            "pantyhose",
            "face_helmet",
            "maximilian_boots",
            "heavy_crossbow",
        ] {
            assert!(!config.item_enabled(path), "{path}");
        }
        for path in [
            "iron_pike",
            "iron_rondache",
            "rustedchainmail_helmet",
            "maximilian_helmet",
            "armet",
            "longbow",
        ] {
            assert!(config.item_enabled(path), "{path}");
        }
    }

    #[test]
    fn profile_overrides_preserve_unspecified_fields_and_reject_invalid_numbers() {
        let config = Profiles::parse(
            "pike.baseAttackDamage=9\npike.baseAttackSpeed=0\npike.twoHanded=1\npavese.weight=2\nknight_chestplate.chestplateDefense=12",
        );
        let pike = crate::catalog::WEAPONS
            .iter()
            .find(|weapon| weapon.id == "pike")
            .copied()
            .unwrap();
        let modified = config.weapon(pike);
        assert_eq!(modified.base, 9.0);
        assert_eq!(modified.rate, pike.rate);
        assert_eq!(modified.two_handed, 1);
        assert_eq!(modified.reach, pike.reach);
        let pavese = crate::catalog::SHIELDS
            .iter()
            .find(|shield| shield.id == "pavese")
            .copied()
            .unwrap();
        assert_eq!(config.shield(pavese).base_weight, 2.0);
        let armor = crate::catalog::ARMOR
            .iter()
            .find(|armor| armor.id == "knight_chestplate")
            .copied()
            .unwrap();
        assert_eq!(config.armor(armor).defense, 12.0);
        assert_eq!(config.armor(armor).durability, armor.durability);
    }

    #[test]
    fn combat_switches_and_zero_block_cap_are_independent() {
        let profile = crate::catalog::WEAPONS
            .iter()
            .find(|weapon| weapon.id == "stylet")
            .copied()
            .unwrap();
        let enabled = Profiles::parse("stylet.canBlock=true\nstylet.maxBlockDamage=0\nstylet.weight=2\nstylet.armorPiercing=50").weapon(profile);
        assert!(enabled.can_block);
        assert_eq!(enabled.block_limit, 0.0);
        assert_eq!(enabled.weight, 2.0);
        assert_eq!(enabled.armor_piercing, 50);
        let disabled =
            Profiles::parse("stylet.canBlock=false\nstylet.maxBlockDamage=8").weapon(profile);
        assert!(!disabled.can_block);
        assert_eq!(disabled.block_limit, 8.0);
        let defaults = General::parse(DEFAULT_FILE);
        assert!(
            !defaults.disable_randomized_parrying
                && !defaults.disable_shield_overflow
                && !defaults.disable_silver_damage
                && !defaults.disable_halberd_dismount
        );
        let options = General::parse(
            "disableRandomizedParrying=true\ndisableShieldOverflow=true\ndisableSilverDamage=true\ndisableHalberdDismount=true",
        );
        assert!(
            options.disable_randomized_parrying
                && options.disable_shield_overflow
                && options.disable_silver_damage
                && options.disable_halberd_dismount
        );
        let halberd = crate::catalog::WEAPONS
            .iter()
            .find(|weapon| weapon.halberd)
            .copied()
            .unwrap();
        assert!(!options.weapon(halberd).halberd);
        assert!(options.weapon(enabled).can_block);
    }

    #[test]
    fn general_switches_remove_only_disabled_weapon_traits() {
        let config = General::parse(concat!(
            "equipChance=NaN\nequipMonstersOnlyIfHard=false\n",
            "disableAttackReach=true\ndisableArmorPiercing=true\n",
            "disableTwoHanded=true\ndisableWeaponBlocking=true\ndisableLaceration=true",
        ));
        let profile = crate::catalog::WEAPONS
            .iter()
            .find(|weapon| weapon.id == "flamebladedsword")
            .copied()
            .unwrap();
        let modified = config.weapon(profile);
        assert_eq!(config.equip_chance, 0.5);
        assert!(!config.hard_only);
        assert_eq!(modified.reach, 0.0);
        assert_eq!(modified.armor_piercing, 0);
        assert_eq!(modified.two_handed, 0);
        assert!(!modified.can_block);
        assert_eq!(modified.block_limit, 0.0);
        assert!(!modified.flamebladed);
        assert_eq!(modified.base, profile.base);
        assert_eq!(
            General::parse(DEFAULT_FILE).equip_chance,
            DEFAULT.equip_chance
        );
    }
}

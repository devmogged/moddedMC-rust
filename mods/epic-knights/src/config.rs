//! Server-side general options, loaded before item defaults are registered.
use crate::catalog::Weapon;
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
);

#[derive(Clone, Copy)]
pub struct General {
    pub equip_monsters: bool,
    pub hard_only: bool,
    pub equip_chance: f64,
    pub override_equipment: bool,
    pub all_surcoats: bool,
    pub disable_reach: bool,
    pub disable_lance: bool,
    pub disable_piercing: bool,
    pub disable_laceration: bool,
    pub disable_two_handed: bool,
    pub disable_blocking: bool,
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
};
static GENERAL: OnceLock<General> = OnceLock::new();

pub fn general() -> General {
    GENERAL.get().copied().unwrap_or(DEFAULT)
}

impl General {
    fn parse(text: &str) -> Self {
        let mut result = DEFAULT;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            if key == "equipChance" {
                if let Ok(chance) = value.parse::<f64>()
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
            profile.block_limit = 0.0;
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(modified.block_limit, 0.0);
        assert!(!modified.flamebladed);
        assert_eq!(modified.base, profile.base);
        assert_eq!(
            General::parse(DEFAULT_FILE).equip_chance,
            DEFAULT.equip_chance
        );
    }
}

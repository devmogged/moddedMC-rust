//! Default monster equipment distributions from release 10.18.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, Difficulty, World, WorldExtension},
    entities::Entity,
    equipment::{self, Slot},
};

const RUSTED_HEAD: &[&str] = &[
    "rustedchainmail_helmet",
    "rustednorman_helmet",
    "rustedkettlehat",
    "rustedbarbute",
    "rustedgreathelm",
];
const RUSTED_CHEST: &[&str] = &[
    "rustedchainmail_chestplate",
    "rustedcrusader_chestplate",
    "rustedhalfarmor_chestplate",
];
const RUSTED_LEGS: &[&str] = &["rustedchainmail_leggings"];
const RUSTED_FEET: &[&str] = &["rustedchainmail_boots", "rustedcrusader_boots"];
const RUSTED_SHIELDS: &[&str] = &["corruptedroundshield"];

const SLOTS: [Slot; 6] = [
    Slot::Head,
    Slot::Chest,
    Slot::Legs,
    Slot::Feet,
    Slot::MainHand,
    Slot::OffHand,
];
type Pools = [&'static [&'static str]; 6];

fn pools(kind: &str, dimension: &str, default_chance: f64) -> Option<(Pools, f64)> {
    let (pools, chance): (Pools, f64) = match kind.strip_prefix("minecraft:").unwrap_or(kind) {
        "zombie" | "skeleton" if dimension == "minecraft:overworld" => (
            [
                RUSTED_HEAD,
                RUSTED_CHEST,
                RUSTED_LEGS,
                RUSTED_FEET,
                if kind.ends_with("zombie") {
                    &[
                        "rusted_bastardsword",
                        "rusted_bastardsword",
                        "rusted_heavymace",
                    ]
                } else {
                    &["rusted_bastardsword", "minecraft:bow"]
                },
                RUSTED_SHIELDS,
            ],
            default_chance,
        ),
        "piglin_brute" | "zombified_piglin" => (
            [
                &["minecraft:golden_helmet"],
                &["minecraft:golden_chestplate", "brigandine_chestplate"],
                &["minecraft:golden_leggings"],
                &["minecraft:golden_boots", "gambeson_boots"],
                &[
                    "gold_bastardsword",
                    "gold_guisarme",
                    "gold_shortsword",
                    "gold_lochaberaxe",
                ],
                &["gold_buckler", "gold_target"],
            ],
            default_chance,
        ),
        "wither_skeleton" => (
            [
                &["sallet", "maximilian_helmet", "maximilian_helmet"],
                &["gothic_chestplate", "maximilian_chestplate"],
                &["gothic_leggings", "maximilian_leggings"],
                &["gothic_boots"],
                &[
                    "steel_zweihander",
                    "steel_flamebladedsword",
                    "steel_lucernhammer",
                ],
                &[],
            ],
            0.3,
        ),
        _ => return None,
    };
    Some((pools, chance))
}

fn roll_bound(count: usize, chance: f64) -> usize {
    if count == 0 || chance <= 0.0 {
        return 0;
    }
    (count as f64 / chance).min(f64::from(i32::MAX)) as usize
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    equipment::require()?.require_spawn_equipment()?;
    let content = content::require()?;
    content.require_extension(WorldExtension::MobWorldQueries)?;
    content.require_extension(WorldExtension::Dimension)
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for kind in [
        "minecraft:zombie",
        "minecraft:skeleton",
        "minecraft:piglin_brute",
        "minecraft:zombified_piglin",
        "minecraft:wither_skeleton",
    ] {
        equipment.on_spawn_equipment(reg, kind, equip_spawn)?;
    }
    Ok(())
}

fn equip_spawn(world: World<'_>, mob: Entity<'_>, _: f32) {
    let config = crate::config::general();
    if !config.equip_monsters || (config.hard_only && world.difficulty() != Some(Difficulty::Hard))
    {
        return;
    }
    let Some((pools, chance)) = pools(
        mob.type_id(),
        world.dimension_id().unwrap_or_default(),
        config.equip_chance,
    ) else {
        return;
    };
    let Ok(equipment) = equipment::require() else {
        return;
    };
    for (slot, pool) in SLOTS.into_iter().zip(pools) {
        let chance = if slot == Slot::OffHand {
            chance * 0.5
        } else {
            chance
        };
        let bound = roll_bound(pool.len(), chance);
        // The host supplies one world RNG draw, not a stream for all six slots.
        let Some(item) = (bound > 0)
            .then(|| rand::random_range(0..bound))
            .and_then(|index| pool.get(index))
        else {
            if config.override_equipment {
                equipment.set_living_equipment(mob, slot, None, false);
            }
            continue;
        };
        let id = if item.contains(':') {
            (*item).to_owned()
        } else {
            format!("magistuarmory:{item}")
        };
        if let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1i32})) {
            equipment.set_living_equipment(mob, slot, Some(&stack), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_pools_keep_duplicates_dimension_and_integer_roll_bounds() {
        assert!(pools("minecraft:zombie", "minecraft:the_nether", 0.5).is_none());
        let (zombie, chance) = pools("minecraft:zombie", "minecraft:overworld", 0.5).unwrap();
        assert_eq!(
            zombie[4],
            [
                "rusted_bastardsword",
                "rusted_bastardsword",
                "rusted_heavymace"
            ]
        );
        assert_eq!(roll_bound(zombie[4].len(), chance), 6);
        assert_eq!(roll_bound(zombie[5].len(), chance * 0.5), 4);
        let (wither, chance) =
            pools("minecraft:wither_skeleton", "minecraft:the_nether", 0.8).unwrap();
        assert_eq!(
            wither[0]
                .iter()
                .filter(|&&item| item == "maximilian_helmet")
                .count(),
            2
        );
        assert_eq!(roll_bound(wither[3].len(), chance), 3);
        assert_eq!(roll_bound(wither[5].len(), chance * 0.5), 0);
        assert!(pools("minecraft:piglin", "minecraft:the_nether", 0.5).is_none());
        assert_eq!(
            pools("minecraft:zombie", "minecraft:overworld", 0.8)
                .unwrap()
                .1,
            0.8
        );
        assert_eq!(roll_bound(3, 0.0), 0);
    }
}

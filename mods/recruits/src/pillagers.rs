//! Vanilla hostile-mob targeting and optional illager spawn loadouts.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entity,
    equipment::{self, Slot, SpawnRandom},
    mob_ai::{
        self, Goal, MobAi, goal_control, goal_phase, native_goal_kind,
        native_target_predicate as flag,
    },
};
use serde_json::{Map, Value};

pub(crate) const TARGET: u64 = 100;

#[derive(Clone, Copy, Default)]
pub(crate) struct Rules {
    attack_monsters: bool,
    monsters_attack: bool,
    raid_animals: bool,
    range: bool,
    pillager_items: bool,
    vindicator_items: bool,
}

impl Rules {
    pub(crate) fn parse(object: &Map<String, Value>) -> Option<Self> {
        let mut r = Self::default();
        for (key, field) in [
            ("PillagerAttackMonsters", &mut r.attack_monsters),
            ("MonstersAttackPillagers", &mut r.monsters_attack),
            ("ShouldPillagersRaidNaturally", &mut r.raid_animals),
            ("PillagerIncreasedCombatRange", &mut r.range),
            ("PillagerSpawnItems", &mut r.pillager_items),
            ("VindicatorSpawnItems", &mut r.vindicator_items),
        ] {
            if let Some(value) = object.get(key) {
                *field = value.as_bool()?;
            }
        }
        Some(r)
    }
}

const ILLAGERS: &[&str] = &["pillager", "vindicator", "evoker", "illusioner"];
const MONSTERS: &[&str] = &[
    "zombie",
    "husk",
    "drowned",
    "zombie_villager",
    "skeleton",
    "stray",
    "bogged",
    "wither_skeleton",
    "spider",
    "cave_spider",
    "witch",
    "ravager",
    "phantom",
    "blaze",
    "breeze",
    "piglin",
    "piglin_brute",
    "zombified_piglin",
    "guardian",
    "elder_guardian",
    "shulker",
    "silverfish",
    "endermite",
    "ghast",
    "hoglin",
    "zoglin",
];
const RAID_ANIMALS: &[&str] = &[
    "cow",
    "sheep",
    "pig",
    "chicken",
    "rabbit",
    "horse",
    "donkey",
    "mule",
    "goat",
    "llama",
    "trader_llama",
    "camel",
    "mooshroom",
    "cat",
    "wolf",
    "fox",
    "panda",
    "polar_bear",
    "turtle",
    "bee",
    "frog",
    "armadillo",
    "ocelot",
    "sniffer",
    "axolotl",
];

fn combat_monster(kind: &str) -> bool {
    matches!(
        kind,
        "zombie"
            | "husk"
            | "drowned"
            | "zombie_villager"
            | "skeleton"
            | "stray"
            | "bogged"
            | "wither_skeleton"
            | "spider"
            | "cave_spider"
    )
}

fn accepts(r: Rules, attacker: &str, target: &str, recruit: bool) -> bool {
    if recruit {
        return true;
    }
    (ILLAGERS.contains(&attacker)
        && ((r.attack_monsters && combat_monster(target))
            || (r.raid_animals && RAID_ANIMALS.contains(&target))))
        || (r.monsters_attack && combat_monster(attacker) && ILLAGERS.contains(&target))
}

pub(crate) fn initialize(ai: MobAi) -> Result<(), InterfaceUnavailable> {
    ai.require_extension(mob_ai::MobAiExtension::VanillaGoals)?;
    mob_ai::require_goal_control()?;
    let r = crate::config::pillagers();
    if r.pillager_items || r.vindicator_items || r.range {
        let equipment = equipment::require()?;
        equipment.require_vanilla_spawn()?;
        equipment.require_living_actions()?;
    }
    Ok(())
}

pub(crate) fn register(ai: MobAi, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for kind in ILLAGERS.iter().chain(MONSTERS) {
        ai.add_vanilla_goal(
            reg,
            &Goal {
                kind: &format!("minecraft:{kind}"),
                key: TARGET,
                priority: 3,
                controls: goal_control::TARGET,
            },
        )?;
    }
    let r = crate::config::pillagers();
    if r.pillager_items || r.range {
        equipment::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_vanilla_spawn(reg, "minecraft:pillager", spawn)?;
    }
    if r.vindicator_items {
        equipment::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_vanilla_spawn(reg, "minecraft:vindicator", spawn)?;
    }
    Ok(())
}

fn candidate(world: World<'_>, mob: Entity<'_>, id: i32, range: f64, sight: bool) -> Option<f64> {
    let entities = crate::ENTITIES.get()?;
    let mobs = crate::MOBS.get()?;
    let control = mob_ai::require_goal_control().ok()?;
    let flags = control.target_predicates(mob, id);
    let required = flag::VALID | flag::CAN_ATTACK | flag::WITHIN_HOME;
    if flags & required != required
        || (sight && (flags & flag::LINE_OF_SIGHT == 0 || flags & flag::INVISIBLE != 0))
    {
        return None;
    }
    let origin = mob.view()?.position;
    entities
        .with_entity(world, id, |other| {
            let logical = mobs.kind(other);
            let recruit = logical.and_then(crate::model::Class::from_id).is_some();
            if logical.is_some() && !recruit {
                return None;
            }
            if !accepts(
                crate::config::pillagers(),
                mob.type_id().trim_start_matches("minecraft:"),
                other.type_id().trim_start_matches("minecraft:"),
                recruit,
            ) {
                return None;
            }
            let pos = other.view()?.position;
            let distance = (0..3).map(|i| (pos[i] - origin[i]).powi(2)).sum::<f64>();
            (distance <= range * range).then_some(distance)
        })
        .flatten()
}

fn nearest(world: World<'_>, mob: Entity<'_>, range: f64) -> Option<i32> {
    let entities = crate::ENTITIES.get()?;
    let pos = mob.view()?.position;
    entities
        .entities_in(
            world,
            pos.map(|x| x - range),
            pos.map(|x| x + range),
            mob.id(),
        )
        .into_iter()
        .filter_map(|id| candidate(world, mob, id, range, true).map(|d| (id, d)))
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(id, _)| id)
}

pub(crate) fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = crate::MOB_AI.get() else {
        return false;
    };
    if crate::MOBS.get().and_then(|m| m.kind(mob)).is_some() {
        return false;
    }
    let range = mob
        .attribute_value("minecraft:follow_range")
        .unwrap_or(16.0)
        .clamp(1.0, 64.0);
    match phase {
        goal_phase::CAN_START => ai.target(mob).is_none() && nearest(world, mob, range).is_some(),
        goal_phase::START => {
            nearest(world, mob, range).is_some_and(|id| ai.set_target(world, mob, Some(id)))
        }
        goal_phase::CONTINUE => ai
            .target(mob)
            .is_some_and(|id| candidate(world, mob, id, range, false).is_some()),
        goal_phase::STOP => {
            if ai
                .target(mob)
                .is_some_and(|id| candidate(world, mob, id, f64::INFINITY, false).is_some())
            {
                let _ = ai.set_target(world, mob, None);
            }
            false
        }
        _ => false,
    }
}

fn loadout(pillager: bool, roll: u64) -> (&'static str, bool) {
    match (pillager, if pillager { roll % 6 } else { roll % 3 }) {
        (true, 0..=2) => ("minecraft:crossbow", false),
        (true, 3) => ("minecraft:iron_axe", true),
        (false, 0) => ("minecraft:iron_axe", false),
        _ => ("minecraft:iron_sword", true),
    }
}

fn spawn(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    let r = crate::config::pillagers();
    let pillager = mob.type_id().trim_start_matches("minecraft:") == "pillager";
    if pillager && r.range {
        if let Ok(control) = mob_ai::require_goal_control() {
            let _ = control.add(mob, native_goal_kind::RANGED_CROSSBOW_ATTACK, 2, 24.0, "");
        }
    }
    if !(if pillager {
        r.pillager_items
    } else {
        r.vindicator_items
    }) {
        return;
    }
    use moddedmc_api::abi::vanilla_spawn_reason as why;
    if matches!(reason, why::LOAD | why::DIMENSION_TRAVEL | why::CONVERSION) {
        return;
    }
    let Ok(eq) = equipment::require() else {
        return;
    };
    let (item, shield) = loadout(pillager, random.next_u64());
    if let Some(stack) = crate::model::stack(item) {
        let _ = eq.set_living_equipment(mob, Slot::MainHand, Some(&stack), false);
    }
    if shield && let Some(stack) = crate::model::stack("minecraft:shield") {
        let _ = eq.set_living_equipment(mob, Slot::OffHand, Some(&stack), false);
    }
    if let Some(mobs) = crate::MOBS.get() {
        let _ = mobs.make_persistent(mob);
    }
    if pillager
        && item != "minecraft:crossbow"
        && let Ok(control) = mob_ai::require_goal_control()
    {
        let _ = control.add(mob, native_goal_kind::MELEE_ATTACK, 0, 1.15, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_targets_and_loadouts() {
        let mut r = Rules::default();
        assert!(accepts(r, "zombie", "villager", true));
        assert!(!accepts(r, "pillager", "zombie", false));
        r.attack_monsters = true;
        assert!(accepts(r, "pillager", "husk", false));
        assert!(!accepts(r, "zombie", "pillager", false));
        r.monsters_attack = true;
        assert!(accepts(r, "zombie", "pillager", false));
        r.raid_animals = true;
        assert!(accepts(r, "vindicator", "cow", false));
        assert_eq!(
            (0..6)
                .filter(|&n| loadout(true, n).0 == "minecraft:crossbow")
                .count(),
            3
        );
        assert_eq!((0..3).filter(|&n| loadout(false, n).1).count(), 2);
    }
}

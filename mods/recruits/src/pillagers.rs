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
use std::collections::BTreeSet;

const TARGET: u64 = 100;
const SHIELD: u64 = 101;
const SHOUT: u64 = 102;

#[derive(Clone, Copy)]
pub(crate) struct Rules {
    attack_monsters: bool,
    monsters_attack: bool,
    raid_animals: bool,
    range: bool,
    pillager_items: bool,
    vindicator_items: bool,
    quick_raid: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            attack_monsters: false,
            monsters_attack: false,
            raid_animals: false,
            range: false,
            pillager_items: false,
            vindicator_items: false,
            quick_raid: true,
        }
    }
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
            ("QuickStartPillagerRaid", &mut r.quick_raid),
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

fn can_match_non_recruit(r: Rules, attacker: &str) -> bool {
    (ILLAGERS.contains(&attacker) && (r.attack_monsters || r.raid_animals))
        || (r.monsters_attack && combat_monster(attacker))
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
    if r.quick_raid || r.range {
        use moddedmc_api::{entities::EntitiesExtension, mobs::MobsExtension};
        moddedmc_api::entities::require()?
            .require_extension(EntitiesExtension::BurningRaidBanner)?;
        moddedmc_api::mobs::require()?.require_extension(MobsExtension::RaidContext)?;
    }
    if r.quick_raid {
        moddedmc_api::effects::require()?.require_custom_explosion()?;
    }
    if r.pillager_items || r.vindicator_items || r.range {
        let equipment = equipment::require()?;
        equipment.require_vanilla_spawn()?;
        equipment.require_living_actions()?;
        equipment.require_living_hands()?;
    }
    Ok(())
}

pub(crate) fn tick(world: World<'_>) {
    if !crate::config::pillagers().quick_raid {
        return;
    }
    let (Some(entities), Some(mobs), Some(effects)) = (
        crate::ENTITIES.get(),
        crate::MOBS.get(),
        crate::EFFECTS.get(),
    ) else {
        return;
    };
    let player_ids = entities.players(world);
    if player_ids.is_empty() || mobs.boolean_gamerule(world, "raids") != Some(true) {
        return;
    }
    let players: Vec<_> = player_ids
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |player| {
                    if mobs.game_mode(player) == Some(3) {
                        return None;
                    }
                    player.view().map(|view| (id, view.position))
                })
                .flatten()
        })
        .collect();
    if players.is_empty() {
        return;
    }
    let mut seen = BTreeSet::new();
    for &(player, pos) in &players {
        for id in entities.entities_matching(
            world,
            pos.map(|v| v - 16.0),
            pos.map(|v| v + 16.0),
            player,
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::abi::ENTITY_IS_PLAYER,
        ) {
            if !seen.insert(id) {
                continue;
            }
            let _ = entities.with_entity(world, id, |banner| {
                if !banner.burning_raid_banner() {
                    return;
                }
                let Some(view) = banner.view() else {
                    return;
                };
                let center = view.position;
                let nearest = players
                    .iter()
                    .filter_map(|&(id, pos)| {
                        let distance = (0..3).map(|i| (pos[i] - center[i]).powi(2)).sum::<f64>();
                        (distance <= 256.0).then_some((id, distance))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                let Some((nearest, _)) = nearest else {
                    return;
                };
                let applied = entities
                    .with_entity(world, nearest, |player| {
                        let amplifier = effects
                            .effect_instance(player, "minecraft:bad_omen")
                            .map_or(0, |effect| effect.amplifier.saturating_add(1).min(4));
                        let _ = player.remove_effect("minecraft:bad_omen");
                        effects.add_effect_with_flags(
                            player,
                            "minecraft:bad_omen",
                            120_000,
                            amplifier,
                            false,
                            false,
                            true,
                        )
                    })
                    .unwrap_or(false);
                if applied {
                    let _ = effects.custom_explosion(banner, center, 0.5, true, &[], &[]);
                    let _ = banner.discard();
                }
            });
        }
    }
}

pub(crate) fn register(ai: MobAi, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for kind in ILLAGERS.iter().chain(MONSTERS) {
        ai.add_vanilla_goal(
            reg,
            &Goal {
                kind: &format!("minecraft:{kind}"),
                key: TARGET,
                priority: 3,
                controls: goal_control::TARGET | goal_control::CHECK_DORMANT,
            },
        )?;
    }
    let r = crate::config::pillagers();
    for (kind, enabled) in [
        ("minecraft:pillager", r.pillager_items),
        ("minecraft:vindicator", r.vindicator_items),
    ] {
        if enabled {
            ai.add_vanilla_goal(
                reg,
                &Goal {
                    kind,
                    key: SHIELD,
                    priority: 0,
                    controls: goal_control::CHECK_DORMANT,
                },
            )?;
        }
    }
    if r.range {
        ai.add_vanilla_goal(
            reg,
            &Goal {
                kind: "minecraft:pillager",
                key: SHOUT,
                priority: 2,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::CHECK_DORMANT,
            },
        )?;
    }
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
    let origin = mob.view()?.position;
    let attacker = mob.type_id();
    let attacker = attacker.trim_start_matches("minecraft:");
    let rules = crate::config::pillagers();
    let distance = entities
        .with_entity(world, id, |other| {
            let logical = mobs.kind(other);
            let recruit = logical.and_then(crate::model::Class::from_id).is_some();
            if logical.is_some() && !recruit {
                return None;
            }
            if !accepts(
                rules,
                attacker,
                other.type_id().trim_start_matches("minecraft:"),
                recruit,
            ) {
                return None;
            }
            let pos = other.view()?.position;
            let distance = (0..3).map(|i| (pos[i] - origin[i]).powi(2)).sum::<f64>();
            (distance <= range * range).then_some(distance)
        })
        .flatten()?;
    let control = mob_ai::require_goal_control().ok()?;
    let flags = control.target_predicates(mob, id);
    let required = flag::VALID | flag::CAN_ATTACK | flag::WITHIN_HOME;
    if flags & required != required
        || (sight && (flags & flag::LINE_OF_SIGHT == 0 || flags & flag::INVISIBLE != 0))
    {
        return None;
    }
    Some(distance)
}

fn nearest(world: World<'_>, mob: Entity<'_>, range: f64) -> Option<i32> {
    let entities = crate::ENTITIES.get()?;
    let pos = mob.view()?.position;
    entities
        .entities_matching(
            world,
            pos.map(|x| x - range),
            pos.map(|x| x + range),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::entities::ENTITY_NON_LIVING,
        )
        .into_iter()
        .filter_map(|id| candidate(world, mob, id, range, true).map(|d| (id, d)))
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(id, _)| id)
}

pub(crate) fn goal(key: u64, phase: u32, world: World<'_>, mob: Entity<'_>) -> Option<bool> {
    match key {
        TARGET => Some(target_goal(phase, world, mob)),
        SHIELD => Some(shield_goal(phase, world, mob)),
        SHOUT => Some(shout_goal(phase, world, mob)),
        _ => None,
    }
}

fn target_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = crate::MOB_AI.get() else {
        return false;
    };
    if crate::MOBS.get().and_then(|m| m.kind(mob)).is_some() {
        return phase == goal_phase::IS_DORMANT;
    }
    if phase == goal_phase::IS_DORMANT {
        let attacker = mob.type_id();
        let attacker = attacker.trim_start_matches("minecraft:");
        return ai.target(mob).is_some()
            || (!crate::ai::has_live_recruits()
                && !can_match_non_recruit(crate::config::pillagers(), attacker));
    }
    if phase == goal_phase::CAN_START
        && !crate::ai::has_live_recruits()
        && !can_match_non_recruit(
            crate::config::pillagers(),
            mob.type_id().trim_start_matches("minecraft:"),
        )
    {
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

fn shield_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(entities), Some(health), Ok(eq)) = (
        crate::MOB_AI.get(),
        crate::ENTITIES.get(),
        crate::MOB_HEALTH.get(),
        equipment::require(),
    ) else {
        return false;
    };
    if crate::MOBS.get().and_then(|m| m.kind(mob)).is_some() {
        return phase == goal_phase::IS_DORMANT;
    }
    let offhand_shield = eq
        .living_held_item(mob, false)
        .is_some_and(|item| item == "minecraft:shield");
    if phase == goal_phase::IS_DORMANT {
        return !offhand_shield || ai.target(mob).is_none();
    }
    let threat = offhand_shield
        && ai.target(mob).is_some_and(|target| {
            let Some(origin) = mob.view().map(|view| view.position) else {
                return false;
            };
            entities
                .with_entity(world, target, |other| {
                    let Some(pos) = other.view().map(|view| view.position) else {
                        return false;
                    };
                    let distance = (0..3).map(|i| (pos[i] - origin[i]).powi(2)).sum::<f64>();
                    let kind = other.type_id().trim_start_matches("minecraft:");
                    let held = eq.living_held_item(other, true).unwrap_or_default();
                    let ranged = matches!(
                        kind,
                        "pillager" | "skeleton" | "stray" | "bogged" | "witch" | "blaze" | "ghast"
                    ) || held == "minecraft:crossbow"
                        || held == "minecraft:bow";
                    let danger = MONSTERS.contains(&kind)
                        || ILLAGERS.contains(&kind)
                        || held.ends_with("_axe")
                        || held.ends_with("_sword")
                        || held.ends_with("_pickaxe");
                    (ranged && distance <= 225.0) || (danger && distance <= 3.75 * 3.75)
                })
                .unwrap_or(false)
        });
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => threat,
        goal_phase::START => {
            let _ = eq.start_living_use(mob, false, 0);
            let _ = health.set_attribute(mob, "minecraft:movement_speed", 0.12);
            true
        }
        goal_phase::TICK => {
            let using_shield = eq
                .living_use_state(mob)
                .is_some_and(|state| state.main_hand == Some(false));
            let _ = health.set_attribute(
                mob,
                "minecraft:movement_speed",
                if using_shield { 0.16 } else { 0.3 },
            );
            true
        }
        goal_phase::STOP => {
            if eq
                .living_use_state(mob)
                .is_some_and(|state| state.main_hand == Some(false))
            {
                let _ = eq.stop_living_use(mob);
            }
            let _ = health.set_attribute(mob, "minecraft:movement_speed", 0.3);
            false
        }
        _ => false,
    }
}

fn shout_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(entities)) = (
        crate::MOB_AI.get(),
        crate::MOBS.get(),
        crate::ENTITIES.get(),
    ) else {
        return false;
    };
    if mobs.kind(mob).is_some() {
        return phase == goal_phase::IS_DORMANT;
    }
    if phase == goal_phase::IS_DORMANT {
        return ai.target(mob).is_none() || mob.flags() & moddedmc_api::abi::ENTITY_AGGRESSIVE != 0;
    }
    let Some(target) = ai.target(mob) else {
        return false;
    };
    let Some(origin) = mob.view().map(|view| view.position) else {
        return false;
    };
    let can_start = || {
        mobs.raid_member(world, mob) == Some(false)
            && mob.flags() & moddedmc_api::abi::ENTITY_AGGRESSIVE == 0
            && !ai.last_hurt_by(mob).is_some_and(|(id, _)| {
                entities
                    .with_entity(world, id, |attacker| {
                        attacker.type_id().trim_start_matches("minecraft:") == "player"
                    })
                    .unwrap_or(false)
            })
    };
    let shout = |aggressive| {
        for id in entities.entities_matching(
            world,
            origin.map(|v| v - 8.0),
            origin.map(|v| v + 8.0),
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING
                | moddedmc_api::entities::ENTITY_PUSH_IGNORED
                | moddedmc_api::entities::ENTITY_NON_LIVING
                | moddedmc_api::entities::ENTITY_IS_PLAYER,
        ) {
            let _ = entities.with_entity(world, id, |other| {
                if mobs.kind(other).is_none()
                    && (ILLAGERS.contains(&other.type_id().trim_start_matches("minecraft:"))
                        || matches!(
                            other.type_id().trim_start_matches("minecraft:"),
                            "witch" | "ravager"
                        ))
                {
                    let _ = ai.set_target(world, other, Some(target));
                    if aggressive {
                        let _ = ai.set_aggressive(other, true);
                    }
                }
            });
        }
    };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => can_start(),
        goal_phase::START => {
            ai.stop(mob);
            shout(false);
            true
        }
        goal_phase::TICK => {
            let _ = entities.with_entity(world, target, |other| {
                if let Some(pos) = other.view().map(|view| view.position) {
                    let distance = (0..3).map(|i| (pos[i] - origin[i]).powi(2)).sum::<f64>();
                    if distance <= 576.0 {
                        let _ = ai.set_aggressive(mob, true);
                    } else {
                        let _ = ai.look_at(mob, pos);
                        // The Java shout goal plays the raider's ambient sound
                        // with a one-in-fifty chance while facing a distant target.
                        let seed = moddedmc_api::tick_count().wrapping_mul(0x9e3779b97f4a7c15)
                            ^ (mob.id() as u64);
                        if (seed ^ (seed >> 32)).is_multiple_of(50) {
                            let sound = match mob.type_id().trim_start_matches("minecraft:") {
                                "pillager" => "minecraft:entity.pillager.ambient",
                                "vindicator" => "minecraft:entity.vindicator.ambient",
                                "evoker" => "minecraft:entity.evoker.ambient",
                                "illusioner" => "minecraft:entity.illusioner.ambient",
                                _ => return,
                            };
                            crate::units::play_recruit_sound(world, mob, sound, 1.0);
                        }
                    }
                }
            });
            true
        }
        goal_phase::STOP => {
            shout(true);
            let _ = ai.set_aggressive(mob, true);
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
    if pillager
        && r.range
        && let Ok(control) = mob_ai::require_goal_control()
    {
        let _ = control.add(mob, native_goal_kind::RANGED_CROSSBOW_ATTACK, 2, 24.0, "");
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
    fn can_match_non_recruit_covers_every_accepts_pair() {
        let kinds: Vec<&str> = ILLAGERS
            .iter()
            .chain(MONSTERS)
            .chain(RAID_ANIMALS)
            .chain(&["player", "villager", "iron_golem"])
            .copied()
            .collect();
        for attack_monsters in [false, true] {
            for monsters_attack in [false, true] {
                for raid_animals in [false, true] {
                    let rules = Rules {
                        attack_monsters,
                        monsters_attack,
                        raid_animals,
                        ..Rules::default()
                    };
                    for &attacker in &kinds {
                        let any = kinds
                            .iter()
                            .any(|&target| accepts(rules, attacker, target, false));
                        assert_eq!(
                            can_match_non_recruit(rules, attacker),
                            any,
                            "mismatch for {attacker} with attack_monsters={attack_monsters} monsters_attack={monsters_attack} raid_animals={raid_animals}"
                        );
                    }
                }
            }
        }
    }
}

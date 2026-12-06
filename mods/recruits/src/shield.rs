//! Shield goal and mod-owned offhand inventory from Recruits 1.15.2.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::BlockingResolution,
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    equipment::{self, Equipment, Slot},
    stacks::{self, ItemStacks},
    tick_count,
};

use crate::{
    ENTITIES, MOB_AI, MOB_HEALTH, MOBS, ai, factions,
    model::{Class, Order, Recruit, item_id},
};

static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static EQUIPMENT: OnceLock<Equipment> = OnceLock::new();
static PRESENTATION: OnceLock<moddedmc_api::mobs::MobPresentation> = OnceLock::new();
static SHIELDS: OnceLock<Mutex<HashMap<i32, ActiveShield>>> = OnceLock::new();

#[derive(Default, Clone)]
struct ActiveShield {
    saved: Option<Vec<u8>>,
    raised: bool,
    raised_at: u64,
    disabled_until: u64,
    swinging_until: u64,
}

fn shields() -> std::sync::MutexGuard<'static, HashMap<i32, ActiveShield>> {
    SHIELDS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn held_stack(mob: Entity<'_>, main_hand: bool) -> Option<Vec<u8>> {
    EQUIPMENT.get()?.living_held_stack(mob, main_hand)
}

/// The saved recruit stack owns drops and wear. The carrier holds a mirror
/// for vanilla rendering, attribute effects and item-use poses.
pub(crate) fn sync_main_hand(mob: Entity<'_>, state: &Recruit, charged: bool) {
    let Some(equipment) = EQUIPMENT.get() else {
        return;
    };
    let saved = state.equipment[0].as_deref();
    let rendered = if charged {
        saved.and_then(loaded_crossbow)
    } else {
        None
    };
    let rendered = rendered.as_deref().or(saved);
    if equipment.living_held_stack(mob, true).as_deref() != rendered {
        let _ = equipment.set_living_equipment(mob, Slot::MainHand, rendered, true);
    }
}

fn loaded_crossbow(stack: &[u8]) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let Value::Compound(mut root) = fastnbt::from_bytes(stack).ok()? else {
        return None;
    };
    if !matches!(root.get("id"), Some(Value::String(id)) if id == "minecraft:crossbow") {
        return None;
    }
    let Value::Compound(components) = root
        .entry("components".to_owned())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    // The source fires a plain arrow even when the reserve contains typed ammunition.
    let arrow = fastnbt::from_bytes(&crate::model::stack("minecraft:arrow")?).ok()?;
    components.insert(
        "minecraft:charged_projectiles".into(),
        Value::List(vec![arrow]),
    );
    fastnbt::to_bytes(&Value::Compound(root)).ok()
}

pub(crate) fn sync_armor(world: World<'_>, mob: Entity<'_>, state: &Recruit) {
    let Some(equipment) = EQUIPMENT.get() else {
        return;
    };
    for (slot, stack) in [Slot::Feet, Slot::Legs, Slot::Chest, Slot::Head]
        .into_iter()
        .zip(&state.equipment[2..])
    {
        let _ = equipment.set_living_equipment(mob, slot, stack.as_deref(), true);
    }
    if let Some(presentation) = PRESENTATION.get() {
        let _ = presentation.set(world, mob, "recruit_equipment", "");
    }
}

pub(crate) fn ranged_use(mob: Entity<'_>, running: bool) {
    let Some(equipment) = EQUIPMENT.get() else {
        return;
    };
    if running {
        let _ = equipment.start_living_use(mob, true, 0);
    } else if equipment
        .living_use_state(mob)
        .is_some_and(|state| state.main_hand == Some(true))
    {
        let _ = equipment.stop_living_use(mob);
    }
}

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    let equipment = equipment::require()?;
    equipment.require_living_actions()?;
    equipment.require_living_use_details()?;
    equipment.require_blocking_hit()?;
    let _ = STACKS.set(stacks);
    let _ = EQUIPMENT.set(equipment);
    if let Ok(presentation) = moddedmc_api::mobs::require_presentation() {
        let _ = PRESENTATION.set(presentation);
    }
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {
    let Some(equipment) = EQUIPMENT.get() else {
        return Err(RegistrationError::InvalidDefinition);
    };
    equipment.on_blocking_hit(reg, kind, true, blocked_hit)
}

fn blocked_hit(hit: &equipment::BlockingHit<'_>) -> BlockingResolution {
    let mut resolution = BlockingResolution {
        blocked: hit.blocked,
        wear: hit.wear,
    };
    if hit.main_hand || hit.item.trim_start_matches("minecraft:") != "shield" {
        return resolution;
    }
    resolution.wear = WEAR_PER_CALL;
    if hit.disable_ticks > 0
        && let Some(state) = ai::state(hit.defender)
    {
        shields()
            .entry(hit.defender.id())
            .or_default()
            .disabled_until = tick_count() + u64::from(disable_ticks(state.class));
    }
    resolution
}

/// Observations used by UseShield.java:65-96.
#[derive(Clone, Copy, Debug)]
pub struct Threat {
    pub targets_recruit: bool,
    pub ranged: bool,
    pub dangerous_melee: bool,
    pub distance_squared: f64,
    pub reach_squared: f64,
    pub mounted_horseman: bool,
}

impl Threat {
    pub fn warrants_shield(self) -> bool {
        self.targets_recruit
            && if self.ranged {
                self.distance_squared > self.reach_squared * 1.5
            } else {
                self.dangerous_melee
                    && self.distance_squared < if self.mounted_horseman { 70. } else { 120. }
            }
    }
}

/// UseShield.java:26-38. The forced order bypasses the normal movement and
/// cooldown gates, but still requires an offhand shield and no swing.
pub fn should_raise(
    forced: bool,
    threat: Option<Threat>,
    following: bool,
    moving_to_order: bool,
    cooldown: u16,
    has_shield: bool,
    swinging: bool,
) -> bool {
    has_shield
        && !swinging
        && (forced
            || (threat.is_some_and(Threat::warrants_shield)
                && !following
                && !moving_to_order
                && cooldown == 0))
}

/// RecruitShieldmanEntity.java:41-43; AbstractRecruitEntity.java:610-612.
pub const fn disable_ticks(class: Class) -> u16 {
    if matches!(class, Class::Shieldman | Class::Horseman) {
        100
    } else {
        200
    }
}

/// AbstractRecruitEntity.java:1389,1792-1803 applies exactly one durability
/// point per invocation, regardless of damage amount. The native blocking
/// pipeline can invoke it again for a successfully blocked hit.
pub const WEAR_PER_CALL: i32 = 1;

fn is_shield(stack: &[u8]) -> bool {
    item_id(stack).as_deref() == Some("minecraft:shield")
}

fn wear_offhand(state: &mut Recruit, damage: impl FnOnce(&[u8], i32) -> Option<Vec<u8>>) -> bool {
    let Some(stack) = state.equipment[1]
        .as_deref()
        .filter(|stack| is_shield(stack))
    else {
        return false;
    };
    let Some(worn) = damage(stack, WEAR_PER_CALL).filter(|stack| stack.len() <= 512) else {
        return false;
    };
    state.equipment[1] = (!worn.is_empty()).then_some(worn);
    true
}

fn replace_offhand(state: &mut Recruit, shield: Option<Vec<u8>>) -> bool {
    let broke = shield.is_none() && state.equipment[1].as_deref().is_some_and(is_shield);
    state.equipment[1] = shield;
    broke && crate::units::reequip_spare(state, 1)
}

/// Publish the worn shield and reserve withdrawal as one recruit record.
fn persist(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    native: Option<Vec<u8>>,
    equipment: Equipment,
) -> Option<Option<Vec<u8>>> {
    if state.equipment[1] == native {
        return Some(native);
    }
    let mut updated = state.clone();
    let replaced = replace_offhand(&mut updated, native.clone());
    if !MOBS
        .get()
        .is_some_and(|mobs| mobs.set_state(mob, &updated.encode()))
    {
        return None;
    }
    let mut mirrored = native;
    if replaced {
        let spare = updated.equipment[1].as_deref();
        if equipment.set_living_equipment(mob, Slot::OffHand, spare, true) {
            mirrored = updated.equipment[1].take();
        }
        if let Some(stack) = mirrored.as_deref() {
            crate::units::play_equipment_sound(world, mob, stack);
        }
    }
    Some(mirrored)
}

/// Observe native wear before dropping the recruit's persistent inventory.
pub(crate) fn death_inventory(mob: Entity<'_>, state: &mut Recruit) {
    let shield = shields().remove(&mob.id());
    if shield
        .and_then(|entry| entry.saved)
        .is_some_and(|saved| state.equipment[1].as_ref() == Some(&saved))
        && let Some(equipment) = EQUIPMENT.get()
    {
        state.equipment[1] = equipment
            .living_held_stack(mob, false)
            .filter(|stack| is_shield(stack));
    }
}

fn threat(
    world: World<'_>,
    mob: Entity<'_>,
    state: &Recruit,
    equipment: Equipment,
) -> Option<Threat> {
    let (ai, entities) = (MOB_AI.get()?, ENTITIES.get()?);
    let target = ai.target(mob)?;
    let position = mob.view()?.position;
    let mounted_horseman = state.class == Class::Horseman
        && mob.vehicle().is_some_and(|vehicle| {
            entities
                .with_entity(world, vehicle, |horse| {
                    matches!(
                        horse.type_id().trim_start_matches("minecraft:"),
                        "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse"
                    )
                })
                .unwrap_or(false)
        });
    entities
        .with_entity(world, target, |enemy| {
            let id = enemy.type_id().trim_start_matches("minecraft:");
            let targets_recruit = if id == "player" {
                MOBS.get()
                    .and_then(|mobs| mobs.last_hurt_mob(enemy))
                    .is_some_and(|(target, _)| target == mob.id())
            } else {
                ai.target(enemy) == Some(mob.id())
            };
            if enemy.flags() & ENTITY_ALIVE == 0 || !targets_recruit {
                return None;
            }
            let weapon = equipment.living_held_item(enemy, true);
            let ranged = matches!(
                id,
                "skeleton"
                    | "stray"
                    | "bogged"
                    | "parched"
                    | "wither_skeleton"
                    | "pillager"
                    | "illusioner"
                    | "drowned"
                    | "witch"
                    | "snow_golem"
                    | "llama"
                    | "trader_llama"
                    | "wither"
                    | "piglin"
            ) || MOBS
                .get()
                .and_then(|mobs| mobs.kind(enemy))
                .and_then(Class::from_id)
                .is_some_and(|class| {
                    matches!(class, Class::Bowman | Class::Crossbowman | Class::Nomad)
                })
                || (weapon.as_deref() == Some("minecraft:bow")
                    && equipment
                        .living_use_details(enemy)
                        .is_some_and(|use_state| use_state.elapsed > 0))
                || (weapon.as_deref() == Some("minecraft:crossbow")
                    && equipment
                        .living_held_stack(enemy, true)
                        .is_some_and(|stack| charged_crossbow(&stack)));
            Some(Threat {
                targets_recruit: true,
                ranged,
                dangerous_melee: ai::hostile(id)
                    || weapon.is_some_and(|weapon| {
                        weapon.ends_with("_sword")
                            || weapon.ends_with("_axe")
                            || weapon.ends_with("_pickaxe")
                    }),
                distance_squared: ai::distance_squared(position, enemy.view()?.position),
                reach_squared: 5.0,
                mounted_horseman,
            })
        })
        .flatten()
}

fn charged_crossbow(stack: &[u8]) -> bool {
    use fastnbt::Value;
    fastnbt::from_bytes::<HashMap<String, Value>>(stack).ok().is_some_and(|stack| {
        matches!(stack.get("components"), Some(Value::Compound(components))
            if matches!(components.get("minecraft:charged_projectiles"), Some(Value::List(list)) if !list.is_empty()))
    })
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>, state: &Recruit) {
    let (Some(&equipment), Some(health)) = (EQUIPMENT.get(), MOB_HEALTH.get()) else {
        return;
    };
    let mut shield = shields().get(&mob.id()).cloned().unwrap_or_default();
    let saved = state.equipment[1]
        .as_deref()
        .filter(|stack| is_shield(stack));
    if saved.is_none() && shield.saved.is_none() && !shield.raised {
        return;
    }
    let now = tick_count();
    let using = equipment
        .living_use_state(mob)
        .is_some_and(|use_state| use_state.main_hand == Some(false));
    if shield.saved.as_deref() == saved && saved.is_some() {
        let native = equipment
            .living_held_stack(mob, false)
            .filter(|stack| is_shield(stack));
        let Some(mirrored) = persist(world, mob, state, native, equipment) else {
            return;
        };
        shield.saved = mirrored;
    } else {
        if !equipment.set_living_equipment(mob, Slot::OffHand, saved, true) {
            return;
        }
        shield.saved = saved.map(<[u8]>::to_vec);
    }
    let wants = !crate::special::delivering(state)
        && shield.saved.is_some()
        && should_raise(
            state.force_shield,
            threat(world, mob, state, equipment),
            state.order == Order::Follow,
            state.move_target.is_some(),
            u16::try_from(shield.disabled_until.saturating_sub(now)).unwrap_or(u16::MAX),
            true,
            now < shield.swinging_until,
        );
    if wants && equipment.start_living_use(mob, false, 0) {
        if !shield.raised || !using {
            let _ = health.set_attribute(mob, "minecraft:movement_speed", 0.12);
            shield.raised = true;
            shield.raised_at = now;
        } else if shield.raised_at != u64::MAX && shield.raised_at < now {
            let _ = health.set_attribute(mob, "minecraft:movement_speed", 0.16);
            shield.raised_at = u64::MAX;
        }
    } else if shield.raised {
        let _ = equipment.stop_living_use(mob);
        let _ = health.set_attribute(mob, "minecraft:movement_speed", 0.3);
        shield.raised = false;
    }
    shields().insert(mob.id(), shield);
}

pub(crate) fn swing(mob: Entity<'_>) {
    let Some(equipment) = EQUIPMENT.get() else {
        return;
    };
    let raised = {
        let mut shields = shields();
        let shield = shields.entry(mob.id()).or_default();
        shield.swinging_until = tick_count() + 6;
        std::mem::take(&mut shield.raised)
    };
    if raised {
        let _ = equipment.stop_living_use(mob);
        if let Some(health) = MOB_HEALTH.get() {
            let _ = health.set_attribute(mob, "minecraft:movement_speed", 0.3);
        }
    }
    let _ = equipment.swing_living_arm(mob, true);
}

/// The source wears its offhand shield once before native hit resolution.
pub(crate) fn hurt(world: World<'_>, mob: Entity<'_>, _: &str, amount: f32) -> bool {
    if mob.as_player().is_some() {
        return factions::player_may_take_hit(world, mob, amount);
    }
    if ai::state(mob).is_some_and(|state| crate::special::delivering(&state)) {
        return false;
    }
    if let (Some(entities), Some(mobs), Some(ai), Some(victim)) =
        (ENTITIES.get(), MOBS.get(), MOB_AI.get(), ai::state(mob))
        && let Some((causing, direct)) = ai.damage_source()
        && let Some(false) = entities.with_entity(
            world,
            if causing >= 0 { causing } else { direct },
            |attacker| {
                if let Some(source) = ai::state(attacker) {
                    if source.owner.is_some() && source.owner == victim.owner
                        || source.group.is_some() && source.group == victim.group
                    {
                        return false;
                    }
                    if let Some(teams) = factions::load(world) {
                        let rules = crate::config::faction_rules();
                        let allowed = teams.can_harm_factions(
                            teams.recruit_team(&source),
                            teams.recruit_team(&victim),
                            factions::now_seconds(),
                            rules.global_team.then_some(rules.friendly_fire),
                        );
                        if allowed
                            && mobs
                                .health(mob)
                                .is_some_and(|(health, max)| health - amount < max * 0.75)
                            && let (Some(a), Some(b)) = (source.owner, victim.owner)
                        {
                            factions::declare_war(
                                world,
                                |teams| teams.team_of(a).map(str::to_owned),
                                b,
                            );
                        }
                        return allowed;
                    }
                } else if matches!(attacker.type_id(), "minecraft:player" | "player")
                    && let (Some(a), Some(teams)) = (mobs.uuid(attacker), factions::load(world))
                {
                    let rules = crate::config::faction_rules();
                    let allowed = teams.can_harm_factions(
                        teams.team_of(a),
                        teams.recruit_team(&victim),
                        factions::now_seconds(),
                        rules.global_team.then_some(rules.friendly_fire),
                    );
                    if allowed
                        && mobs
                            .health(mob)
                            .is_some_and(|(health, max)| health - amount < max * 0.75)
                        && let Some(b) = victim.owner
                    {
                        factions::declare_war(
                            world,
                            |teams| teams.team_of(a).map(str::to_owned),
                            b,
                        );
                    }
                    return allowed;
                }
                true
            },
        )
    {
        return false;
    }
    if let (Some(equipment), Some(stacks), Some(state)) =
        (EQUIPMENT.get(), STACKS.get(), ai::state(mob))
        && equipment
            .living_use_state(mob)
            .is_some_and(|use_state| use_state.blocking)
        && let Some(stack) = equipment
            .living_held_stack(mob, false)
            .filter(|stack| is_shield(stack))
    {
        let mut updated = state.clone();
        updated.equipment[1] = Some(stack);
        if wear_offhand(&mut updated, |stack, amount| stacks.damage(stack, amount))
            && equipment.set_living_equipment(
                mob,
                Slot::OffHand,
                updated.equipment[1].as_deref(),
                true,
            )
        {
            if updated.equipment[1].is_none() {
                crate::units::play_recruit_sound(world, mob, "minecraft:item.shield.break", 0.8);
            }
            if let Some(mirrored) =
                persist(world, mob, &state, updated.equipment[1].take(), *equipment)
            {
                shields().entry(mob.id()).or_default().saved = mirrored;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn threat(ranged: bool, distance_squared: f64) -> Threat {
        Threat {
            targets_recruit: true,
            ranged,
            dangerous_melee: true,
            distance_squared,
            reach_squared: 5.,
            mounted_horseman: false,
        }
    }

    #[test]
    fn crossbow_render_copy_preserves_item_state_and_uses_plain_projectile() {
        let stack = crate::model::stack("minecraft:crossbow").unwrap();
        let mirror = loaded_crossbow(&stack).unwrap();
        assert!(!charged_crossbow(&stack));
        assert!(charged_crossbow(&mirror));
        assert_eq!(item_id(&mirror).as_deref(), Some("minecraft:crossbow"));
        let bow = crate::model::stack("minecraft:bow").unwrap();
        assert!(loaded_crossbow(&bow).is_none());
    }

    #[test]
    fn ranged_and_melee_threats_have_distinct_strict_thresholds() {
        assert!(!threat(true, 7.5).warrants_shield());
        assert!(threat(true, 7.51).warrants_shield());
        assert!(threat(true, 200.).warrants_shield());
        assert!(threat(false, 119.99).warrants_shield());
        assert!(!threat(false, 120.).warrants_shield());
        let mut mounted = threat(false, 70.);
        mounted.mounted_horseman = true;
        assert!(!mounted.warrants_shield());
        mounted.distance_squared = 69.99;
        assert!(mounted.warrants_shield());
        mounted.targets_recruit = false;
        assert!(!mounted.warrants_shield());
        mounted.targets_recruit = true;
        mounted.dangerous_melee = false;
        assert!(!mounted.warrants_shield());
    }

    #[test]
    fn normal_block_lowers_for_movement_swing_or_cooldown_but_forced_bypasses_some() {
        let target = Some(threat(false, 10.));
        assert!(should_raise(false, target, false, false, 0, true, false));
        assert!(!should_raise(false, target, true, false, 0, true, false));
        assert!(!should_raise(false, target, false, true, 0, true, false));
        assert!(!should_raise(false, target, false, false, 1, true, false));
        assert!(!should_raise(false, None, false, false, 0, true, false));
        assert!(should_raise(true, None, true, true, 100, true, false));
        assert!(!should_raise(true, None, true, true, 100, false, false));
        assert!(!should_raise(true, None, true, true, 100, true, true));
        assert_eq!(disable_ticks(Class::Shieldman), 100);
        assert_eq!(disable_ticks(Class::Horseman), 100);
        assert_eq!(disable_ticks(Class::Recruit), 200);
    }

    #[test]
    fn shield_wears_one_per_call_and_break_clears_offhand() {
        let mut recruit = Recruit::new(Class::Shieldman, [0.; 3]);
        let original = recruit.equipment[1].clone();
        assert!(wear_offhand(&mut recruit, |stack, amount| {
            assert_eq!(amount, 1);
            Some(stack.to_vec())
        }));
        assert_eq!(recruit.equipment[1], original);
        assert!(!wear_offhand(&mut recruit, |_, _| None));
        assert_eq!(recruit.equipment[1], original);
        assert!(wear_offhand(&mut recruit, |_, _| Some(Vec::new())));
        assert!(recruit.equipment[1].is_none());
        assert!(!wear_offhand(&mut recruit, |_, _| panic!("empty offhand")));
    }
    #[test]
    fn broken_shield_withdraws_one_exact_spare_from_a_reloaded_inventory() {
        let mut recruit = Recruit::new(Class::Shieldman, [0.; 3]);
        let boots = crate::model::stack("minecraft:iron_boots").unwrap();
        let shield = crate::model::stack("minecraft:shield").unwrap();
        let mut data: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(&shield).unwrap();
        data.insert(
            "components".into(),
            fastnbt::Value::Compound(HashMap::from([(
                "minecraft:damage".into(),
                fastnbt::Value::Int(21),
            )])),
        );
        let worn = fastnbt::to_bytes(&data).unwrap();
        assert!(recruit.stock_equipment(boots.clone()));
        assert!(recruit.stock_equipment(worn.clone()));

        let mut recruit = Recruit::decode(&recruit.encode()).unwrap();
        assert!(!replace_offhand(&mut recruit, Some(shield)));
        assert_eq!(recruit.spare_equipment, [boots.clone(), worn.clone()]);
        assert!(replace_offhand(&mut recruit, None));
        let equipped = recruit.equipment[1].as_deref().unwrap();
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(equipped).unwrap(),
            data
        );
        assert_eq!(recruit.spare_equipment, [boots]);
        assert_eq!(Recruit::decode(&recruit.encode()), Some(recruit));
    }
}

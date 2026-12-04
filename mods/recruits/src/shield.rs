//! Shield policy from Recruits 1.15.2, independent of the entity carrier.
//!
//! The host must expose native item use before the goal can raise a real
//! shield. Do not cancel damage merely because this policy wants to block.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    entities::{ENTITY_BLOCKING, Entity},
    stacks::{self, ItemStacks},
};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai, factions,
    model::{Class, Recruit, item_id},
};

static STACKS: OnceLock<ItemStacks> = OnceLock::new();

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    let _ = STACKS.set(stacks);
    Ok(())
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

fn wear_offhand(state: &mut Recruit, damage: impl FnOnce(&[u8], i32) -> Option<Vec<u8>>) -> bool {
    let Some(stack) = state.equipment[1].as_deref() else {
        return false;
    };
    if item_id(stack).as_deref() != Some("minecraft:shield") {
        return false;
    }
    let Some(worn) = damage(stack, WEAR_PER_CALL) else {
        return false;
    };
    if worn.len() > 512 {
        return false;
    }
    state.equipment[1] = (!worn.is_empty()).then_some(worn);
    true
}

/// The source pre-hurt wear invocation, only when the host confirms real
/// blocking. The carrier currently cannot start native shield use.
pub(crate) fn hurt(world: World<'_>, mob: Entity<'_>, _: &str, amount: f32) -> bool {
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
                    if let (Some(a), Some(b), Some(teams)) =
                        (source.owner, victim.owner, factions::load(world))
                    {
                        let rules = crate::config::faction_rules();
                        let allowed = teams.can_harm(
                            a,
                            b,
                            factions::now_seconds(),
                            rules.global_team.then_some(rules.friendly_fire),
                        );
                        if allowed
                            && mobs
                                .health(mob)
                                .is_some_and(|(health, max)| health - amount < max * 0.75)
                        {
                            factions::declare_war(world, a, b);
                        }
                        return allowed;
                    }
                } else if matches!(attacker.type_id(), "minecraft:player" | "player")
                    && let (Some(a), Some(b), Some(teams)) =
                        (mobs.uuid(attacker), victim.owner, factions::load(world))
                {
                    let rules = crate::config::faction_rules();
                    let allowed = teams.can_harm_team(
                        a,
                        b,
                        factions::now_seconds(),
                        rules.global_team.then_some(rules.friendly_fire),
                    );
                    if allowed
                        && mobs
                            .health(mob)
                            .is_some_and(|(health, max)| health - amount < max * 0.75)
                    {
                        factions::declare_war(world, a, b);
                    }
                    return allowed;
                }
                true
            },
        )
    {
        return false;
    }
    if mob.flags() & ENTITY_BLOCKING != 0
        && let (Some(mobs), Some(stacks), Some(mut state)) =
            (MOBS.get(), STACKS.get(), ai::state(mob))
        && wear_offhand(&mut state, |stack, amount| stacks.damage(stack, amount))
    {
        let _ = mobs.set_state(mob, &state.encode());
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
}
